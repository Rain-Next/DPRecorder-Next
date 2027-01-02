//! wgpu-backed texture objects for the Vulkan backend.

use super::Context;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// List of all the possible formats of input data when uploading to texture.
#[repr(u8)]
#[derive(Debug, PartialEq, Eq, Clone, Copy, Hash)]
pub enum TextureFormat {
    RGB8,
    RGBA8,
    Depth,
    Alpha,
    LuminanceAlpha,
}

impl TextureFormat {
    pub fn size(self, width: u32, height: u32) -> u32 {
        let square = width * height;
        match self {
            TextureFormat::RGB8 => 3 * square,
            TextureFormat::RGBA8 => 4 * square,
            TextureFormat::Depth => 2 * square,
            TextureFormat::Alpha => 1 * square,
            TextureFormat::LuminanceAlpha => 2 * square,
        }
    }
}

impl Default for TextureFormat {
    fn default() -> Self {
        TextureFormat::RGBA8
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum TextureWrap {
    Repeat,
    Mirror,
    Clamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Hash)]
pub enum FilterMode {
    Linear,
    Nearest,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum TextureAccess {
    Static,
    RenderTarget,
}

#[derive(Debug, Copy, Clone)]
pub struct TextureParams {
    pub format: TextureFormat,
    pub wrap: TextureWrap,
    pub filter: FilterMode,
    pub width: u32,
    pub height: u32,
}

impl Default for TextureParams {
    fn default() -> Self {
        TextureParams {
            format: TextureFormat::RGBA8,
            wrap: TextureWrap::Clamp,
            filter: FilterMode::Linear,
            width: 0,
            height: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Hash)]
pub struct Texture {
    pub(crate) texture: u32,
    pub width: u32,
    pub height: u32,
    pub format: TextureFormat,
}

pub struct TextureRes {
    pub id: u32,
    pub texture: wgpu::Texture,
    /// Base level only (mip 0) view: render target attachments, copies,
    /// present and readback must never see uninitialized mip levels.
    pub view: wgpu::TextureView,
    /// Full mip chain view, used for sampling only after generate_mipmaps().
    pub mip_view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
    pub format: TextureFormat,
    pub wgpu_format: wgpu::TextureFormat,
    pub mip_levels: u32,
    pub(crate) filter: AtomicU8,
    pub(crate) wrap: AtomicU8,
    pub(crate) mip_linear: AtomicBool,
    pub(crate) device: Arc<wgpu::Device>,
    pub(crate) queue: Arc<wgpu::Queue>,
    pub(crate) samplers: Mutex<HashMap<(u8, u8, bool), Arc<wgpu::Sampler>>>,
}

impl TextureRes {
    pub(crate) fn filter_mode(&self) -> FilterMode {
        if self.filter.load(Ordering::Relaxed) == 0 {
            FilterMode::Nearest
        } else {
            FilterMode::Linear
        }
    }
    pub(crate) fn set_filter_mode(&self, f: FilterMode) {
        self.filter.store(if f == FilterMode::Nearest { 0 } else { 1 }, Ordering::Relaxed);
    }
    pub(crate) fn wrap_mode(&self) -> TextureWrap {
        match self.wrap.load(Ordering::Relaxed) {
            0 => TextureWrap::Repeat,
            1 => TextureWrap::Mirror,
            _ => TextureWrap::Clamp,
        }
    }
    pub(crate) fn set_wrap_mode(&self, w: TextureWrap) {
        let v = match w {
            TextureWrap::Repeat => 0,
            TextureWrap::Mirror => 1,
            TextureWrap::Clamp => 2,
        };
        self.wrap.store(v, Ordering::Relaxed);
    }
    pub(crate) fn set_mip_linear(&self) {
        self.mip_linear.store(true, Ordering::Relaxed);
    }
    /// View to bind when sampling: full mip chain only after mipmaps were
    /// generated, otherwise level 0 so minification never reads garbage.
    pub(crate) fn bind_view(&self) -> &wgpu::TextureView {
        if self.mip_linear.load(Ordering::Relaxed) {
            &self.mip_view
        } else {
            &self.view
        }
    }
    pub(crate) fn sampler(&self) -> Arc<wgpu::Sampler> {
        let key = (
            self.filter.load(Ordering::Relaxed),
            self.wrap.load(Ordering::Relaxed),
            self.mip_linear.load(Ordering::Relaxed),
        );
        let mut cache = self.samplers.lock().unwrap();
        if let Some(s) = cache.get(&key) {
            return s.clone();
        }
        let (filter, mip_filter) = if key.0 == 0 {
            (wgpu::FilterMode::Nearest, wgpu::FilterMode::Nearest)
        } else {
            (wgpu::FilterMode::Linear, wgpu::FilterMode::Linear)
        };
        let address = match key.1 {
            0 => wgpu::AddressMode::Repeat,
            1 => wgpu::AddressMode::MirrorRepeat,
            _ => wgpu::AddressMode::ClampToEdge,
        };
        let s = self.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("dpr-vk-texture-sampler"),
            address_mode_u: address,
            address_mode_v: address,
            address_mode_w: address,
            mag_filter: filter,
            min_filter: filter,
            mipmap_filter: if key.2 { wgpu::FilterMode::Linear } else { mip_filter },
            ..Default::default()
        });
        let s = Arc::new(s);
        cache.insert(key, s.clone());
        s
    }
}

static NEXT_ID: AtomicU32 = AtomicU32::new(1);
static TEXTURES: OnceLock<Mutex<HashMap<u32, Arc<TextureRes>>>> = OnceLock::new();
/// Bumped whenever a texture is inserted/removed/recreated so cached bind
/// groups never keep stale VkImage views alive after a chart reload.
pub(crate) static TEXTURE_GEN: AtomicU64 = AtomicU64::new(0);

fn registry() -> &'static Mutex<HashMap<u32, Arc<TextureRes>>> {
    TEXTURES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn lookup_texture(id: u32) -> Option<Arc<TextureRes>> {
    registry().lock().unwrap().get(&id).cloned()
}

pub(crate) fn insert_texture(res: Arc<TextureRes>) {
    registry().lock().unwrap().insert(res.id, res);
    TEXTURE_GEN.fetch_add(1, Ordering::Release);
}

pub(crate) fn remove_texture(id: u32) {
    registry().lock().unwrap().remove(&id);
    TEXTURE_GEN.fetch_add(1, Ordering::Release);
}

fn wgpu_format(format: TextureFormat) -> wgpu::TextureFormat {
    match format {
        TextureFormat::RGB8 | TextureFormat::RGBA8 => wgpu::TextureFormat::Rgba8Unorm,
        // Depth textures are not used by the engine; keep a color-compatible format
        // so accidental allocations don't fail pipeline validation.
        TextureFormat::Depth => wgpu::TextureFormat::Rgba8Unorm,
        TextureFormat::Alpha | TextureFormat::LuminanceAlpha => wgpu::TextureFormat::Rgba8Unorm,
    }
}

fn mip_levels_for(w: u32, h: u32) -> u32 {
    let m = w.max(h).max(1);
    32 - m.leading_zeros()
}

/// Expand/repack an upload into RGBA8 rows padded to 256 bytes (wgpu staging rule).
pub(crate) fn prepare_upload(
    format: TextureFormat,
    w: u32,
    h: u32,
    bytes: &[u8],
) -> (Vec<u8>, u32) {
    let w = w as usize;
    let h = h as usize;
    let row_stride = super::align256(w * 4);
    let mut out = vec![0u8; row_stride * h];
    match format {
        TextureFormat::RGBA8 => {
            for y in 0..h {
                out[y * row_stride..y * row_stride + w * 4]
                    .copy_from_slice(&bytes[y * w * 4..(y + 1) * w * 4]);
            }
        }
        TextureFormat::RGB8 => {
            for y in 0..h {
                for x in 0..w {
                    let s = (y * w + x) * 3;
                    let d = y * row_stride + x * 4;
                    out[d] = bytes[s];
                    out[d + 1] = bytes[s + 1];
                    out[d + 2] = bytes[s + 2];
                    out[d + 3] = 255;
                }
            }
        }
        TextureFormat::Alpha => {
            for y in 0..h {
                for x in 0..w {
                    let s = y * w + x;
                    let d = y * row_stride + x * 4;
                    // GL desktop path swizzles R -> A and zeroes R/G/B.
                    out[d] = 0;
                    out[d + 1] = 0;
                    out[d + 2] = 0;
                    out[d + 3] = bytes[s];
                }
            }
        }
        TextureFormat::LuminanceAlpha => {
            for y in 0..h {
                for x in 0..w {
                    let s = (y * w + x) * 2;
                    let d = y * row_stride + x * 4;
                    out[d] = bytes[s];
                    out[d + 1] = 0;
                    out[d + 2] = 0;
                    out[d + 3] = bytes[s + 1];
                }
            }
        }
        TextureFormat::Depth => {}
    }
    (out, row_stride as u32)
}

fn create_res(
    ctx: &Context,
    width: u32,
    height: u32,
    format: TextureFormat,
    filter: FilterMode,
    wrap: TextureWrap,
    access: TextureAccess,
    bytes: Option<&[u8]>,
) -> Arc<TextureRes> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let w = width.max(1);
    let h = height.max(1);
    // Render targets are never mipmapped; allocating a full chain for every
    // chart/effect target wastes ~33% VRAM and driver initialisation time.
    let mip_levels = if access == TextureAccess::RenderTarget {
        1
    } else {
        mip_levels_for(w, h)
    };
    let device = ctx.vk_device().clone();
    let queue = ctx.vk_queue().clone();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("dpr-vk-texture"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: mip_levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu_format(format),
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mip_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        mip_level_count: Some(1),
        ..Default::default()
    });
    let res = Arc::new(TextureRes {
        id,
        texture,
        view,
        mip_view,
        width,
        height,
        format,
        wgpu_format: wgpu_format(format),
        mip_levels,
        filter: AtomicU8::new(if filter == FilterMode::Nearest { 0 } else { 1 }),
        wrap: AtomicU8::new(match wrap {
            TextureWrap::Repeat => 0,
            TextureWrap::Mirror => 1,
            TextureWrap::Clamp => 2,
        }),
        mip_linear: AtomicBool::new(false),
        device,
        queue,
        samplers: Mutex::new(HashMap::new()),
    });
    insert_texture(res.clone());
    if let Some(bytes) = bytes {
        upload_bytes(&res.queue, &res, 0, 0, width, height, format, bytes);
    }
    res
}

fn upload_bytes(
    queue: &wgpu::Queue,
    res: &TextureRes,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    format: TextureFormat,
    bytes: &[u8],
) {
    if width == 0 || height == 0 {
        return;
    }
    let (padded, stride) = prepare_upload(format, width, height, bytes);
    queue.write_texture(
        wgpu::ImageCopyTexture {
            texture: &res.texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        &padded,
        wgpu::ImageDataLayout {
            offset: 0,
            bytes_per_row: Some(stride),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

pub(crate) fn read_texture_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    let w = width.max(1);
    let h = height.max(1);
    let padded = super::align256(w as usize * 4) as u32;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("dpr-vk-readback"),
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("dpr-vk-readback-enc"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::ImageCopyTexture {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::ImageCopyBuffer {
            buffer: &buffer,
            layout: wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::Maintain::Wait);
    let mapped = match rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(Ok(())) => true,
        Ok(Err(err)) => {
            eprintln!("[wgpu] texture readback map failed: {err:?}");
            false
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            eprintln!("[wgpu] texture readback timed out after 5s");
            false
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            eprintln!("[wgpu] texture readback callback dropped");
            false
        }
    };
    if !mapped {
        return None;
    }
    let data = slice.get_mapped_range();
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        let src = y * padded as usize;
        out[y * w as usize * 4..(y + 1) * w as usize * 4]
            .copy_from_slice(&data[src..src + w as usize * 4]);
    }
    drop(data);
    buffer.unmap();
    Some(out)
}

/// Read a rectangular region of a texture as tightly packed RGBA8 rows.
pub(crate) fn read_texture_region_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> Option<Vec<u8>> {
    if x < 0 || y < 0 || w <= 0 || h <= 0 {
        return None;
    }
    let (x, y, w, h) = (x as u32, y as u32, w as u32, h as u32);
    if x + w > width || y + h > height {
        return None;
    }
    let full = read_texture_rgba(device, queue, texture, width, height)?;
    let mut out = vec![0u8; (w * h * 4) as usize];
    for row in 0..h as usize {
        let src = ((y as usize + row) * width as usize + x as usize) * 4;
        let dst = row * w as usize * 4;
        out[dst..dst + w as usize * 4].copy_from_slice(&full[src..src + w as usize * 4]);
    }
    Some(out)
}

impl Texture {
    pub fn empty() -> Texture {
        Texture {
            texture: 0,
            width: 0,
            height: 0,
            format: TextureFormat::RGBA8,
        }
    }

    pub fn gl_internal_id(&self) -> u32 {
        self.texture
    }

    pub unsafe fn from_raw_id(texture: u32, format: TextureFormat) -> Self {
        let (width, height) = lookup_texture(texture)
            .map(|r| (r.width, r.height))
            .unwrap_or((0, 0));
        Self {
            texture,
            width,
            height,
            format,
        }
    }

    pub fn delete(&self) {
        remove_texture(self.texture);
    }

    pub fn new(
        ctx: &mut Context,
        access: TextureAccess,
        bytes: Option<&[u8]>,
        params: TextureParams,
    ) -> Texture {
        if let Some(b) = bytes {
            assert_eq!(
                params.format.size(params.width, params.height) as usize,
                b.len(),
                "texture upload size mismatch"
            );
        }
        let res = create_res(
            ctx,
            params.width,
            params.height,
            params.format,
            params.filter,
            params.wrap,
            access,
            bytes,
        );
        Texture {
            texture: res.id,
            width: params.width,
            height: params.height,
            format: params.format,
        }
    }

    pub fn new_render_texture(ctx: &mut Context, params: TextureParams) -> Texture {
        Self::new(ctx, TextureAccess::RenderTarget, None, params)
    }

    pub fn from_data_and_format(ctx: &mut Context, bytes: &[u8], params: TextureParams) -> Texture {
        Self::new(ctx, TextureAccess::Static, Some(bytes), params)
    }

    pub fn from_rgba8(ctx: &mut Context, width: u16, height: u16, bytes: &[u8]) -> Texture {
        assert_eq!(width as usize * height as usize * 4, bytes.len());
        Self::from_data_and_format(
            ctx,
            bytes,
            TextureParams {
                width: width as _,
                height: height as _,
                format: TextureFormat::RGBA8,
                wrap: TextureWrap::Clamp,
                filter: FilterMode::Linear,
            },
        )
    }

    pub fn set_filter(&self, _ctx: &mut Context, filter: FilterMode) {
        if let Some(r) = lookup_texture(self.texture) {
            r.set_filter_mode(filter);
        }
    }

    pub fn set_wrap(&self, _ctx: &mut Context, wrap: TextureWrap) {
        if let Some(r) = lookup_texture(self.texture) {
            r.set_wrap_mode(wrap);
        }
    }

    pub fn generate_mipmaps(&self, ctx: &mut Context) {
        if let Some(r) = lookup_texture(self.texture) {
            if r.mip_levels > 1 {
                ctx.vk_generate_mipmaps(&r);
            }
            r.set_mip_linear();
        }
    }

    pub fn resize(&mut self, ctx: &mut Context, width: u32, height: u32, bytes: Option<&[u8]>) {
        let (filter, wrap) = lookup_texture(self.texture)
            .map(|r| (r.filter_mode(), r.wrap_mode()))
            .unwrap_or((FilterMode::Linear, TextureWrap::Clamp));
        if let Some(b) = bytes {
            assert_eq!(self.format.size(width, height) as usize, b.len());
        }
        self.recreate_stable(ctx, width, height, bytes, filter, wrap);
        self.width = width;
        self.height = height;
    }

    fn recreate_stable(
        &self,
        ctx: &mut Context,
        width: u32,
        height: u32,
        bytes: Option<&[u8]>,
        filter: FilterMode,
        wrap: TextureWrap,
    ) {
        let id = self.texture;
        let w = width.max(1);
        let h = height.max(1);
        let mip_levels = mip_levels_for(w, h);
        let device = ctx.vk_device().clone();
        let queue = ctx.vk_queue().clone();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dpr-vk-texture-resized"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: mip_levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu_format(self.format),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mip_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            mip_level_count: Some(1),
            ..Default::default()
        });
        let res = Arc::new(TextureRes {
            id,
            texture,
            view,
            mip_view,
            width,
            height,
            format: self.format,
            wgpu_format: wgpu_format(self.format),
            mip_levels,
            filter: AtomicU8::new(if filter == FilterMode::Nearest { 0 } else { 1 }),
            wrap: AtomicU8::new(match wrap {
                TextureWrap::Repeat => 0,
                TextureWrap::Mirror => 1,
                TextureWrap::Clamp => 2,
            }),
            mip_linear: AtomicBool::new(false),
            device,
            queue,
            samplers: Mutex::new(HashMap::new()),
        });
        insert_texture(res.clone());
        if let Some(b) = bytes {
            upload_bytes(&res.queue, &res, 0, 0, width, height, self.format, b);
        }
    }

    pub fn update(&self, ctx: &mut Context, bytes: &[u8]) {
        assert_eq!(self.size(self.width, self.height), bytes.len());
        self.update_texture_part(ctx, 0, 0, self.width as _, self.height as _, bytes);
    }

    pub fn update_texture_part(
        &self,
        _ctx: &mut Context,
        x_offset: i32,
        y_offset: i32,
        width: i32,
        height: i32,
        bytes: &[u8],
    ) {
        assert_eq!(self.size(width as u32, height as u32), bytes.len());
        assert!(x_offset >= 0 && y_offset >= 0);
        assert!(x_offset + width <= self.width as i32);
        assert!(y_offset + height <= self.height as i32);
        if let Some(res) = lookup_texture(self.texture) {
            upload_bytes(
                &res.queue,
                &res,
                x_offset as u32,
                y_offset as u32,
                width as u32,
                height as u32,
                self.format,
                bytes,
            );
        }
    }

    pub fn read_pixels(&self, bytes: &mut [u8]) {
        if self.format == TextureFormat::Alpha || self.format == TextureFormat::LuminanceAlpha {
            unimplemented!("read_pixels is not implement for Alpha and LuminanceAlpha textures");
        }
        let res = lookup_texture(self.texture).expect("read_pixels on unknown texture");
        let Some(rgba) =
            read_texture_rgba(&res.device, &res.queue, &res.texture, self.width, self.height)
        else {
            return;
        };
        match self.format {
            TextureFormat::RGBA8 => {
                bytes[..rgba.len()].copy_from_slice(&rgba);
            }
            TextureFormat::RGB8 => {
                for i in 0..(self.width * self.height) as usize {
                    bytes[i * 3] = rgba[i * 4];
                    bytes[i * 3 + 1] = rgba[i * 4 + 1];
                    bytes[i * 3 + 2] = rgba[i * 4 + 2];
                }
            }
            _ => {}
        }
    }

    #[inline]
    fn size(&self, width: u32, height: u32) -> usize {
        self.format.size(width, height) as usize
    }
}

impl TextureFormat {
    pub fn into_gl_params(self, _alpha_texture: bool) -> (u32, u32, u32) {
        match self {
            TextureFormat::RGB8 => (0x1907, 0x1907, 0x1401),
            TextureFormat::RGBA8 => (0x1908, 0x1908, 0x1401),
            TextureFormat::Depth => (0x1902, 0x1902, 0x1403),
            TextureFormat::Alpha => (0x8229, 0x1903, 0x1401),
            TextureFormat::LuminanceAlpha => (0x822B, 0x8227, 0x1401),
        }
    }
}
