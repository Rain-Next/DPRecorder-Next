//! Drawing, pass recording, resource creation and presentation for the wgpu
//! backend (Vulkan on Windows/Linux/Android, Metal on macOS/iOS).

use super::{copy_res_region, readback::ReadbackRing, shader, texture, ActivePass, BindGroupKey, Bindings, BlendFactor, BlendState,
            BlendValue, Buffer, BufferRes, BufferType, CompareFunc, Comparison, CullFace, DrawCmd,
            Equation, Features, FrontFaceOrder, GraphicsContext, IndexType, MsaaRes, Pipeline,
            PipelineParams, PipelineRes, PrimitiveType, RenderPass, RenderPassRes, Shader,
            ShaderError, ShaderMeta, ShaderRes, StencilOp, Texture, TextureFormat,
            TextureRes, VertexAttribute, VertexBufferSpec,
            VertexFormat, VertexStep, buffers, lookup_buffer};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_STENCIL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

pub(super) struct DepthRes {
    _texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
}

pub(super) fn create_depth_res(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    samples: u32,
) -> Arc<DepthRes> {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("dpr-vk-depth-stencil"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples.max(1),
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_STENCIL_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    // 让新纹理有确定的初始内容，后续 PassAction::Nothing / Load 不会读到未定义值。
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("dpr-vk-depth-init"),
    });
    {
        let _rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("dpr-vk-depth-init-pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Store,
                }),
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
    }
    queue.submit(Some(encoder.finish()));
    Arc::new(DepthRes { _texture: texture, view })
}

impl GraphicsContext {
    /// Create a wgpu context: Vulkan on Windows/Linux/Android, Metal on macOS/iOS.
    /// `raw_display`/`raw_window` may be `None` for a headless context that only
    /// renders to the offscreen default texture.
    pub fn new_wgpu(
        raw_display: Option<RawDisplayHandle>,
        raw_window: Option<RawWindowHandle>,
        width: u32,
        height: u32,
    ) -> GraphicsContext {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        const BACKEND: wgpu::Backends = wgpu::Backends::METAL;
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        const BACKEND: wgpu::Backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: BACKEND,
            ..Default::default()
        });
        let surface = match (raw_display, raw_window) {
            (Some(d), Some(w)) => unsafe {
                instance
                    .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                        raw_display_handle: d,
                        raw_window_handle: w,
                    })
                    .ok()
                    .map(|s| std::mem::transmute::<wgpu::Surface, wgpu::Surface<'static>>(s))
            },
            _ => None,
        };
        let adapter = pollster::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface.as_ref(),
                force_fallback_adapter: false,
            },
        ))
        .expect("DPR: wgpu adapter unavailable (no Vulkan/Metal-capable GPU/driver found)");
        // wgpu's guaranteed format features only allow 4x MSAA. DPR defaults
        // to sample_count = 8, so enable adapter-specific format features when
        // available and clamp MSAA samples to what Rgba8Unorm actually supports.
        let adapter_features = adapter.features();
        let mut required_features = wgpu::Features::empty();
        // GL 允许顶点着色器输出片元着色器没用到的 varying（大量 GLSL ES 100 皮肤/特效
        // 着色器如此），wgpu 默认会按 Vulkan 严格规则报
        // "Location[N] is provided by the previous stage output but is not consumed"。
        // Vulkan/Metal/GLES 后端都支持该特性，打开后跳过这条校验。
        if adapter_features.contains(wgpu::Features::SHADER_UNUSED_VERTEX_OUTPUT) {
            required_features |= wgpu::Features::SHADER_UNUSED_VERTEX_OUTPUT;
        }
        let max_msaa_samples = if adapter_features
            .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
        {
            required_features |= wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
            let max_supported = |format: wgpu::TextureFormat| {
                let flags = adapter.get_texture_format_features(format).flags;
                for count in [16u32, 8, 4] {
                    if flags.sample_count_supported(count) {
                        return count;
                    }
                }
                1
            };
            // 颜色附件和深度模板附件的采样数必须一致，取两者共同支持的最大值。
            max_supported(TARGET_FORMAT).min(max_supported(DEPTH_STENCIL_FORMAT))
        } else {
            4
        };
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("dpr-vk-device"),
                required_features,
                required_limits: wgpu::Limits::default(),
            },
            None,
        ))
        .expect("DPR: failed to create wgpu device");
        let device = Arc::new(device);
        let queue = Arc::new(queue);
        let (present_pipeline, present_bgl, present_sampler) =
            create_present_pipeline(&device, wgpu::TextureFormat::Bgra8Unorm);
        let fallback_tex = create_fallback_texture(device.clone(), queue.clone());
        let ctx = GraphicsContext {
            shaders: Vec::new(),
            pipelines: Vec::new(),
            passes: Vec::new(),
            cur_pipeline: None,
            cur_bindings: None,
            cur_uniforms: Vec::new(),
            cur_viewport: None,
            cur_scissor: None,
            active_pass: std::cell::RefCell::new(None),
            features: Features::from_gles2(false),
            display: None,
            instance,
            device,
            queue,
            surface,
            surface_config: None,
            surface_format: wgpu::TextureFormat::Bgra8Unorm,
            raw_display: None,
            default_tex: None,
            default_size: (0, 0),
            default_depth: None,
            default_depth_size: (0, 0),
            fallback_tex,
            present_pipeline,
            present_bgl,
            present_sampler,
            present_bg_cache: None,
            mip_pipeline_cache: std::sync::Mutex::new(HashMap::new()),
            bind_group_cache: HashMap::new(),
            bind_group_gen: 0,
            readback: ReadbackRing::new(3),
            uniform_arena: None,
            uniform_arena_capacity: 0,
            max_msaa_samples,
        };
        let mut ctx = ctx;
        ctx.raw_display = raw_display;
        if ctx.surface.is_some() {
            ctx.configure_surface(width.max(1), height.max(1));
        }
        ctx
    }

    /// Create a headless wgpu context (used by linux_headless and tests).
    pub fn new_headless(width: u32, height: u32) -> GraphicsContext {
        Self::new_wgpu(None, None, width, height)
    }

    /// Replace the native window backing the swapchain (Android surface
    /// callbacks, window recreation).
    pub fn set_surface_raw(
        &mut self,
        raw_display: RawDisplayHandle,
        raw_window: Option<RawWindowHandle>,
        width: u32,
        height: u32,
    ) {
        self.surface = None;
        self.surface_config = None;
        self.raw_display = Some(raw_display);
        if let Some(w) = raw_window {
            let surface = unsafe {
                self.instance
                    .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                        raw_display_handle: raw_display,
                        raw_window_handle: w,
                    })
                    .ok()
                    .map(|s| std::mem::transmute::<wgpu::Surface, wgpu::Surface<'static>>(s))
            };
            self.surface = surface;
            if self.surface.is_some() {
                self.configure_surface(width.max(1), height.max(1));
            }
        }
        self.default_tex = None;
        self.default_depth = None;
        self.default_depth_size = (0, 0);
    }

    #[cfg(target_os = "android")]
    pub fn set_android_window(&mut self, window: Option<*mut std::ffi::c_void>, width: u32, height: u32) {
        let raw_window = window.and_then(|w| {
            let ptr = std::ptr::NonNull::new(w)?;
            let mut h = raw_window_handle::AndroidNdkWindowHandle::new(ptr);
            Some(RawWindowHandle::AndroidNdk(h))
        });
        self.set_surface_raw(RawDisplayHandle::Android(raw_window_handle::AndroidDisplayHandle::new()), raw_window, width, height);
    }

    fn configure_surface(&mut self, width: u32, height: u32) {
        let surface = match self.surface.as_ref() {
            Some(s) => s,
            None => return,
        };
        let adapter = pollster::block_on(self.instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(surface),
                force_fallback_adapter: false,
            },
        ));
        // Surface 已销毁 / 窗口正在销毁（退出游玩页时常见）：拿不到兼容的 adapter。
        // 直接跳过重配即可，别 expect panic 把渲染线程掀掉；留下一条日志方便定位黑屏。
        let Some(adapter) = adapter else {
            eprintln!("[wgpu] configure_surface: no compatible adapter for the current surface");
            return;
        };
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(caps.formats[0]);
        if format != self.surface_format {
            let (p, b, s) = create_present_pipeline(&self.device, format);
            self.present_pipeline = p;
            self.present_bgl = b;
            self.present_sampler = s;
            self.surface_format = format;
        }
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: Vec::new(),
        };
        surface.configure(&self.device, &config);
        self.surface_config = Some(config);
    }

    pub fn apply_pipeline(&mut self, pipeline: &Pipeline) {
        self.cur_pipeline = Some(pipeline.0);
    }

    pub fn apply_viewport(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.cur_viewport = Some((x, y, w, h));
    }

    pub fn apply_scissor_rect(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.cur_scissor = Some((x, y, w, h));
    }

    pub fn apply_bindings(&mut self, bindings: &Bindings) {
        self.cur_bindings = Some(bindings.clone());
    }

    pub fn apply_uniforms<U>(&mut self, uniforms: &U) {
        let bytes = unsafe {
            std::slice::from_raw_parts(uniforms as *const U as *const u8, std::mem::size_of::<U>())
        };
        self.cur_uniforms = bytes.to_vec();
    }

    pub fn apply_uniforms_from_bytes(&mut self, uniform_ptr: *const u8, size: usize) {
        let bytes = unsafe { std::slice::from_raw_parts(uniform_ptr, size) };
        self.cur_uniforms = bytes.to_vec();
    }

    /// GL compatibility: raw `glClear` on the default framebuffer. On Vulkan
    /// that is a standalone clear pass over the default texture (macroquad's
    /// frame prologue uses it to wipe the previous frame before drawing).
    pub fn clear(
        &self,
        color: Option<(f32, f32, f32, f32)>,
        depth: Option<f32>,
        stencil: Option<i32>,
    ) {
        // If a default pass is currently open, fold color/depth/stencil clears into it.
        if let Some(active) = self.active_pass.borrow_mut().as_mut() {
            if active.target.is_none() {
                if let Some((r, g, b, a)) = color {
                    active.clear = Some([r as f64, g as f64, b as f64, a as f64]);
                }
                if let Some(d) = depth {
                    active.clear_depth = Some(d.clamp(0.0, 1.0));
                }
                if let Some(s) = stencil {
                    active.clear_stencil = Some(s.clamp(0, 255) as u32);
                }
            }
            return;
        }
        let Some((r, g, b, a)) = color else {
            return;
        };
        // Before the first default texture exists nothing was ever drawn yet;
        // vk_default_texture() creates it already cleared to black.
        let Some(def) = self.default_tex.clone() else {
            return;
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("miniquad vk clear default"),
            });
        {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("miniquad vk clear default pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &def.view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: r as f64,
                            g: g as f64,
                            b: b as f64,
                            a: a as f64,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
        }
        self.queue.submit(Some(encoder.finish()));
    }

    pub fn begin_default_pass(&mut self, action: super::PassAction) {
        self.begin_pass(None, action);
    }

    pub fn begin_pass(
        &mut self,
        pass: impl Into<Option<RenderPass>>,
        action: super::PassAction,
    ) {
        self.flush_active_pass();
        let pass = pass.into();
        let (w, h) = match pass {
            None => {
                let (w, h) = self.screen_size();
                (w.max(1.0) as u32, h.max(1.0) as u32)
            }
            Some(p) => {
                let p = &self.passes[p.0];
                (p.width.max(1), p.height.max(1))
            }
        };
        self.cur_viewport = Some((0, 0, w as i32, h as i32));
        self.cur_scissor = Some((0, 0, w as i32, h as i32));
        let (clear, clear_depth, clear_stencil) = match action {
            super::PassAction::Nothing => (None, None, None),
            super::PassAction::Clear { color, depth, stencil } => (
                color.map(|(r, g, b, a)| [r as f64, g as f64, b as f64, a as f64]),
                depth,
                stencil.map(|s| s.clamp(0, 255) as u32),
            ),
        };
        *self.active_pass.borrow_mut() = Some(ActivePass {
            target: pass.map(|p| p.0),
            clear,
            clear_depth,
            clear_stencil,
            cmds: Vec::new(),
        });
    }

    pub fn end_render_pass(&mut self) {
        self.flush_active_pass();
    }

    pub(crate) fn flush_active_pass(&mut self) {
        if self.active_pass.borrow().is_some() {
            let active = self.active_pass.borrow_mut().take().unwrap();
            self.execute_pass(active);
        }
    }

    /// Flush the currently recorded pass but keep it open (as an implicit
    /// load pass) so recording can continue after a mid-pass copy/readback.
    pub(crate) fn flush_active_pass_keep(&mut self) {
        let active = self.active_pass.borrow_mut().take();
        if let Some(active) = active {
            let target = active.target;
            self.execute_pass(active);
            *self.active_pass.borrow_mut() = Some(ActivePass {
                target,
                clear: None,
                clear_depth: None,
                clear_stencil: None,
                cmds: Vec::new(),
            });
        }
    }

    fn resolve_target_res(&mut self, id: u32) -> Option<Arc<TextureRes>> {
        if id == 0 {
            Some(self.vk_default_texture())
        } else {
            let idx = (id - 1) as usize;
            let tex = self.passes.get(idx)?.texture;
            texture::lookup_texture(tex.texture)
        }
    }

    pub fn copy_render_target_region(
        &mut self,
        src: u32,
        dst: u32,
        src_origin: (i32, i32),
        dst_origin: (i32, i32),
        size: (i32, i32),
    ) -> bool {
        self.flush_active_pass_keep();
        let Some(sres) = self.resolve_target_res(src) else { return false; };
        let Some(dres) = self.resolve_target_res(dst) else { return false; };
        copy_res_region(self, &sres, src_origin, &dres, dst_origin, size)
    }

    /// Submit an async GPU -> CPU readback of a render target. Does not wait
    /// for the GPU; pair with `take_ready_readback` to build a frame pipeline.
    pub fn submit_render_target_readback(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> bool {
        self.flush_active_pass_keep();
        let Some(res) = self.resolve_target_res(id) else { return false; };
        self.readback.submit(&self.device, &self.queue, &res.texture, x, y, w, h)
    }

    /// Non-blocking poll of completed readbacks (only `Maintain::Poll`).
    pub fn take_ready_readback(&mut self) -> Option<Vec<u8>> {
        self.readback.take_ready(&self.device)
    }

    /// Non-blocking poll into a caller-owned recycled RGBA buffer (zero alloc).
    pub fn take_ready_readback_into(&mut self, out: &mut Vec<u8>) -> bool {
        self.readback.take_ready_into(&self.device, out)
    }

    /// Wait for the oldest in-flight readback. Only for pipeline warm-up and
    /// end-of-export drain; steady-state export uses `take_ready_readback_into`.
    pub fn wait_ready_readback_into(&mut self, out: &mut Vec<u8>) -> bool {
        self.readback.wait_ready_into(&self.device, out)
    }

    pub fn read_render_target_pixels(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        out: &mut [u8],
    ) -> bool {
        if !self.submit_render_target_readback(id, x, y, w, h) {
            return false;
        }
        let mut tmp = Vec::new();
        if !self.wait_ready_readback_into(&mut tmp) {
            return false;
        }
        if out.len() < tmp.len() {
            return false;
        }
        out[..tmp.len()].copy_from_slice(&tmp);
        true
    }

    pub fn draw(&self, base_element: i32, num_elements: i32, num_instances: i32) {
        let pip = self
            .cur_pipeline
            .expect("Drawing without any binded pipeline");
        let bindings = self
            .cur_bindings
            .clone()
            .expect("Drawing without bindings");
        let viewport = self.cur_viewport;
        let scissor = self.cur_scissor;
        let cmd = DrawCmd {
            pipeline: pip,
            params: self.pipelines[pip].params,
            bindings,
            uniform_data: self.cur_uniforms.clone(),
            viewport,
            scissor,
            base_element,
            num_elements,
            num_instances,
        };
        if let Some(active) = self.active_pass.borrow_mut().as_mut() {
            active.cmds.push(cmd);
        } else {
            // Drawing without begin_pass is invalid in miniquad; drop silently.
        }
    }

    pub(crate) fn execute_pass(&mut self, active: ActivePass) {
        if active.cmds.is_empty()
            && active.clear.is_none()
            && active.clear_depth.is_none()
            && active.clear_stencil.is_none()
        {
            return;
        }
        let tex_gen = texture::TEXTURE_GEN.load(Ordering::Acquire);
        if tex_gen != self.bind_group_gen {
            self.bind_group_cache.clear();
            self.bind_group_gen = tex_gen;
        }
        enum TargetImage {
            Single(Arc<TextureRes>),
            Msaa { msaa: Arc<MsaaRes>, resolve: Arc<TextureRes> },
        }
        let (target_img, depth_res, width, height, samples) = match active.target {
            Some(idx) => {
                let res = &self.passes[idx];
                let resolve = texture::lookup_texture(res.texture.texture)
                    .unwrap_or_else(|| self.fallback_tex.clone());
                let depth = res.depth.clone().unwrap_or_else(|| {
                    create_depth_res(
                        &self.device,
                        &self.queue,
                        res.width.max(1),
                        res.height.max(1),
                        res.samples.max(1),
                    )
                });
                match res.msaa.as_ref() {
                    Some(msaa) => (
                        TargetImage::Msaa { msaa: msaa.clone(), resolve },
                        depth,
                        res.width,
                        res.height,
                        res.samples,
                    ),
                    None => (
                        TargetImage::Single(resolve),
                        depth,
                        res.width,
                        res.height,
                        res.samples,
                    ),
                }
            }
            None => {
                let def = self.vk_default_texture();
                let w = def.width;
                let h = def.height;
                let depth = self.vk_default_depth(w, h);
                (TargetImage::Single(def), depth, w, h, 1)
            }
        };
        let (view_ref, resolve_ref): (&wgpu::TextureView, Option<&wgpu::TextureView>) =
            match &target_img {
                TargetImage::Single(r) => (&r.view, None),
                TargetImage::Msaa { msaa, resolve } => (&msaa.view, Some(&resolve.view)),
            };
        // Prepare everything that RenderPass commands borrow before creating
        // the render pass (wgpu 0.20 requires command resources to outlive it).
        struct PreparedDraw {
            pipeline: Arc<wgpu::RenderPipeline>,
            bind_group: Arc<wgpu::BindGroup>,
            _uniform: Option<Arc<wgpu::Buffer>>,
            vertex_buffers: Vec<(u32, Arc<BufferRes>)>,
            index: Option<(Arc<BufferRes>, wgpu::IndexFormat, u32, u32, u32)>,
            viewport: Option<(i32, i32, i32, i32)>,
            scissor: Option<(i32, i32, i32, i32)>,
            stencil_reference: u32,
            ready: bool,
        }
        // Collect per-command bindings first; all uniform blocks of the pass
        // are packed into one arena buffer so a frame with hundreds of draws
        // only allocates a single VkBuffer instead of one per draw call.
        struct PendingDraw {
            pip_idx: usize,
            uniform_slot: Option<usize>,
            uniform_size: u64,
            images: Vec<Arc<TextureRes>>,
            image_samplers: Vec<Arc<wgpu::Sampler>>,
            vertex_buffers: Vec<(u32, Arc<BufferRes>)>,
            index: Option<(Arc<BufferRes>, wgpu::IndexFormat, u32, u32, u32)>,
            viewport: Option<(i32, i32, i32, i32)>,
            scissor: Option<(i32, i32, i32, i32)>,
            ready: bool,
        }
        let mut pending: Vec<PendingDraw> = Vec::new();
        let mut uniform_blobs: Vec<Vec<u8>> = Vec::new();
        for cmd in &active.cmds {
            let pip_idx = cmd.pipeline;
            if pip_idx >= self.pipelines.len() {
                continue;
            }
            let samples_key = samples.max(1);
            if !self.pipelines[pip_idx].cache.contains_key(&samples_key) {
                let p = self.build_pipeline(pip_idx, samples_key);
                self.pipelines[pip_idx]
                    .cache
                    .insert(samples_key, Arc::new(p));
            }

            let compiled = &self.shaders[self.pipelines[pip_idx].shader].compiled;
            let mut uniform_slot = None;
            let mut uniform_size = 0u64;
            if !compiled.uniform_fields.is_empty() {
                uniform_size = compiled.uniform_block_size.max(16) as u64;
                uniform_blobs.push(pack_uniforms(compiled, &cmd.uniform_data));
                uniform_slot = Some(uniform_blobs.len() - 1);
            }
            let mut image_res: Vec<Arc<TextureRes>> = Vec::new();
            let mut image_samplers: Vec<Arc<wgpu::Sampler>> = Vec::new();
            for i in 0..compiled.images.len() {
                let meta_index = compiled.image_indices.get(i).copied().unwrap_or(i);
                let bound = cmd.bindings.images.get(meta_index).copied();
                let res = bound
                    .and_then(|t| {
                        if t.texture == 0 {
                            None
                        } else {
                            texture::lookup_texture(t.texture)
                        }
                    })
                    .unwrap_or_else(|| self.fallback_tex.clone());
                let sampler = res.sampler();
                image_res.push(res);
                image_samplers.push(sampler);
            }

            let specs = self.pipelines[pip_idx].vertex_buffers.clone();
            let mut vertex_buffers: Vec<(u32, Arc<BufferRes>)> = Vec::new();
            for (slot, spec) in specs.iter().enumerate() {
                if let Some(vb) = cmd.bindings.vertex_buffers.get(spec.buffer_index) {
                    if let Some(res) = lookup_buffer(vb.id) {
                        vertex_buffers.push((slot as u32, res));
                    }
                }
            }
            let all_vertex_bound = vertex_buffers.len() >= specs.len();
            let ib = cmd.bindings.index_buffer;
            let mut ready = all_vertex_bound;
            let index = lookup_buffer(ib.id).map(|res| {
                let fmt = ib.index_type.unwrap_or(IndexType::Short).wgpu();
                let elem_size = match fmt {
                    wgpu::IndexFormat::Uint16 => 2u32,
                    wgpu::IndexFormat::Uint32 => 4u32,
                };
                let max_indices = (ib.size as u32) / elem_size;
                let start = cmd.base_element.max(0) as u32;
                let count = cmd.num_elements.max(0) as u32;
                let inst = cmd.num_instances.max(0) as u32;
                if count == 0
                    || inst == 0
                    || start >= max_indices
                    || start.saturating_add(count) > max_indices
                {
                    ready = false;
                }
                (res, fmt, start, count, inst)
            });
            if index.is_none() {
                ready = false;
            }
            pending.push(PendingDraw {
                pip_idx,
                uniform_slot,
                uniform_size,
                images: image_res,
                image_samplers,
                vertex_buffers,
                index,
                viewport: cmd.viewport,
                scissor: cmd.scissor,
                ready,
            });
        }

        // Uniform buffer offsets must respect min_uniform_buffer_offset_alignment
        // (256 bytes is the WebGPU/wgpu guaranteed value).
        const UNIFORM_STRIDE: u64 = 256;
        let mut uniform_offsets: Vec<u64> = Vec::with_capacity(uniform_blobs.len());
        let uniform_arena: Option<Arc<wgpu::Buffer>> = if uniform_blobs.is_empty() {
            None
        } else {
            let mut total = 0u64;
            for blob in &uniform_blobs {
                uniform_offsets.push(total);
                total += UNIFORM_STRIDE.max((blob.len() as u64 + 255) & !255);
            }
            let need = total.max(256);
            let buf = match self.uniform_arena.clone() {
                Some(existing) if self.uniform_arena_capacity >= need => existing,
                _ => {
                    // Grow geometrically so scroll/perf-heavy frames don't
                    // reallocate the arena on every size bump.
                    let capacity = need.max(self.uniform_arena_capacity.saturating_mul(2)).max(65536);
                    let created = Arc::new(self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("dpr-vk-uniform-arena"),
                        size: capacity,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }));
                    // Cached descriptor sets point at the old VkBuffer; drop them.
                    self.bind_group_cache.clear();
                    self.uniform_arena = Some(created.clone());
                    self.uniform_arena_capacity = capacity;
                    created
                }
            };
            // One contiguous staging write instead of one queue.write_buffer per
            // draw call: hundreds of small writes per frame cost far more on the
            // CPU than a single memcpy + write_buffer.
            let mut packed = vec![0u8; total as usize];
            for (blob, &off) in uniform_blobs.iter().zip(uniform_offsets.iter()) {
                let len = blob.len().min((total - off) as usize);
                packed[off as usize..off as usize + len].copy_from_slice(&blob[..len]);
            }
            self.queue.write_buffer(&buf, 0, &packed);
            Some(buf)
        };

        let mut prepared: Vec<PreparedDraw> = Vec::with_capacity(pending.len());
        for pd in pending {
            let key = BindGroupKey {
                pip_idx: pd.pip_idx,
                uniform_offset: pd.uniform_slot.map(|slot| uniform_offsets[slot]).unwrap_or(0),
                uniform_size: pd.uniform_size.max(16),
                images: pd.images.iter().map(|r| {
                    (
                        r.id,
                        r.filter.load(Ordering::Relaxed),
                        r.wrap.load(Ordering::Relaxed),
                        r.mip_linear.load(Ordering::Relaxed),
                    )
                }).collect(),
            };
            let cached = self.bind_group_cache.get(&key).cloned();
            let bind_group = match cached {
                Some(bg) => bg,
                None => {
                    let mut entries: Vec<wgpu::BindGroupEntry> = Vec::new();
                    let base = if pd.uniform_slot.is_some() { 1u32 } else { 0u32 };
                    if let Some(arena) = uniform_arena.as_ref() {
                        if pd.uniform_slot.is_some() {
                            entries.push(wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: arena,
                                    offset: key.uniform_offset,
                                    size: std::num::NonZeroU64::new(key.uniform_size),
                                }),
                            });
                        }
                    }
                    for i in 0..pd.images.len() {
                        let tb = base + 2 * i as u32;
                        let sb = tb + 1;
                        entries.push(wgpu::BindGroupEntry {
                            binding: tb,
                            resource: wgpu::BindingResource::TextureView(pd.images[i].bind_view()),
                        });
                        entries.push(wgpu::BindGroupEntry {
                            binding: sb,
                            resource: wgpu::BindingResource::Sampler(&pd.image_samplers[i]),
                        });
                    }
                    let bg = Arc::new(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("dpr-vk-bind-group"),
                        layout: &self.pipelines[pd.pip_idx].bind_group_layout,
                        entries: &entries,
                    }));
                    if self.bind_group_cache.len() >= 4096 {
                        self.bind_group_cache.clear();
                    }
                    self.bind_group_cache.insert(key, bg.clone());
                    bg
                }
            };
            let pipeline = self.pipelines[pd.pip_idx]
                .cache
                .get(&samples.max(1))
                .unwrap()
                .clone();
            // wgpu 的 stencil reference 是每个 render pass 的动态状态（不分正反面），
            // 这里取正面 test_ref；绝大多数模板管线正反面参考值相同。
            let stencil_reference = self.pipelines[pd.pip_idx]
                .params
                .stencil_test
                .map(|st| st.front.test_ref.max(0) as u32)
                .unwrap_or(0);
            prepared.push(PreparedDraw {
                pipeline,
                bind_group,
                _uniform: uniform_arena.clone(),
                vertex_buffers: pd.vertex_buffers,
                index: pd.index,
                viewport: pd.viewport,
                scissor: pd.scissor,
                stencil_reference,
                ready: pd.ready,
            });
        }

        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("dpr-vk-frame-enc"),
        });
        {
            let load = match active.clear {
                Some([r, g, b, a]) => wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                None => wgpu::LoadOp::Load,
            };
            let color_attachment = wgpu::RenderPassColorAttachment {
                view: view_ref,
                resolve_target: resolve_ref,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            };
            let depth_ops = wgpu::Operations {
                load: match active.clear_depth {
                    Some(d) => wgpu::LoadOp::Clear(d.clamp(0.0, 1.0)),
                    None => wgpu::LoadOp::Load,
                },
                store: wgpu::StoreOp::Store,
            };
            let stencil_ops = wgpu::Operations {
                load: match active.clear_stencil {
                    Some(s) => wgpu::LoadOp::Clear(s),
                    None => wgpu::LoadOp::Load,
                },
                store: wgpu::StoreOp::Store,
            };
            let depth_attachment = wgpu::RenderPassDepthStencilAttachment {
                view: &depth_res.view,
                depth_ops: Some(depth_ops),
                stencil_ops: Some(stencil_ops),
            };
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("dpr-vk-frame-pass"),
                color_attachments: &[Some(color_attachment)],
                depth_stencil_attachment: Some(depth_attachment),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            let tw = width as i32;
            let th = height as i32;
            for pd in &prepared {
                if !pd.ready {
                    continue;
                }
                // Scissor is in GL bottom-origin framebuffer rows, which is
                // exactly the texture row index in our bottom-up layout.
                let sc = match pd.scissor {
                    Some((x, y, w, h)) => {
                        let x0 = x.max(0);
                        let y0 = y.max(0);
                        let x1 = x.saturating_add(w.max(0)).min(tw);
                        let y1 = y.saturating_add(h.max(0)).min(th);
                        if x1 <= x0 || y1 <= y0 {
                            continue;
                        }
                        Some((x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
                    }
                    None => Some((0, 0, width, height)),
                };
                // wgpu requires the viewport to be inside the attachment.
                // GL tolerates out-of-range viewports (clipping at the edge);
                // clamp here to avoid validation panics. In-range viewports
                // (the normal case) are passed through unchanged.
                let vp = match pd.viewport {
                    Some((x, y, w, h)) => {
                        if w <= 0 || h <= 0 {
                            continue;
                        }
                        let x0 = x.max(0);
                        let y0 = y.max(0);
                        let x1 = x.saturating_add(w).min(tw);
                        let y1 = y.saturating_add(h).min(th);
                        if x1 <= x0 || y1 <= y0 {
                            continue;
                        }
                        (x0, y0, x1 - x0, y1 - y0)
                    }
                    None => (0, 0, tw, th),
                };
                rp.set_pipeline(&pd.pipeline);
                rp.set_stencil_reference(pd.stencil_reference);
                rp.set_viewport(vp.0 as f32, vp.1 as f32, vp.2 as f32, vp.3 as f32, 0.0, 1.0);
                if let Some((x, y, w, h)) = sc {
                    rp.set_scissor_rect(x, y, w, h);
                }
                rp.set_bind_group(0, &pd.bind_group, &[]);
                for (slot, res) in &pd.vertex_buffers {
                    rp.set_vertex_buffer(*slot, res.buffer.slice(..));
                }
                if let Some((res, fmt, start, count, inst)) = &pd.index {
                    rp.set_index_buffer(res.buffer.slice(..), *fmt);
                    if *count > 0 && *inst > 0 {
                        rp.draw_indexed(*start..*start + *count, 0, 0..*inst);
                    }
                }
            }
        }
        self.queue.submit(Some(encoder.finish()));
    }

    pub fn copy_default_to_texture(&mut self, dst: Texture) {
        self.flush_active_pass_keep();
        let def = self.vk_default_texture();
        let Some(dres) = texture::lookup_texture(dst.texture) else {
            return;
        };
        let w = def.width.min(dres.width);
        let h = def.height.min(dres.height);
        if w == 0 || h == 0 {
            return;
        }
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("dpr-vk-copy-default"),
        });
        encoder.copy_texture_to_texture(
            wgpu::ImageCopyTexture {
                texture: &def.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::ImageCopyTexture {
                texture: &dres.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.queue.submit(Some(encoder.finish()));
    }

    pub fn copy_texture_region(
        &mut self,
        src: Texture,
        src_origin: (i32, i32),
        dst: Texture,
        dst_origin: (i32, i32),
        size: (i32, i32),
    ) -> bool {
        self.flush_active_pass_keep();
        super::texture_from_operation(self, src, src_origin, dst, dst_origin, size)
    }

    pub fn read_texture_pixels(
        &mut self,
        tex: Texture,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        out: &mut [u8],
    ) -> bool {
        self.flush_active_pass_keep();
        let Some(res) = texture::lookup_texture(tex.texture) else {
            return false;
        };
        if !self.readback.submit(&self.device, &self.queue, &res.texture, x, y, w, h) {
            return false;
        }
        let mut tmp = Vec::new();
        if !self.wait_ready_readback_into(&mut tmp) {
            return false;
        }
        if out.len() < tmp.len() {
            return false;
        }
        out[..tmp.len()].copy_from_slice(&tmp);
        true
    }

    pub fn commit_frame(&mut self) {
        self.flush_active_pass();
        if self.surface.is_none() {
            return;
        }
        let (w, h) = {
            let (sw, sh) = self.screen_size();
            if sw <= 0.0 || sh <= 0.0 {
                return;
            }
            (sw as u32, sh as u32)
        };
        if self
            .surface_config
            .as_ref()
            .map(|c| c.width != w || c.height != h)
            .unwrap_or(true)
        {
            self.configure_surface(w, h);
        }
        let frame = {
            let mut retried = false;
            loop {
                let result = match self.surface.as_ref() {
                    Some(surface) => surface.get_current_texture(),
                    None => return,
                };
                match result {
                    Ok(f) => break f,
                    Err(err) => {
                        eprintln!("[wgpu] get_current_texture failed: {err:?}");
                        if !retried
                            && matches!(
                                err,
                                wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated
                            )
                        {
                            retried = true;
                            self.configure_surface(w, h);
                            if self.surface.is_none() {
                                return;
                            }
                            continue;
                        }
                        // Timeout / 第二次 Lost/Outdated 等：本帧跳过，至少留下日志，
                        // 避免静默黑屏。
                        return;
                    }
                }
            }
        };
        let def = self.vk_default_texture();
        let cached_present_bg = self.present_bg_cache.clone();
        let bind_group = match cached_present_bg {
            Some((w, h, fmt, bg))
                if w == def.width && h == def.height && fmt == self.surface_format =>
            {
                bg
            }
            _ => {
                let bg = Arc::new(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("dpr-vk-present-bg"),
                    layout: &self.present_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&def.view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.present_sampler),
                        },
                    ],
                }));
                self.present_bg_cache =
                    Some((def.width, def.height, self.surface_format, bg.clone()));
                bg
            }
        };
        let frame_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("dpr-vk-present-enc"),
        });
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("dpr-vk-present-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &frame_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rp.set_pipeline(&self.present_pipeline);
            rp.set_bind_group(0, &bind_group, &[]);
            rp.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
        frame.present();
    }

    fn build_pipeline(&mut self, pip_idx: usize, samples: u32) -> wgpu::RenderPipeline {
        let pr = &self.pipelines[pip_idx];
        let sh = &self.shaders[pr.shader];
        let attr_sets: Vec<Vec<wgpu::VertexAttribute>> = pr
            .vertex_buffers
            .iter()
            .map(|spec| {
                spec.attributes
                    .iter()
                    .map(|(loc, offset, fmt)| wgpu::VertexAttribute {
                        format: fmt.wgpu(),
                        offset: *offset,
                        shader_location: *loc,
                    })
                    .collect()
            })
            .collect();
        let vertex_buffers: Vec<wgpu::VertexBufferLayout> = pr
            .vertex_buffers
            .iter()
            .enumerate()
            .map(|(i, spec)| wgpu::VertexBufferLayout {
                array_stride: spec.stride.max(1),
                step_mode: spec.step_mode,
                attributes: &attr_sets[i],
            })
            .collect();
        let params = pr.params;
        let cull_mode = match params.cull_face {
            CullFace::Nothing => None,
            CullFace::Front => Some(wgpu::Face::Front),
            CullFace::Back => Some(wgpu::Face::Back),
        };
        // Vertex shaders negate clip-space Y to reproduce GL's bottom-up
        // framebuffer orientation, which also flips triangle winding relative
        // to wgpu's front-face convention; swap the mapping accordingly.
        let front_face = match params.front_face_order {
            FrontFaceOrder::Clockwise => wgpu::FrontFace::Ccw,
            FrontFaceOrder::CounterClockwise => wgpu::FrontFace::Cw,
        };
        let topology = match params.primitive_type {
            PrimitiveType::Triangles => wgpu::PrimitiveTopology::TriangleList,
            PrimitiveType::Lines => wgpu::PrimitiveTopology::LineList,
        };
        let blend = match params.color_blend.or(params.alpha_blend) {
            Some(color_blend) => {
                let alpha_blend = params.alpha_blend.unwrap_or(color_blend);
                Some(wgpu::BlendState {
                    color: blend_component(color_blend),
                    alpha: blend_component(alpha_blend),
                })
            }
            None => None,
        };
        let (cw, cx, cy, cz) = params.color_write;
        let mut write_mask = wgpu::ColorWrites::empty();
        if cw { write_mask |= wgpu::ColorWrites::RED; }
        if cx { write_mask |= wgpu::ColorWrites::GREEN; }
        if cy { write_mask |= wgpu::ColorWrites::BLUE; }
        if cz { write_mask |= wgpu::ColorWrites::ALPHA; }
        // GL 后端只有在 depth_write 开启时才启用深度测试；深度比较函数用
        // depth_test。这里保持同样语义，否则默认的 depth_test=Less 会导致
        // 2D 绘制被未初始化的深度值裁掉。
        let depth_compare = if params.depth_write {
            map_comparison(params.depth_test)
        } else {
            wgpu::CompareFunction::Always
        };
        let stencil = match params.stencil_test {
            Some(st) => wgpu::StencilState {
                front: map_stencil_face(st.front),
                back: map_stencil_face(st.back),
                // wgpu 的读写掩码不区分正反面；取并集覆盖两面用到的位。
                read_mask: st.front.test_mask | st.back.test_mask,
                write_mask: st.front.write_mask | st.back.write_mask,
            },
            None => wgpu::StencilState {
                front: wgpu::StencilFaceState {
                    compare: wgpu::CompareFunction::Always,
                    fail_op: wgpu::StencilOperation::Keep,
                    depth_fail_op: wgpu::StencilOperation::Keep,
                    pass_op: wgpu::StencilOperation::Keep,
                },
                back: wgpu::StencilFaceState {
                    compare: wgpu::CompareFunction::Always,
                    fail_op: wgpu::StencilOperation::Keep,
                    depth_fail_op: wgpu::StencilOperation::Keep,
                    pass_op: wgpu::StencilOperation::Keep,
                },
                read_mask: 0,
                write_mask: 0,
            },
        };
        let bias = match params.depth_write_offset {
            Some((factor, units)) => wgpu::DepthBiasState {
                constant: units.round() as i32,
                slope_scale: factor,
                clamp: 0.0,
            },
            None => wgpu::DepthBiasState::default(),
        };
        let depth_stencil = Some(wgpu::DepthStencilState {
            format: DEPTH_STENCIL_FORMAT,
            depth_write_enabled: params.depth_write,
            depth_compare,
            stencil,
            bias,
        });
        let descriptor = wgpu::RenderPipelineDescriptor {
            label: Some("dpr-vk-pipeline"),
            layout: Some(&pr.pipeline_layout),
            vertex: wgpu::VertexState {
                module: &sh.vs_module,
                entry_point: "main",
                compilation_options: Default::default(),
                buffers: &vertex_buffers,
            },
            primitive: wgpu::PrimitiveState {
                topology,
                strip_index_format: None,
                front_face,
                cull_mode,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil,
            multisample: wgpu::MultisampleState {
                count: samples.max(1),
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            fragment: Some(wgpu::FragmentState {
                module: &sh.fs_module,
                entry_point: "main",
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: TARGET_FORMAT,
                    blend,
                    write_mask,
                })],
            }),
            multiview: None,
        };
        self.device.create_render_pipeline(&descriptor)
    }
}

fn pack_uniforms(compiled: &shader::CompiledShader, src: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; compiled.uniform_block_size.max(16)];
    for f in &compiled.uniform_fields {
        let count = f.array.unwrap_or(1).max(1);
        if let Some(src_offset) = f.src_offset {
            if f.src_size > 0 {
                let elem_src = f.src_size / count;
                let elem_dst = f.size / count;
                for k in 0..count {
                    let s0 = src_offset + k * elem_src;
                    let d0 = f.offset + k * elem_dst;
                    if s0 >= src.len() || d0 >= out.len() {
                        break;
                    }
                    let n = elem_src.min(elem_dst).min(src.len() - s0).min(out.len() - d0);
                    out[d0..d0 + n].copy_from_slice(&src[s0..s0 + n]);
                }
            }
        }
        if !f.src_elems.is_empty() {
            let elem_dst = if count > 0 { f.size / count } else { 0 };
            for (k, &(s0, ssz)) in f.src_elems.iter().enumerate() {
                if ssz == 0 || k >= count {
                    continue;
                }
                let d0 = f.offset + k * elem_dst;
                if s0 >= src.len() || d0 >= out.len() {
                    continue;
                }
                let n = ssz.min(elem_dst).min(src.len() - s0).min(out.len() - d0);
                out[d0..d0 + n].copy_from_slice(&src[s0..s0 + n]);
            }
        }
    }
    out
}

fn map_equation(e: Equation) -> wgpu::BlendOperation {
    match e {
        Equation::Add => wgpu::BlendOperation::Add,
        Equation::Subtract => wgpu::BlendOperation::Subtract,
        Equation::ReverseSubtract => wgpu::BlendOperation::ReverseSubtract,
    }
}

fn map_blend_value(v: BlendValue) -> wgpu::BlendFactor {
    match v {
        BlendValue::SourceColor => wgpu::BlendFactor::Src,
        BlendValue::SourceAlpha => wgpu::BlendFactor::SrcAlpha,
        BlendValue::DestinationColor => wgpu::BlendFactor::Dst,
        BlendValue::DestinationAlpha => wgpu::BlendFactor::DstAlpha,
    }
}

fn map_blend_factor(f: BlendFactor) -> wgpu::BlendFactor {
    match f {
        BlendFactor::Zero => wgpu::BlendFactor::Zero,
        BlendFactor::One => wgpu::BlendFactor::One,
        BlendFactor::Value(v) => map_blend_value(v),
        BlendFactor::OneMinusValue(v) => match v {
            BlendValue::SourceColor => wgpu::BlendFactor::OneMinusSrc,
            BlendValue::SourceAlpha => wgpu::BlendFactor::OneMinusSrcAlpha,
            BlendValue::DestinationColor => wgpu::BlendFactor::OneMinusDst,
            BlendValue::DestinationAlpha => wgpu::BlendFactor::OneMinusDstAlpha,
        },
        BlendFactor::SourceAlphaSaturate => wgpu::BlendFactor::SrcAlphaSaturated,
    }
}

fn blend_component(s: BlendState) -> wgpu::BlendComponent {
    wgpu::BlendComponent {
        operation: map_equation(s.equation),
        src_factor: map_blend_factor(s.sfactor),
        dst_factor: map_blend_factor(s.dfactor),
    }
}

fn map_comparison(c: Comparison) -> wgpu::CompareFunction {
    match c {
        Comparison::Never => wgpu::CompareFunction::Never,
        Comparison::Always => wgpu::CompareFunction::Always,
        Comparison::Less => wgpu::CompareFunction::Less,
        Comparison::Equal => wgpu::CompareFunction::Equal,
        Comparison::LessOrEqual => wgpu::CompareFunction::LessEqual,
        Comparison::Greater => wgpu::CompareFunction::Greater,
        Comparison::NotEqual => wgpu::CompareFunction::NotEqual,
        Comparison::GreaterOrEqual => wgpu::CompareFunction::GreaterEqual,
    }
}

fn map_compare_func(c: CompareFunc) -> wgpu::CompareFunction {
    match c {
        CompareFunc::Never => wgpu::CompareFunction::Never,
        CompareFunc::Always => wgpu::CompareFunction::Always,
        CompareFunc::Less => wgpu::CompareFunction::Less,
        CompareFunc::Equal => wgpu::CompareFunction::Equal,
        CompareFunc::LessOrEqual => wgpu::CompareFunction::LessEqual,
        CompareFunc::Greater => wgpu::CompareFunction::Greater,
        CompareFunc::NotEqual => wgpu::CompareFunction::NotEqual,
        CompareFunc::GreaterOrEqual => wgpu::CompareFunction::GreaterEqual,
    }
}

fn map_stencil_op(op: StencilOp) -> wgpu::StencilOperation {
    match op {
        StencilOp::Keep => wgpu::StencilOperation::Keep,
        StencilOp::Zero => wgpu::StencilOperation::Zero,
        StencilOp::Replace => wgpu::StencilOperation::Replace,
        StencilOp::IncrementClamp => wgpu::StencilOperation::IncrementClamp,
        StencilOp::DecrementClamp => wgpu::StencilOperation::DecrementClamp,
        StencilOp::Invert => wgpu::StencilOperation::Invert,
        StencilOp::IncrementWrap => wgpu::StencilOperation::IncrementWrap,
        StencilOp::DecrementWrap => wgpu::StencilOperation::DecrementWrap,
    }
}

fn map_stencil_face(face: super::StencilFaceState) -> wgpu::StencilFaceState {
    wgpu::StencilFaceState {
        compare: map_compare_func(face.test_func),
        fail_op: map_stencil_op(face.fail_op),
        depth_fail_op: map_stencil_op(face.depth_fail_op),
        pass_op: map_stencil_op(face.pass_op),
    }
}

fn create_fallback_texture(device: Arc<wgpu::Device>, queue: Arc<wgpu::Queue>) -> Arc<TextureRes> {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("dpr-vk-fallback"),
        size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mip_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    queue.write_texture(
        wgpu::ImageCopyTexture {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &[0u8, 0, 0, 255],
        wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(1) },
        wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
    );
    Arc::new(TextureRes {
        id: 0,
        texture,
        view,
        mip_view,
        width: 1,
        height: 1,
        format: TextureFormat::RGBA8,
        wgpu_format: wgpu::TextureFormat::Rgba8Unorm,
        mip_levels: 1,
        filter: std::sync::atomic::AtomicU8::new(1),
        wrap: std::sync::atomic::AtomicU8::new(2),
        mip_linear: std::sync::atomic::AtomicBool::new(false),
        device: device.clone(),
        queue: queue.clone(),
        samplers: std::sync::Mutex::new(HashMap::new()),
    })
}

fn create_present_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout, wgpu::Sampler) {
    // Flip V while copying the offscreen default texture to the swapchain:
    // row 0 of the default texture is GL's bottom row.
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("dpr-vk-present-shader"),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(r#"
struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> VsOut {
  var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
  var o: VsOut;
  let q = p[i];
  o.pos = vec4<f32>(q, 0.0, 1.0);
  o.uv = vec2<f32>((q.x + 1.0) * 0.5, (q.y + 1.0) * 0.5);
  return o;
}
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@fragment fn fs(in: VsOut) -> @location(0) vec4<f32> {
  return textureSample(t, s, in.uv);
}
"#)),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("dpr-vk-present-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("dpr-vk-present-pl"),
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("dpr-vk-present-pipeline"),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: "vs",
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: "fs",
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview: None,
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("dpr-vk-present-sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    (pipeline, bgl, sampler)
}

/// `Device::pop_error_scope()` 的 future 只有在设备被 poll 推进后才会完成。
/// 在渲染线程上直接 `pollster::block_on(...)` 会永远等下去（安卓 Vulkan 上表现为
/// 加载页卡在「加载中...」—— 谱面解析完后开始编译 fxaa / 资源材质，第一次走到这里就挂住）。
/// 这里手动轮流 poll future 与设备，直到错误作用域给出结果。
fn wait_error_scope(device: &wgpu::Device) -> Option<wgpu::Error> {
    use std::future::Future;
    use std::task::{Context, Poll, Wake, Waker};

    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: std::sync::Arc<Self>) {}
    }
    let waker = Waker::from(std::sync::Arc::new(NoopWake));
    let mut cx = Context::from_waker(&waker);
    let mut future = Box::pin(device.pop_error_scope());
    for _ in 0..100_000 {
        if let Poll::Ready(err) = future.as_mut().poll(&mut cx) {
            return err;
        }
        let _ = device.poll(wgpu::Maintain::Wait);
        std::thread::yield_now();
    }
    None
}

impl Shader {
    pub fn new(
        ctx: &mut GraphicsContext,
        vertex_shader: &str,
        fragment_shader: &str,
        meta: ShaderMeta,
    ) -> Result<Shader, ShaderError> {
        let compiled = shader::compile_shader(vertex_shader, fragment_shader, &meta)?;
        let device = ctx.vk_device().clone();
        // Turn wgpu/naga validation failures (e.g. a chart shader that rglsl
        // accepted but SPIR-V validation rejects) into a regular ShaderError
        // instead of tripping the device error handler.
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let vs_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("dpr-vk-vs"),
            source: wgpu::ShaderSource::SpirV(Cow::Owned(compiled.vs.clone())),
        });
        let fs_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("dpr-vk-fs"),
            source: wgpu::ShaderSource::SpirV(Cow::Owned(compiled.fs.clone())),
        });
        if let Some(err) = wait_error_scope(&device) {
            return Err(ShaderError::LinkError(format!(
                "Vulkan shader validation failed: {err}"
            )));
        }
        ctx.shaders.push(ShaderRes { compiled, vs_module, fs_module });
        Ok(Shader(ctx.shaders.len() - 1))
    }
}

impl RenderPass {
    pub fn from_raw(ctx: &mut GraphicsContext, _gl_fb: u32, dummy_texture: Texture) -> Self {
        let res = texture::lookup_texture(dummy_texture.texture);
        let (w, h) = match &res {
            Some(r) => (r.width.max(1), r.height.max(1)),
            None => (1, 1),
        };
        let depth = create_depth_res(&ctx.device, &ctx.queue, w, h, 1);
        ctx.passes.push(RenderPassRes {
            texture: dummy_texture,
            msaa: None,
            width: w,
            height: h,
            samples: 1,
            depth_texture: None,
            depth: Some(depth),
        });
        Self(ctx.passes.len() - 1)
    }

    pub fn new(
        ctx: &mut GraphicsContext,
        color_img: Texture,
        depth_img: impl Into<Option<Texture>>,
    ) -> RenderPass {
        Self::new_msaa(ctx, color_img, 1, depth_img)
    }

    pub fn new_msaa(
        ctx: &mut GraphicsContext,
        color_img: Texture,
        samples: u32,
        depth_img: impl Into<Option<Texture>>,
    ) -> RenderPass {
        let res = texture::lookup_texture(color_img.texture).expect("render pass color texture missing");
        let device = ctx.device.clone();
        let samples = samples.max(1).min(ctx.max_msaa_samples.max(1));
        let msaa = if samples > 1 {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("dpr-vk-msaa-color"),
                size: wgpu::Extent3d {
                    width: res.width.max(1),
                    height: res.height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            Some(Arc::new(MsaaRes { _texture: tex, view }))
        } else {
            None
        };
        let depth = create_depth_res(&ctx.device, &ctx.queue, res.width, res.height, samples.max(1));
        ctx.passes.push(RenderPassRes {
            texture: color_img,
            msaa,
            width: res.width,
            height: res.height,
            samples: samples.max(1),
            depth_texture: depth_img.into(),
            depth: Some(depth),
        });
        Self(ctx.passes.len() - 1)
    }

    pub fn gl_internal_id(&self, _ctx: &mut GraphicsContext) -> u32 {
        (self.0 + 1) as u32
    }

    pub fn texture(&self, ctx: &mut GraphicsContext) -> Texture {
        ctx.passes[self.0].texture
    }

    pub fn delete(&self, ctx: &mut GraphicsContext) {
        if self.0 >= ctx.passes.len() {
            return;
        }
        let texture = ctx.passes[self.0].texture;
        let depth_texture = ctx.passes[self.0].depth_texture;
        ctx.passes[self.0].msaa = None;
        ctx.passes[self.0].depth = None;
        texture.delete();
        if let Some(d) = depth_texture {
            d.delete();
        }
    }
}

impl Pipeline {
    pub fn new(
        ctx: &mut GraphicsContext,
        buffer_layout: &[super::BufferLayout],
        attributes: &[VertexAttribute],
        shader: Shader,
    ) -> Pipeline {
        Self::with_params(ctx, buffer_layout, attributes, shader, Default::default())
    }

    pub fn with_params(
        ctx: &mut GraphicsContext,
        buffer_layout: &[super::BufferLayout],
        attributes: &[VertexAttribute],
        shader: Shader,
        params: PipelineParams,
    ) -> Pipeline {
        let compiled = &ctx.shaders[shader.0].compiled;
        // Compute per-buffer stride and attributes.
        let mut buffer_indices: Vec<usize> = attributes.iter().map(|a| a.buffer_index).collect();
        buffer_indices.sort_unstable();
        buffer_indices.dedup();

        let mut specs: Vec<VertexBufferSpec> = Vec::new();
        for buffer_index in buffer_indices {
            let layout = buffer_layout.get(buffer_index).cloned().unwrap_or_default();
            let stride: u64 = if layout.stride > 0 {
                layout.stride as u64
            } else {
                attributes
                    .iter()
                    .filter(|a| a.buffer_index == buffer_index)
                    .map(|a| a.format.byte_len() as u64)
                    .sum()
            };
            let mut offset: u64 = 0;
            let mut attrs: Vec<(u32, u64, VertexFormat)> = Vec::new();
            for attr in attributes.iter().filter(|a| a.buffer_index == buffer_index) {
                let loc = compiled.attr_locations.get(attr.name).copied();
                let mut fmt = attr.format;
                let mut count = 1usize;
                if fmt == VertexFormat::Mat4 {
                    fmt = VertexFormat::Float4;
                    count = 4;
                }
                for k in 0..count {
                    if let Some(l) = loc {
                        attrs.push((l + k as u32, offset, fmt));
                    }
                    offset += fmt.byte_len() as u64;
                }
            }
            if attrs.is_empty() {
                continue;
            }
            let step_mode = match layout.step_func {
                VertexStep::PerVertex => wgpu::VertexStepMode::Vertex,
                VertexStep::PerInstance => wgpu::VertexStepMode::Instance,
            };
            specs.push(VertexBufferSpec {
                buffer_index,
                stride,
                step_mode,
                attributes: attrs,
            });
        }

        let base = if compiled.uniform_fields.is_empty() { 0u32 } else { 1u32 };
        let mut bgl_entries: Vec<wgpu::BindGroupLayoutEntry> = Vec::new();
        if base == 1 {
            bgl_entries.push(wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        compiled.uniform_block_size.max(16) as u64,
                    ),
                },
                count: None,
            });
        }
        for i in 0..compiled.images.len() {
            let tb = base + 2 * i as u32;
            bgl_entries.push(wgpu::BindGroupLayoutEntry {
                binding: tb,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            });
            bgl_entries.push(wgpu::BindGroupLayoutEntry {
                binding: tb + 1,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            });
        }
        let bind_group_layout = ctx.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("dpr-vk-bgl"),
            entries: &bgl_entries,
        });
        let pipeline_layout = ctx.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("dpr-vk-pl"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });
        ctx.pipelines.push(PipelineRes {
            shader: shader.0,
            bind_group_layout,
            pipeline_layout,
            vertex_buffers: specs,
            params,
            cache: HashMap::new(),
        });
        Pipeline(ctx.pipelines.len() - 1)
    }

    pub fn set_blend(&self, ctx: &mut GraphicsContext, color_blend: Option<BlendState>) {
        let p = &mut ctx.pipelines[self.0];
        p.params.color_blend = color_blend;
        p.cache.clear();
    }
}

fn write_buffer_aligned(queue: &wgpu::Queue, buffer: &wgpu::Buffer, data: &[u8]) {
    if data.is_empty() {
        return;
    }
    let aligned = (data.len() + 3) & !3;
    if aligned == data.len() {
        queue.write_buffer(buffer, 0, data);
    } else {
        let mut padded = data.to_vec();
        padded.resize(aligned, 0);
        queue.write_buffer(buffer, 0, &padded);
    }
}

impl Buffer {
    fn create_raw(ctx: &mut GraphicsContext, bytes: &[u8], index_type: Option<IndexType>) -> Buffer {
        let id = super::NEXT_BUF_ID.fetch_add(1, Ordering::Relaxed);
        let size = bytes.len();
        // wgpu copy operations require 4-byte aligned sizes; keep the logical
        // size reported to callers unchanged but allocate padded storage.
        let alloc = ((size.max(1) + 3) & !3) as u64;
        let buf = ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dpr-vk-buffer"),
            size: alloc,
            usage: wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::INDEX
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        write_buffer_aligned(&ctx.queue, &buf, bytes);
        buffers().lock().unwrap().insert(
            id,
            Arc::new(BufferRes { buffer: buf, queue: ctx.queue.clone() }),
        );
        let buffer_type = if index_type.is_some() {
            BufferType::IndexBuffer
        } else {
            BufferType::VertexBuffer
        };
        Buffer { id, buffer_type, size, index_type }
    }

    pub fn immutable<T>(ctx: &mut GraphicsContext, buffer_type: BufferType, data: &[T]) -> Buffer {
        let bytes = unsafe {
            std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data))
        };
        let index_type = if buffer_type == BufferType::IndexBuffer {
            Some(IndexType::for_type::<T>())
        } else {
            None
        };
        Self::create_raw(ctx, bytes, index_type)
    }

    pub fn stream(ctx: &mut GraphicsContext, buffer_type: BufferType, size: usize) -> Buffer {
        let index_type = if buffer_type == BufferType::IndexBuffer {
            Some(IndexType::Short)
        } else {
            None
        };
        let bytes = vec![0u8; size];
        Self::create_raw(ctx, &bytes, index_type)
    }

    pub fn index_stream(ctx: &mut GraphicsContext, index_type: IndexType, size: usize) -> Buffer {
        let bytes = vec![0u8; size];
        Self::create_raw(ctx, &bytes, Some(index_type))
    }

    pub fn update<T>(&self, ctx: &mut GraphicsContext, data: &[T]) {
        if self.buffer_type == BufferType::IndexBuffer {
            assert!(self.index_type.is_some());
            assert!(self.index_type.unwrap() == IndexType::for_type::<T>());
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data))
        };
        assert!(bytes.len() <= self.size);
        if let Some(res) = lookup_buffer(self.id) {
            write_buffer_aligned(&res.queue, &res.buffer, bytes);
        }
        let _ = ctx;
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn delete(&self) {
        buffers().lock().unwrap().remove(&self.id);
    }
}
