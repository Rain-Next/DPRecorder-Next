//! wgpu rendering backend for miniquad: Vulkan on Windows/Linux/Android and
//! Metal on macOS/iOS. WASM/OHOS keep the original GL backend.
//! All offscreen textures use the GL memory layout (row 0 = bottom) by rendering
//! with an unflipped viewport; the default framebuffer is an offscreen texture
//! too and is vertically flipped while presenting to the swapchain.

pub mod texture;
mod shader;
mod draw;
mod readback;
use readback::ReadbackRing;
use draw::{create_depth_res, DepthRes};

use raw_window_handle::RawDisplayHandle;
use std::collections::HashMap;
use std::error::Error;
use std::fmt::{self, Display};
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex, OnceLock};
use std::cell::RefCell;

pub use texture::{
    FilterMode, Texture, TextureAccess, TextureFormat, TextureParams, TextureWrap,
};
use texture::TextureRes;

use crate::NativeDisplay;

pub(crate) fn align256(v: usize) -> usize {
    (v + 255) / 256 * 256
}

// ─────────────────────────── public miniquad types ───────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum UniformType {
    Float1,
    Float2,
    Float3,
    Float4,
    Int1,
    Int2,
    Int3,
    Int4,
    Mat4,
}

impl UniformType {
    pub fn size(&self) -> usize {
        match self {
            UniformType::Float1 => 4,
            UniformType::Float2 => 8,
            UniformType::Float3 => 12,
            UniformType::Float4 => 16,
            UniformType::Int1 => 4,
            UniformType::Int2 => 8,
            UniformType::Int3 => 12,
            UniformType::Int4 => 16,
            UniformType::Mat4 => 64,
        }
    }
}

#[derive(Clone)]
pub struct UniformDesc {
    pub(crate) name: String,
    pub(crate) uniform_type: UniformType,
    pub(crate) array_count: usize,
}

#[derive(Clone)]
pub struct UniformBlockLayout {
    pub uniforms: Vec<UniformDesc>,
}

impl UniformDesc {
    pub fn new(name: &str, uniform_type: UniformType) -> UniformDesc {
        UniformDesc {
            name: name.to_string(),
            uniform_type,
            array_count: 1,
        }
    }
    pub fn array(self, array_count: usize) -> UniformDesc {
        UniformDesc {
            array_count,
            ..self
        }
    }
}

#[derive(Clone)]
pub struct ShaderMeta {
    pub uniforms: UniformBlockLayout,
    pub images: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum VertexFormat {
    Float1,
    Float2,
    Float3,
    Float4,
    Byte1,
    Byte2,
    Byte3,
    Byte4,
    Short1,
    Short2,
    Short3,
    Short4,
    Int1,
    Int2,
    Int3,
    Int4,
    Mat4,
}

impl VertexFormat {
    pub fn size(&self) -> i32 {
        match self {
            VertexFormat::Float1 => 1,
            VertexFormat::Float2 => 2,
            VertexFormat::Float3 => 3,
            VertexFormat::Float4 => 4,
            VertexFormat::Byte1 => 1,
            VertexFormat::Byte2 => 2,
            VertexFormat::Byte3 => 3,
            VertexFormat::Byte4 => 4,
            VertexFormat::Short1 => 1,
            VertexFormat::Short2 => 2,
            VertexFormat::Short3 => 3,
            VertexFormat::Short4 => 4,
            VertexFormat::Int1 => 1,
            VertexFormat::Int2 => 2,
            VertexFormat::Int3 => 3,
            VertexFormat::Int4 => 4,
            VertexFormat::Mat4 => 16,
        }
    }

    pub fn byte_len(&self) -> i32 {
        match self {
            VertexFormat::Float1 => 4,
            VertexFormat::Float2 => 8,
            VertexFormat::Float3 => 12,
            VertexFormat::Float4 => 16,
            VertexFormat::Byte1 => 1,
            VertexFormat::Byte2 => 2,
            VertexFormat::Byte3 => 3,
            VertexFormat::Byte4 => 4,
            VertexFormat::Short1 => 2,
            VertexFormat::Short2 => 4,
            VertexFormat::Short3 => 6,
            VertexFormat::Short4 => 8,
            VertexFormat::Int1 => 4,
            VertexFormat::Int2 => 8,
            VertexFormat::Int3 => 12,
            VertexFormat::Int4 => 16,
            VertexFormat::Mat4 => 64,
        }
    }

    fn wgpu(&self) -> wgpu::VertexFormat {
        use wgpu::VertexFormat as W;
        match self {
            VertexFormat::Float1 => W::Float32,
            VertexFormat::Float2 => W::Float32x2,
            VertexFormat::Float3 => W::Float32x3,
            VertexFormat::Float4 => W::Float32x4,
            VertexFormat::Byte1 => W::Unorm8x4,
            VertexFormat::Byte2 => W::Unorm8x2,
            VertexFormat::Byte3 => W::Unorm8x4,
            VertexFormat::Byte4 => W::Unorm8x4,
            VertexFormat::Short1 => W::Unorm16x4,
            VertexFormat::Short2 => W::Unorm16x2,
            VertexFormat::Short3 => W::Unorm16x4,
            VertexFormat::Short4 => W::Unorm16x4,
            VertexFormat::Int1 => W::Sint32,
            VertexFormat::Int2 => W::Sint32x2,
            VertexFormat::Int3 => W::Sint32x3,
            VertexFormat::Int4 => W::Sint32x4,
            VertexFormat::Mat4 => W::Float32x4,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum VertexStep {
    PerVertex,
    PerInstance,
}
impl Default for VertexStep {
    fn default() -> VertexStep {
        VertexStep::PerVertex
    }
}

#[derive(Clone, Debug)]
pub struct BufferLayout {
    pub stride: i32,
    pub step_func: VertexStep,
    pub step_rate: i32,
}
impl Default for BufferLayout {
    fn default() -> BufferLayout {
        BufferLayout {
            stride: 0,
            step_func: VertexStep::PerVertex,
            step_rate: 1,
        }
    }
}

#[derive(Clone, Debug)]
pub struct VertexAttribute {
    pub name: &'static str,
    pub format: VertexFormat,
    pub buffer_index: usize,
}
impl VertexAttribute {
    pub const fn new(name: &'static str, format: VertexFormat) -> VertexAttribute {
        Self::with_buffer(name, format, 0)
    }
    pub const fn with_buffer(
        name: &'static str,
        format: VertexFormat,
        buffer_index: usize,
    ) -> VertexAttribute {
        VertexAttribute {
            name,
            format,
            buffer_index,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PipelineLayout {
    pub buffers: &'static [BufferLayout],
    pub attributes: &'static [VertexAttribute],
}

#[derive(Clone, Debug, Copy)]
pub enum ShaderType {
    Vertex,
    Fragment,
}

#[derive(Clone, Debug)]
pub enum ShaderError {
    CompilationError {
        shader_type: ShaderType,
        error_message: String,
    },
    LinkError(String),
    FFINulError(std::ffi::NulError),
}
impl From<std::ffi::NulError> for ShaderError {
    fn from(e: std::ffi::NulError) -> ShaderError {
        ShaderError::FFINulError(e)
    }
}
impl Display for ShaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}
impl Error for ShaderError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        None
    }
}

#[derive(Clone, Debug, Copy)]
pub struct Shader(usize);

#[derive(Debug, Copy, Clone, PartialEq)]
pub struct BlendState {
    pub(crate) equation: Equation,
    pub(crate) sfactor: BlendFactor,
    pub(crate) dfactor: BlendFactor,
}
impl BlendState {
    pub fn new(equation: Equation, sfactor: BlendFactor, dfactor: BlendFactor) -> BlendState {
        BlendState {
            equation,
            sfactor,
            dfactor,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq)]
pub struct StencilState {
    pub front: StencilFaceState,
    pub back: StencilFaceState,
}
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct StencilFaceState {
    pub fail_op: StencilOp,
    pub depth_fail_op: StencilOp,
    pub pass_op: StencilOp,
    pub test_func: CompareFunc,
    pub test_ref: i32,
    pub test_mask: u32,
    pub write_mask: u32,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum StencilOp {
    Keep,
    Zero,
    Replace,
    IncrementClamp,
    DecrementClamp,
    Invert,
    IncrementWrap,
    DecrementWrap,
}
#[derive(Debug, Copy, Clone, PartialEq)]
pub enum CompareFunc {
    Always,
    Never,
    Less,
    Equal,
    LessOrEqual,
    Greater,
    NotEqual,
    GreaterOrEqual,
}

type ColorMask = (bool, bool, bool, bool);

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum CullFace {
    Nothing,
    Front,
    Back,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum FrontFaceOrder {
    Clockwise,
    CounterClockwise,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Comparison {
    Never,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Equal,
    NotEqual,
    Always,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Equation {
    Add,
    Subtract,
    ReverseSubtract,
}
impl Default for Equation {
    fn default() -> Equation {
        Equation::Add
    }
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum BlendValue {
    SourceColor,
    SourceAlpha,
    DestinationColor,
    DestinationAlpha,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum BlendFactor {
    Zero,
    One,
    Value(BlendValue),
    OneMinusValue(BlendValue),
    SourceAlphaSaturate,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum PrimitiveType {
    Triangles,
    Lines,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum IndexType {
    Byte,
    Short,
    Int,
}
impl IndexType {
    pub fn for_type<T>() -> IndexType {
        match std::mem::size_of::<T>() {
            1 => IndexType::Byte,
            2 => IndexType::Short,
            4 => IndexType::Int,
            _ => panic!("Unsupported index buffer index type"),
        }
    }
    pub fn size(self) -> u8 {
        match self {
            IndexType::Byte => 1,
            IndexType::Short => 2,
            IndexType::Int => 4,
        }
    }
    pub(crate) fn wgpu(self) -> wgpu::IndexFormat {
        match self {
            IndexType::Byte | IndexType::Short => wgpu::IndexFormat::Uint16,
            IndexType::Int => wgpu::IndexFormat::Uint32,
        }
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub struct PipelineParams {
    pub cull_face: CullFace,
    pub front_face_order: FrontFaceOrder,
    pub depth_test: Comparison,
    pub depth_write: bool,
    pub depth_write_offset: Option<(f32, f32)>,
    pub color_blend: Option<BlendState>,
    pub alpha_blend: Option<BlendState>,
    pub stencil_test: Option<StencilState>,
    pub color_write: ColorMask,
    pub primitive_type: PrimitiveType,
}
impl Default for PipelineParams {
    fn default() -> PipelineParams {
        PipelineParams {
            cull_face: CullFace::Nothing,
            front_face_order: FrontFaceOrder::CounterClockwise,
            depth_test: Comparison::Always,
            depth_write: false,
            depth_write_offset: None,
            color_blend: None,
            alpha_blend: None,
            stencil_test: None,
            color_write: (true, true, true, true),
            primitive_type: PrimitiveType::Triangles,
        }
    }
}

pub enum PassAction {
    Nothing,
    Clear {
        color: Option<(f32, f32, f32, f32)>,
        depth: Option<f32>,
        stencil: Option<i32>,
    },
}
impl PassAction {
    pub fn clear_color(r: f32, g: f32, b: f32, a: f32) -> PassAction {
        PassAction::Clear {
            color: Some((r, g, b, a)),
            depth: Some(1.),
            stencil: None,
        }
    }
}
impl Default for PassAction {
    fn default() -> PassAction {
        PassAction::Clear {
            color: Some((0.0, 0.0, 0.0, 0.0)),
            depth: Some(1.),
            stencil: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pipeline(usize);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RenderPass(usize);

#[derive(Clone, Debug)]
pub struct Bindings {
    pub vertex_buffers: Vec<Buffer>,
    pub index_buffer: Buffer,
    pub images: Vec<Texture>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BufferType {
    VertexBuffer,
    IndexBuffer,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Usage {
    Immutable,
    Dynamic,
    Stream,
}

#[derive(Clone, Copy, Debug)]
pub struct Buffer {
    id: u32,
    buffer_type: BufferType,
    size: usize,
    index_type: Option<IndexType>,
}

pub struct Features {
    pub instancing: bool,
    pub alpha_texture: bool,
}
impl Features {
    pub fn from_gles2(_is_gles2: bool) -> Self {
        Features {
            instancing: true,
            alpha_texture: false,
        }
    }
}

// ─────────────────────────── wgpu resources ───────────────────────────

struct MsaaRes {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

struct RenderPassRes {
    texture: Texture,
    msaa: Option<Arc<MsaaRes>>,
    width: u32,
    height: u32,
    samples: u32,
    depth_texture: Option<Texture>,
    /// 自动创建的 Depth24PlusStencil8 附件（与 color attachment 同尺寸/采样数）。
    /// 现有的 `depth_img` API 参数在 wgpu 后端无法直接当深度模板格式使用，因此
    /// 总是由后端按目标尺寸维护一份真实深度模板纹理。
    depth: Option<Arc<DepthRes>>,
}

struct BufferRes {
    buffer: wgpu::Buffer,
    queue: Arc<wgpu::Queue>,
}

struct ShaderRes {
    compiled: shader::CompiledShader,
    vs_module: wgpu::ShaderModule,
    fs_module: wgpu::ShaderModule,
}

struct PipelineRes {
    shader: usize,
    bind_group_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    vertex_buffers: Vec<VertexBufferSpec>,
    params: PipelineParams,
    cache: HashMap<u32, Arc<wgpu::RenderPipeline>>,
}

#[derive(Clone)]
struct VertexBufferSpec {
    buffer_index: usize,
    stride: u64,
    step_mode: wgpu::VertexStepMode,
    attributes: Vec<(u32, u64, VertexFormat)>,
}

static NEXT_BUF_ID: AtomicU32 = AtomicU32::new(1);
static BUFFERS: OnceLock<Mutex<HashMap<u32, Arc<BufferRes>>>> = OnceLock::new();
fn buffers() -> &'static Mutex<HashMap<u32, Arc<BufferRes>>> {
    BUFFERS.get_or_init(|| Mutex::new(HashMap::new()))
}
fn lookup_buffer(id: u32) -> Option<Arc<BufferRes>> {
    buffers().lock().unwrap().get(&id).cloned()
}

#[derive(Clone)]
struct DrawCmd {
    pipeline: usize,
    params: PipelineParams,
    bindings: Bindings,
    uniform_data: Vec<u8>,
    viewport: Option<(i32, i32, i32, i32)>,
    scissor: Option<(i32, i32, i32, i32)>,
    base_element: i32,
    num_elements: i32,
    num_instances: i32,
}

struct ActivePass {
    target: Option<usize>,
    clear: Option<[f64; 4]>,
    clear_depth: Option<f32>,
    clear_stencil: Option<u32>,
    cmds: Vec<DrawCmd>,
}

struct MipEntry {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

/// Descriptor-set cache key. Texture ids are monotonically increasing and
/// never reused, and the sampler tuple fully describes the cached sampler, so
/// this uniquely identifies a bind group for the lifetime of the uniform arena.
#[derive(Clone, Hash, PartialEq, Eq)]
pub(crate) struct BindGroupKey {
    pub pip_idx: usize,
    pub uniform_offset: u64,
    pub uniform_size: u64,
    /// (texture id, filter, wrap, mip_linear)
    pub images: Vec<(u32, u8, u8, bool)>,
}

pub struct GraphicsContext {
    shaders: Vec<ShaderRes>,
    pipelines: Vec<PipelineRes>,
    passes: Vec<RenderPassRes>,

    // current recorded state
    cur_pipeline: Option<usize>,
    cur_bindings: Option<Bindings>,
    cur_uniforms: Vec<u8>,
    cur_viewport: Option<(i32, i32, i32, i32)>,
    cur_scissor: Option<(i32, i32, i32, i32)>,
    active_pass: RefCell<Option<ActivePass>>,

    pub(crate) features: Features,
    pub(crate) display: Option<*mut dyn NativeDisplay>,

    // wgpu state
    instance: wgpu::Instance,
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    surface: Option<wgpu::Surface<'static>>,
    surface_config: Option<wgpu::SurfaceConfiguration>,
    surface_format: wgpu::TextureFormat,
    raw_display: Option<RawDisplayHandle>,
    default_tex: Option<Arc<TextureRes>>,
    default_size: (u32, u32),
    default_depth: Option<Arc<DepthRes>>,
    default_depth_size: (u32, u32),
    fallback_tex: Arc<TextureRes>,
    present_pipeline: wgpu::RenderPipeline,
    present_bgl: wgpu::BindGroupLayout,
    present_sampler: wgpu::Sampler,
    /// Cached descriptor set for the fullscreen present pass (default texture size, surface format).
    present_bg_cache: Option<(u32, u32, wgpu::TextureFormat, Arc<wgpu::BindGroup>)>,
    mip_pipeline_cache: Mutex<HashMap<wgpu::TextureFormat, Arc<MipEntry>>>,
    /// Cached descriptor sets. Rebuilding a VkDescriptorSet for every draw call
    /// every frame was the main CPU cost of the Vulkan backend on Android.
    bind_group_cache: HashMap<BindGroupKey, Arc<wgpu::BindGroup>>,
    bind_group_gen: u64,
    readback: ReadbackRing,
    /// Reusable uniform buffer shared by draw passes. Queue writes are ordered
    /// between submits, so each pass can overwrite it from offset 0 safely.
    pub(crate) uniform_arena: Option<Arc<wgpu::Buffer>>,
    pub(crate) uniform_arena_capacity: u64,
    pub(crate) max_msaa_samples: u32,
}

impl GraphicsContext {
    pub fn features(&self) -> &Features {
        &self.features
    }

    pub(crate) fn vk_device(&self) -> Arc<wgpu::Device> {
        self.device.clone()
    }
    pub(crate) fn vk_queue(&self) -> Arc<wgpu::Queue> {
        self.queue.clone()
    }
    pub(crate) fn vk_fallback_tex(&self) -> Arc<TextureRes> {
        self.fallback_tex.clone()
    }
    pub(crate) fn vk_surface_format(&self) -> wgpu::TextureFormat {
        self.surface_format
    }
    pub(crate) fn vk_default_texture(&mut self) -> Arc<TextureRes> {
        let (w, h) = self.screen_size();
        let w = (w as u32).max(1);
        let h = (h as u32).max(1);
        if self.default_tex.is_none() || self.default_size != (w, h) {
            let device = self.device.clone();
            let queue = self.queue.clone();
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("dpr-vk-default"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let mip_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let res = Arc::new(TextureRes {
                id: 0,
                texture,
                view,
                mip_view,
                width: w,
                height: h,
                format: TextureFormat::RGBA8,
                wgpu_format: wgpu::TextureFormat::Rgba8Unorm,
                mip_levels: 1,
                filter: std::sync::atomic::AtomicU8::new(1),
                wrap: std::sync::atomic::AtomicU8::new(2),
                mip_linear: std::sync::atomic::AtomicBool::new(false),
                device,
                queue,
                samplers: Mutex::new(HashMap::new()),
            });
            // Clear the freshly created default texture so the first frame is defined.
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("dpr-vk-default-clear") });
            {
                let _rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("dpr-vk-default-clear-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &res.view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
            }
            self.queue.submit(Some(encoder.finish()));
            self.default_tex = Some(res.clone());
            self.default_size = (w, h);
            // The default texture keeps id 0 (gl_internal_id ABI), so bump the
            // generation to invalidate any cached bind groups holding its view.
            texture::TEXTURE_GEN.fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        self.default_tex.clone().unwrap()
    }

    pub(crate) fn vk_default_depth(&mut self, width: u32, height: u32) -> Arc<DepthRes> {
        let w = width.max(1);
        let h = height.max(1);
        if self.default_depth.is_none() || self.default_depth_size != (w, h) {
            let depth = create_depth_res(&self.device, &self.queue, w, h, 1);
            self.default_depth = Some(depth.clone());
            self.default_depth_size = (w, h);
            depth
        } else {
            self.default_depth.clone().unwrap()
        }
    }

    pub(crate) fn vk_generate_mipmaps(&mut self, res: &TextureRes) {
        if res.mip_levels <= 1 {
            return;
        }
        let format = res.wgpu_format;
        let entry = {
            let mut cache = self.mip_pipeline_cache.lock().unwrap();
            if let Some(e) = cache.get(&format) {
                e.clone()
            } else {
                let dev = &self.device;
                let shader = dev.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("dpr-vk-mip-copy"),
                    source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(r#"
struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> VsOut {
  var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(-1.0, 3.0), vec2(3.0, -1.0));
  var o: VsOut;
  o.pos = vec4<f32>(p[i], 0.0, 1.0);
  // Rendered textures follow GL's bottom-up row order (see shader.rs clip
  // flip), while this raw WGSL pass writes wgpu rows top-down. Flip V so each
  // destination row copies the matching row of the previous mip level.
  o.uv = vec2<f32>((p[i].x + 1.0) * 0.5, (1.0 - p[i].y) * 0.5);
  return o;
}
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@fragment fn fs(in: VsOut) -> @location(0) vec4<f32> {
  return textureSampleLevel(t, s, in.uv, 0.0);
}
"#)),
                });
                let bgl = dev.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("dpr-vk-mip-bgl"),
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
                let pl = dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("dpr-vk-mip-pl"),
                    bind_group_layouts: &[&bgl],
                    push_constant_ranges: &[],
                });
                let pipeline = dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("dpr-vk-mip-pipeline"),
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
                let sampler = dev.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("dpr-vk-mip-sampler"),
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    ..Default::default()
                });
                let e = Arc::new(MipEntry { pipeline, bgl, sampler });
                cache.insert(format, e.clone());
                e
            }
        };
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("dpr-vk-mip-enc") });
        for level in 1..res.mip_levels {
            let src_view = res.texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level - 1,
                mip_level_count: Some(1),
                ..Default::default()
            });
            let dst_view = res.texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            });
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("dpr-vk-mip-bg"),
                layout: &entry.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&src_view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&entry.sampler) },
                ],
            });
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("dpr-vk-mip-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rp.set_pipeline(&entry.pipeline);
            rp.set_bind_group(0, &bg, &[]);
            rp.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
    }
}

pub(crate) fn texture_from_operation(
    ctx: &mut Context,
    src: Texture,
    src_origin: (i32, i32),
    dst: Texture,
    dst_origin: (i32, i32),
    size: (i32, i32),
) -> bool {
    let Some(sres) = texture::lookup_texture(src.texture) else {
        return false;
    };
    let Some(dres) = texture::lookup_texture(dst.texture) else {
        return false;
    };
    copy_res_region(ctx, &sres, src_origin, &dres, dst_origin, size)
}

pub(crate) fn copy_res_region(
    ctx: &mut Context,
    sres: &Arc<TextureRes>,
    src_origin: (i32, i32),
    dres: &Arc<TextureRes>,
    dst_origin: (i32, i32),
    size: (i32, i32),
) -> bool {
    let w = size.0.max(0) as u32;
    let h = size.1.max(0) as u32;
    if w == 0 || h == 0 {
        return true;
    }
    if src_origin.0 < 0
        || src_origin.1 < 0
        || dst_origin.0 < 0
        || dst_origin.1 < 0
        || src_origin.0 as u32 + w > sres.width
        || src_origin.1 as u32 + h > sres.height
        || dst_origin.0 as u32 + w > dres.width
        || dst_origin.1 as u32 + h > dres.height
    {
        return false;
    }
    let mut encoder = ctx.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("dpr-vk-copy-texture"),
    });
    encoder.copy_texture_to_texture(
        wgpu::ImageCopyTexture {
            texture: &sres.texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: src_origin.0 as u32, y: src_origin.1 as u32, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::ImageCopyTexture {
            texture: &dres.texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: dst_origin.0 as u32, y: dst_origin.1 as u32, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    ctx.queue.submit(Some(encoder.finish()));
    true
}

pub(crate) type Context = GraphicsContext;

// ─────────────────────────── GL API compatibility shims ───────────────────────────

#[derive(Clone, Copy)]
pub struct ElapsedQuery {
    _priv: (),
}

impl ElapsedQuery {
    pub fn new() -> ElapsedQuery {
        ElapsedQuery { _priv: () }
    }
    pub fn begin_query(&mut self) {}
    pub fn end_query(&mut self) {}
    pub fn get_result(&self) -> u64 {
        0
    }
    pub fn is_supported() -> bool {
        false
    }
    pub fn is_available(&self) -> bool {
        false
    }
    pub fn delete(&mut self) {}
}
