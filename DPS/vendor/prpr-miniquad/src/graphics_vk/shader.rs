//! GLSL ES 100 -> GLSL 450 (Vulkan) translation and SPIR-V compilation.
//!
//! The engine ships a lot of small GLSL ES 100 fragment shaders. Rewriting every
//! shader by hand would be error prone, so the Vulkan backend translates the
//! source right before handing it to `rglsl` (a pure Rust naga fork).

use super::{
    ShaderError, ShaderType, UniformType,
};
use regex::Regex;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub(crate) struct UniformField {
    pub name: String,
    pub ty: String,
    pub array: Option<usize>,
    pub offset: usize,
    pub size: usize,
    pub src_offset: Option<usize>,
    pub src_size: usize,
    /// Per-element source slices for arrays whose metadata is uploaded as
    /// individual `name[i]` entries (macroquad material uniforms do this for
    /// e.g. `uniform vec2 _TouchPos[10]`). Each entry is (src_offset, src_size).
    pub src_elems: Vec<(usize, usize)>,
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledShader {
    pub vs: Vec<u32>,
    pub fs: Vec<u32>,
    /// Sample names in bind group binding order.
    /// Binding layout: for image index i, texture binding = base + 2*i,
    /// sampler binding = base + 2*i + 1, where base = 1 if a uniform block
    /// exists (binding 0), else 0.
    pub images: Vec<String>,
    /// Index into `Bindings::images` for each binding sample.
    pub image_indices: Vec<usize>,
    pub uniform_fields: Vec<UniformField>,
    pub uniform_block_size: usize,
    pub attr_locations: HashMap<String, u32>,
}

fn strip_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            // copy one UTF-8 code point
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn base_type(ty: &str) -> &str {
    match ty {
        "highp" | "mediump" | "lowp" => ty,
        _ => ty,
    }
}

fn uniform_type_layout(ty: &str) -> Option<(usize, usize)> {
    match ty {
        "float" | "int" | "uint" | "bool" => Some((4, 4)),
        "vec2" | "ivec2" | "uvec2" | "bvec2" => Some((8, 8)),
        "vec3" | "ivec3" | "uvec3" | "bvec3" => Some((16, 12)),
        "vec4" | "ivec4" | "uvec4" | "bvec4" => Some((16, 16)),
        "mat4" => Some((16, 64)),
        "mat3" => Some((16, 48)),
        "mat2" => Some((8, 16)),
        _ => None,
    }
}

fn align_up(v: usize, a: usize) -> usize {
    (v + a - 1) / a * a
}

fn meta_uniform_glsl(ty: UniformType) -> &'static str {
    match ty {
        UniformType::Float1 => "float",
        UniformType::Float2 => "vec2",
        UniformType::Float3 => "vec3",
        UniformType::Float4 => "vec4",
        UniformType::Int1 => "int",
        UniformType::Int2 => "ivec2",
        UniformType::Int3 => "ivec3",
        UniformType::Int4 => "ivec4",
        UniformType::Mat4 => "mat4",
    }
}

fn attr_location(name: &str, fallback: &mut u32, map: &mut HashMap<String, u32>) -> u32 {
    if let Some(loc) = map.get(name) {
        return *loc;
    }
    let loc = match name {
        "position" | "pos" | "in_attr_pos" => 0,
        "texcoord" | "uv" | "in_attr_uv" => 1,
        "color0" | "color" | "in_attr_color" => 2,
        "in_attr_inst_pos" => 3,
        "in_attr_inst_uv" => 4,
        "in_attr_inst_data" => 5,
        "in_attr_inst_color" => 6,
        "color1" => 7,
        _ => {
            let l = (*fallback).max(8);
            *fallback = l + 1;
            l
        }
    };
    map.insert(name.to_string(), loc);
    loc
}

#[derive(Clone, Copy)]
enum Stage {
    Vertex,
    Fragment,
}

fn preprocess_stage(
    src: &str,
    stage: Stage,
    samples: &HashMap<String, usize>,
    uniform_binding: Option<u32>,
    uniform_fields: &[UniformField],
    attr_locs: &mut HashMap<String, u32>,
    attr_next: &mut u32,
    varyings: &mut HashMap<String, u32>,
    varying_next: &mut u32,
) -> String {
    let mut s = strip_comments(src);

    let re_version = Regex::new(r"(?m)^\s*#\s*version[^\n]*\n?").unwrap();
    s = re_version.replace_all(&s, "").into_owned();

    let re_precision = Regex::new(r"\bprecision\s+(?:lowp|mediump|highp)\s+\w+\s*;").unwrap();
    s = re_precision.replace_all(&s, "").into_owned();
    // Local declarations/return types can carry precision qualifiers too
    // (`highp float a = ...`, `lowp mat2 f()`); Vulkan GLSL 450 has no such
    // qualifiers, so drop every remaining lowp/mediump/highp token.
    let re_precision_qual = Regex::new(r"\b(?:lowp|mediump|highp)\b\s*").unwrap();
    s = re_precision_qual.replace_all(&s, "").into_owned();

    // varyings
    let re_varying = Regex::new(
        r"\bvarying\s+(?:(?:lowp|mediump|highp)\s+)?(\w+)\s+(\w+)\s*;",
    )
    .unwrap();
    let mut varying_err = None;
    s = re_varying
        .replace_all(&s, |c: &regex::Captures| {
            let ty = &c[1];
            let name = &c[2];
            let loc = match varyings.get(name) {
                Some(l) => *l,
                None => {
                    let l = *varying_next;
                    *varying_next += 1;
                    varyings.insert(name.to_string(), l);
                    l
                }
            };
            let qual = match stage {
                Stage::Vertex => "out",
                Stage::Fragment => "in",
            };
            if uniform_type_layout(ty).is_none() {
                varying_err = Some(format!("unsupported varying type {}", ty));
            }
            format!("layout(location = {}) {} {} {};", loc, qual, ty, name)
        })
        .into_owned();
    let _ = varying_err;

    if matches!(stage, Stage::Vertex) {
        let re_attr = Regex::new(
            r"\battribute\s+(?:(?:lowp|mediump|highp)\s+)?(\w+)\s+(\w+)\s*;",
        )
        .unwrap();
        s = re_attr
            .replace_all(&s, |c: &regex::Captures| {
                let ty = &c[1];
                let name = &c[2];
                let loc = attr_location(name, attr_next, attr_locs);
                format!("layout(location = {}) in {} {};", loc, ty, name)
            })
            .into_owned();
    }

    // Remove non-sampler uniform declarations and rewrite sampler declarations.
    let re_uniform = Regex::new(
        r"\buniform\s+(?:(?:lowp|mediump|highp)\s+)?(\w+)\s+(\w+)(?:\s*\[\s*(\d+)\s*\])?\s*;",
    )
    .unwrap();
    s = re_uniform
        .replace_all(&s, |c: &regex::Captures| {
            let ty = &c[1];
            let name = &c[2];
            if ty.starts_with("sampler") {
                let idx = samples.get(name).copied().unwrap_or(0);
                let base = if uniform_binding.is_some() { 1u32 } else { 0u32 };
                let binding = base + 2 * idx as u32;
                let arr = match c.get(3) {
                    Some(m) => format!("[{}]", m.as_str()),
                    None => String::new(),
                };
                format!(
                    "layout(set = 0, binding = {}) uniform {} {}{};",
                    binding, ty, name, arr
                )
            } else {
                // Declared in the shared uniform block injected at the top.
                String::new()
            }
        })
        .into_owned();

    // GLSL ES allows literal division by zero (produces +/-inf at runtime).
    // SPIR-V/naga rejects Float32 Infinity literals, so substitute a large
    // finite value with the same texture-clamp behaviour (rpe flip_pr).
    let re_inf = Regex::new(r"\b1\.0\s*/\s*0\.0\b").unwrap();
    s = re_inf.replace_all(&s, "1e30").into_owned();

    // The built-in FXAA helper passes its sampler to fxaa(sampler2D tex, ...).
    // Our wgpu path splits combined samplers into texture+sampler globals and
    // cannot pass a sampler as a function parameter, so specialize the helper
    // to the shader's own screenTexture sampler.
    if s.contains("vec4 fxaa(sampler2D tex,") {
        s = s.replace("vec4 fxaa(sampler2D tex,", "vec4 fxaa(");
        let re_tex_ident = Regex::new(r"\btex\b").unwrap();
        s = re_tex_ident.replace_all(&s, "screenTexture").into_owned();
        let re_fxaa_call = Regex::new(r"\bfxaa\s*\(\s*screenTexture\s*,").unwrap();
        s = re_fxaa_call.replace_all(&s, "fxaa(").into_owned();
    }

    // A sampler variable named `texture` is legal GLSL ES 100 (where the
    // lookup function is texture2D), but after the translation it would
    // shadow GLSL 450's built-in texture() function. Rename that sampler.
    let re_sampler_texture = Regex::new(r"\buniform\s+(?:(?:lowp|mediump|highp)\s+)?sampler2D\s+texture\s*;").unwrap();
    if re_sampler_texture.is_match(&s) {
        let re_texture_ident = Regex::new(r"\btexture\b").unwrap();
        s = re_texture_ident.replace_all(&s, "dpr_sampler_texture").into_owned();
    }

    // texture2D -> texture
    let re_tex = Regex::new(r"\btexture2D\b").unwrap();
    s = re_tex.replace_all(&s, "texture").into_owned();

    // On GL, vertex colour attributes are passed raw (0..255) and every
    // shader divides them by 255. wgpu's Unorm8x4 already normalizes to 0..1,
    // so drop the division to keep the same final colour.
    let re_color_norm = Regex::new(r"\bcolor0\s*/\s*255(?:\.0+)?\b").unwrap();
    s = re_color_norm.replace_all(&s, "color0").into_owned();

    if matches!(stage, Stage::Fragment) {
        let re_fc = Regex::new(r"\bgl_FragColor\b").unwrap();
        s = re_fc.replace_all(&s, "dpr_FragColor").into_owned();
    }

    // Emulate GL's clip-space Y orientation. wgpu renders NDC +Y at the top
    // framebuffer row, whereas the whole engine (DPS fullscreen passes,
    // ChartInputUV, gl_FragCoord, glReadPixels order and the present shader)
    // was written for GL's bottom-up render targets. Negating Y in every
    // vertex shader keeps the framebuffer row order identical to GL.
    if matches!(stage, Stage::Vertex) {
        let re_main = Regex::new(r"\bvoid\s+main\s*\(\s*(?:void)?\s*\)").unwrap();
        if re_main.is_match(&s) {
            s = re_main
                .replacen(&s, 1, "void dpr_vk_main()")
                .into_owned();
            s.push_str(
                "\nvoid main() { dpr_vk_main(); gl_Position.y = -gl_Position.y; }\n",
            );
        }
    }

    let mut header = String::from("#version 450\n");
    if !uniform_fields.is_empty() {
        header.push_str("layout(set = 0, binding = 0) uniform DprUniforms {\n");
        for f in uniform_fields {
            let arr = match f.array {
                Some(n) => format!("[{}]", n),
                None => String::new(),
            };
            header.push_str(&format!("    layout(offset = {}) {} {}{};\n", f.offset, f.ty, f.name, arr));
        }
        header.push_str("};\n");
    }
    if matches!(stage, Stage::Fragment) {
        header.push_str("layout(location = 0) out vec4 dpr_FragColor;\n");
    }
    header.push_str(&s);
    header
}

fn compile_one(stage: ShaderType, src: &str) -> Result<Vec<u32>, ShaderError> {
    let rstage = match stage {
        ShaderType::Vertex => rglsl::ShaderStage::Vertex,
        ShaderType::Fragment => rglsl::ShaderStage::Fragment,
    };
    let frontend = rglsl::front::glsl::Frontend::default();
    let options = rglsl::front::glsl::Options::from(rstage);
    let module = frontend.parse(&options, src).map_err(|e| ShaderError::CompilationError {
        shader_type: stage,
        error_message: format!("rglsl parse error: {:?}\n--- source ---\n{}", e, src),
    })?;
    let info = rglsl::valid::Validator::new(rglsl::valid::ValidationFlags::all())
        .validate(&module)
        .map_err(|e| ShaderError::CompilationError {
            shader_type: stage,
            error_message: format!("rglsl validation error: {:?}\n--- source ---\n{}", e, src),
        })?;
    let mut words = rglsl::back::spv::write_vec(
        &module,
        &info,
        &rglsl::back::spv::Options::default(),
        None,
    )
    .map_err(|e| ShaderError::CompilationError {
        shader_type: stage,
        error_message: format!("rglsl spirv error: {:?}", e),
    })?;
    // wgpu 0.20's naga SPIR-V frontend does not accept combined image sampler
    // global variables (`OpTypeSampledImage` variables emitted by rglsl).
    // Rewrite them into separate texture + sampler globals combined at each
    // load with OpSampledImage, which naga does understand.
    separate_samplers(&mut words);
    Ok(words)
}

/// Rewrite SPIR-V combined image sampler variables (`uniform sampler2D X`
/// bound at B) into a texture variable at B and a sampler variable at B+1,
/// replacing every load of the combined variable with:
///   %img = OpLoad %imageTy %X
///   %smp = OpLoad %samplerTy %X_sampler
///   %si  = OpSampledImage %sampledTy %img %smp
fn separate_samplers(words: &mut Vec<u32>) {
    if words.len() < 5 {
        return;
    }
    let header = [words[0], words[1], words[2], words[3], words[4]];
    let mut insts: Vec<Vec<u32>> = Vec::new();
    let mut i = 5;
    while i < words.len() {
        let wc = ((words[i] >> 16) as usize).max(1);
        if i + wc > words.len() {
            return;
        }
        insts.push(words[i..i + wc].to_vec());
        i += wc;
    }
    let mut bound = words[3];
    let mut sampled_to_image: HashMap<u32, u32> = HashMap::new();
    let mut image_types: HashSet<u32> = HashSet::new();
    let mut sampler_type: Option<u32> = None;
    let mut ptr_to_image: HashMap<u32, u32> = HashMap::new();
    let mut ptr_to_sampler: HashMap<u32, u32> = HashMap::new();
    let mut sampled_ptr: HashMap<u32, u32> = HashMap::new();
    for ins in &insts {
        let op = ins[0] & 0xffff;
        match op {
            25 => {
                image_types.insert(ins[1]);
            }
            26 => {
                sampler_type = Some(ins[1]);
            }
            27 => {
                sampled_to_image.insert(ins[1], ins[2]);
            }
            32 if ins.len() >= 4 && ins[2] == 0 => {
                let res = ins[1];
                let pointee = ins[3];
                if sampled_to_image.contains_key(&pointee) {
                    sampled_ptr.insert(res, pointee);
                } else if image_types.contains(&pointee) {
                    ptr_to_image.insert(pointee, res);
                } else if sampler_type == Some(pointee) {
                    ptr_to_sampler.insert(pointee, res);
                }
            }
            _ => {}
        }
    }
    struct CombinedVar {
        id: u32,
        image_ty: u32,
        binding: u32,
        set: u32,
    }
    let mut combined: HashMap<u32, CombinedVar> = HashMap::new();
    for ins in &insts {
        if (ins[0] & 0xffff) == 59
            && ins.len() >= 4
            && ins[3] == 0
            && ins[1] != 0
        {
            if let Some(sampled) = sampled_ptr.get(&ins[1]) {
                if let Some(&image_ty) = sampled_to_image.get(sampled) {
                    combined.insert(
                        ins[2],
                        CombinedVar {
                            id: ins[2],
                            image_ty,
                            binding: 0,
                            set: 0,
                        },
                    );
                }
            }
        }
    }
    if combined.is_empty() {
        return;
    }
    for ins in &insts {
        if (ins[0] & 0xffff) == 71 && ins.len() >= 4 {
            if let Some(v) = combined.get_mut(&ins[1]) {
                match ins[2] {
                    33 => v.binding = ins[3],
                    34 => v.set = ins[3],
                    _ => {}
                }
            }
        }
    }
    let mut new_types: Vec<Vec<u32>> = Vec::new();
    let new_sampler_type = match sampler_type {
        Some(t) => t,
        None => {
            let t = bound;
            bound += 1;
            new_types.push(vec![(2u32 << 16) | 26, t]);
            t
        }
    };
    let mut need_image_ptrs: HashSet<u32> = HashSet::new();
    for v in combined.values() {
        need_image_ptrs.insert(v.image_ty);
    }
    for it in need_image_ptrs {
        if !ptr_to_image.contains_key(&it) {
            let p = bound;
            bound += 1;
            ptr_to_image.insert(it, p);
            new_types.push(vec![(4u32 << 16) | 32, p, 0, it]);
        }
    }
    let sampler_ptr = if let Some(&p) = ptr_to_sampler.get(&new_sampler_type) {
        p
    } else {
        let p = bound;
        bound += 1;
        ptr_to_sampler.insert(new_sampler_type, p);
        new_types.push(vec![(4u32 << 16) | 32, p, 0, new_sampler_type]);
        p
    };
    let mut sampler_of: HashMap<u32, u32> = HashMap::new();
    let mut new_vars: Vec<Vec<u32>> = Vec::new();
    let mut new_decors: Vec<Vec<u32>> = Vec::new();
    for v in combined.values() {
        let sv = bound;
        bound += 1;
        sampler_of.insert(v.id, sv);
        let img_ptr = ptr_to_image[&v.image_ty];
        for ins in insts.iter_mut() {
            if (ins[0] & 0xffff) == 59 && ins[2] == v.id {
                ins[1] = img_ptr;
            }
        }
        new_vars.push(vec![(4u32 << 16) | 59, sampler_ptr, sv, 0]);
        new_decors.push(vec![(4u32 << 16) | 71, sv, 34, v.set]);
        new_decors.push(vec![(4u32 << 16) | 71, sv, 33, v.binding + 1]);
    }
    let mut rewritten: Vec<Vec<u32>> = Vec::with_capacity(insts.len() + 8);
    for mut ins in insts {
        let op = ins[0] & 0xffff;
        if op == 15 && ins.len() >= 3 {
            let wc = (ins[0] >> 16) as usize;
            for sv in sampler_of.values() {
                ins.push(*sv);
            }
            ins[0] = (ins[0] & 0xffff) | (((wc + sampler_of.len()) as u32) << 16);
        }
        let mut load_rewrite = None;
        if op == 61 && ins.len() >= 4 {
            if let Some(&sv) = sampler_of.get(&ins[3]) {
                if let Some(v) = combined.get(&ins[3]) {
                    load_rewrite = Some((v.image_ty, sv));
                }
            }
        }
        if let Some((image_ty, sv)) = load_rewrite {
            let result_type = ins[1];
            let result_id = ins[2];
            let ptr = ins[3];
            let img_val = bound;
            bound += 1;
            let samp_val = bound;
            bound += 1;
            rewritten.push(vec![(4u32 << 16) | 61, image_ty, img_val, ptr]);
            rewritten.push(vec![(4u32 << 16) | 61, new_sampler_type, samp_val, sv]);
            rewritten.push(vec![(5u32 << 16) | 86, result_type, result_id, img_val, samp_val]);
        } else {
            rewritten.push(ins);
        }
    }
    let mut out: Vec<u32> = Vec::new();
    let mut inserted_decors = false;
    let mut inserted_types = false;
    let mut inserted_vars = false;
    for ins in rewritten {
        let op = ins[0] & 0xffff;
        let is_type_or_const = (19..=44).contains(&op)
            || op == 1
            || op == 2
            || op == 3
            || op == 4
            || op == 9
            || op == 10
            || op == 12
            || op == 13
            || (41..=53).contains(&op);
        if !inserted_decors && (is_type_or_const || op == 59 || op == 54) {
            for d in new_decors.drain(..) {
                out.extend_from_slice(&d);
            }
            inserted_decors = true;
        }
        if !inserted_types && op == 59 {
            for t in new_types.drain(..) {
                out.extend_from_slice(&t);
            }
            inserted_types = true;
        }
        if !inserted_vars && op == 54 {
            for v in new_vars.drain(..) {
                out.extend_from_slice(&v);
            }
            inserted_vars = true;
        }
        out.extend_from_slice(&ins);
    }
    for d in new_decors.drain(..) {
        out.extend_from_slice(&d);
    }
    for t in new_types.drain(..) {
        out.extend_from_slice(&t);
    }
    for v in new_vars.drain(..) {
        out.extend_from_slice(&v);
    }
    words.clear();
    words.extend_from_slice(&header);
    words.extend_from_slice(&out);
    words[3] = bound;
}

pub(crate) fn compile_shader(
    vs_src: &str,
    fs_src: &str,
    meta: &super::ShaderMeta,
) -> Result<CompiledShader, ShaderError> {
    let vs_clean = strip_comments(vs_src);
    let fs_clean = strip_comments(fs_src);

    let re_uniform = Regex::new(
        r"\buniform\s+(?:(?:lowp|mediump|highp)\s+)?(\w+)\s+(\w+)(?:\s*\[\s*(\d+)\s*\])?\s*;",
    )
    .unwrap();

    struct Decl {
        name: String,
        ty: String,
        array: Option<usize>,
    }
    let mut declared: HashMap<String, Decl> = HashMap::new();
    let mut decl_order: Vec<String> = Vec::new();
    let mut samplers: Vec<String> = Vec::new();
    for src in [&vs_clean, &fs_clean] {
        for c in re_uniform.captures_iter(src) {
            let ty = c[1].to_string();
            let name = c[2].to_string();
            if ty.starts_with("sampler") {
                // `texture` is renamed in preprocess_stage to avoid clashing
                // with GLSL 450's built-in texture(); keep the public sampler
                // name so meta.images lookup still matches the original GLSL.
                let name = if name == "dpr_sampler_texture" {
                    "texture".to_string()
                } else {
                    name
                };
                if !samplers.contains(&name) {
                    samplers.push(name);
                }
                continue;
            }
            if !declared.contains_key(&name) {
                let array = c.get(3).and_then(|m| m.as_str().parse::<usize>().ok());
                declared.insert(name.clone(), Decl { name: name.clone(), ty, array });
                decl_order.push(name);
            }
        }
    }

    // Sampler order: meta.images order first, then any extra shader sampler.
    let mut image_names: Vec<String> = Vec::new();
    let mut image_meta_indices: Vec<usize> = Vec::new();
    let mut sample_binding_index: HashMap<String, usize> = HashMap::new();
    for (i, name) in meta.images.iter().enumerate() {
        if samplers.contains(name) && !sample_binding_index.contains_key(name) {
            let idx = image_names.len();
            sample_binding_index.insert(name.clone(), idx);
            image_names.push(name.clone());
            image_meta_indices.push(i);
        }
    }
    let mut extra_index = meta.images.len();
    for name in &samplers {
        if !sample_binding_index.contains_key(name) {
            let idx = image_names.len();
            sample_binding_index.insert(name.clone(), idx);
            image_names.push(name.clone());
            image_meta_indices.push(extra_index);
            extra_index += 1;
        }
    }

    // Uniform fields. Source bytes arrive tightly packed in `meta.uniforms` order.
    let mut fields: Vec<UniformField> = Vec::new();
    let mut field_by_name: HashMap<String, usize> = HashMap::new();
    let mut src_offset = 0usize;
    for u in &meta.uniforms.uniforms {
        let src_size = u.uniform_type.size() * u.array_count;
        // macroquad material uniforms encode arrays as `name[0]`, `name[1]`, ...
        // entries; fold them into the single GLSL array declaration.
        let indexed = u.name.rfind('[').and_then(|open| {
            if !u.name.ends_with(']') || open + 1 >= u.name.len() - 1 {
                return None;
            }
            let idx = u.name[open + 1..u.name.len() - 1].parse::<usize>().ok()?;
            Some((u.name[..open].to_string(), idx))
        });
        if let Some((base, idx)) = indexed {
            if let Some(d) = declared.get(&base) {
                if let Some(n) = d.array {
                    let fi = *field_by_name.entry(base.clone()).or_insert_with(|| {
                        let fi = fields.len();
                        fields.push(UniformField {
                            name: d.name.clone(),
                            ty: d.ty.clone(),
                            array: d.array,
                            offset: 0,
                            size: 0,
                            src_offset: None,
                            src_size: 0,
                            src_elems: vec![(0, 0); n],
                        });
                        fi
                    });
                    if idx < fields[fi].src_elems.len() {
                        fields[fi].src_elems[idx] = (src_offset, src_size);
                    }
                    src_offset += src_size;
                    continue;
                }
            }
            // Unknown/undeclared indexed uniform: consume source bytes only.
            src_offset += src_size;
            continue;
        }
        if let Some(d) = declared.get(&u.name) {
            if !field_by_name.contains_key(&u.name) {
                let fi = fields.len();
                fields.push(UniformField {
                    name: d.name.clone(),
                    ty: d.ty.clone(),
                    array: d.array,
                    offset: 0,
                    size: 0,
                    src_offset: Some(src_offset),
                    src_size,
                    src_elems: Vec::new(),
                });
                field_by_name.insert(u.name.clone(), fi);
            } else {
                let fi = field_by_name[&u.name];
                fields[fi].src_offset = Some(src_offset);
                fields[fi].src_size = src_size;
            }
        }
        // Undeclared uniforms have no GLSL slot; still consume their bytes.
        src_offset += src_size;
    }
    for name in &decl_order {
        if !field_by_name.contains_key(name) {
            let d = &declared[name];
            fields.push(UniformField {
                name: d.name.clone(),
                ty: d.ty.clone(),
                array: d.array,
                offset: 0,
                size: 0,
                src_offset: None,
                src_size: 0,
                src_elems: if d.array.is_some() { vec![(0, 0); d.array.unwrap()] } else { Vec::new() },
            });
        }
    }

    // Compute std140-compatible offsets.
    let mut off = 0usize;
    for f in &mut fields {
        let (mut align, size) = uniform_type_layout(&f.ty)
            .ok_or_else(|| ShaderError::LinkError(format!("unsupported uniform type {}", f.ty)))?;
        let count = f.array.unwrap_or(1);
        // std140 arrays start on a 16-byte boundary regardless of element type
        // (e.g. float[4] / vec2[10] both have base alignment 16).
        if f.array.is_some() {
            align = align_up(align, 16);
        }
        off = align_up(off, align);
        f.offset = off;
        if let Some(_) = f.array {
            let stride = align_up(size, 16);
            off += stride * count;
            f.size = stride * count;
        } else {
            // std140 pads a vec3 member (alignment 16) up to 16 bytes before
            // the next member; the GL pipeline's tightly packed source bytes
            // are expanded by pack_uniforms().
            let padded = align_up(size, align);
            off += padded;
            f.size = padded;
        }
    }
    let uniform_block_size = align_up(off.max(1), 16);
    let uniform_binding = if fields.is_empty() { None } else { Some(0u32) };

    let mut attr_locs = HashMap::new();
    let mut attr_next = 8u32;
    let mut varyings = HashMap::new();
    let mut varying_next = 0u32;
    let vs_pp = preprocess_stage(
        vs_src,
        Stage::Vertex,
        &sample_binding_index,
        uniform_binding,
        &fields,
        &mut attr_locs,
        &mut attr_next,
        &mut varyings,
        &mut varying_next,
    );
    let fs_pp = preprocess_stage(
        fs_src,
        Stage::Fragment,
        &sample_binding_index,
        uniform_binding,
        &fields,
        &mut attr_locs,
        &mut attr_next,
        &mut varyings,
        &mut varying_next,
    );

    let vs = compile_one(ShaderType::Vertex, &vs_pp)?;
    let fs = compile_one(ShaderType::Fragment, &fs_pp)?;

    Ok(CompiledShader {
        vs,
        fs,
        images: image_names,
        image_indices: image_meta_indices,
        uniform_fields: fields,
        uniform_block_size,
        attr_locations: attr_locs,
    })
}
