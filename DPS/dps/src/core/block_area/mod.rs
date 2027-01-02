//! Phigros 4.0 `blockAreaList` —— 剧情遮挡区域（BlockArea）的解析与渲染。
//!
//! 规格来自 `BLOCKAREA_完整文档.md`，要点：
//!
//! * 归一化屏幕空间：`(0, 0)` = 左下角，`(1, 1)` = 右上角，整个可视区就是一个单位正方形；
//! * `time` 单位是**秒**，直接使用，**不做** T(拍) 换算；
//! * 事件只有 `time` 一个时间点，表示“在 `time` 时刻到达目标值”，缓动挂在**前一个**关键帧上
//!   （与 `index/` 的 `eval_xy_track` / `eval_num_track` 一致；原版 phira-docs 说的是挂在
//!   **后一个**关键帧上、且曲线是 `n = (type-1)/3 + 2` 的幂族，本项目最终选择与
//!   `index/` 保持一致）；
//!   `easeTypeX` / `easeTypeY` 分轴独立；`Zero`(13) / `One`(14) 表示“不插值”；
//! * 生命周期 `appear -> enable -> disable -> disappear` 对应
//!   `Ready` / `Active` / `Disabled` 三段材质；Ready 仍然是「`appear` 起线性渐显」，
//!   只有 `enable` 前 `BLOCK_READY_DURATION`（0.5 s）那一小段改成
//!   **亮/原来 交替闪 `BLOCK_READY_BLINKS`（3）下**（不消失），第 4 下正好落在 `enable` 时刻、
//!   随即切成实心的 Active。
//!
//! 渲染走 [`native`]：逐字搬自 `Phira-Pro-main/prpr` 的
//! `block.rs` / `block_mask.rs` / `block_shader.rs` / `block_shader_full.{vert,frag}`。
//! `BlockAreaStyle::simplified` 的「简化噪域」也共用同一份原版材质，
//! 只是逐帧覆写 uniform 把它降级成纯色。细节见 [`native`] 与 `blockArea/NATIVE_PORT.md`。

mod layers;
pub(super) mod native;
pub(super) mod next;
pub(super) mod reveal;
pub(crate) mod skin;
pub mod simple;

pub use layers::{NoiseLayer, NoiseLayers};
pub use native::{
    block_touch_blocked, collect as collect_zones, judge_paint_view, render_all as render_native_block_areas, reset_block_effects as reset_native_block_effects,
    touch_inset_world, NativeBlocks, Zone,
};
pub use next::{assign_layers, is_native_block_area, is_next_block_area, parse_next, NextArea, Tempo as NextTempo};

use super::Resource;
use macroquad::prelude::*;
use serde::{de, Deserialize, Deserializer};

// ---------------------------------------------------------------------------
// 缓动
// ---------------------------------------------------------------------------

/// `EaseType`（16 值枚举）的序号，对应 `easeType` / `easeTypeX` / `easeTypeY` 字段。
pub const EASE_LINEAR: u8 = 0;
pub const EASE_ZERO: u8 = 13;
pub const EASE_ONE: u8 = 14;

/// Ready（闪烁）从 `enable` 之前这么久开始。
pub const BLOCK_READY_DURATION: f64 = 0.5;

/// Ready 期间闪几下；第 `BLOCK_READY_BLINKS + 1` 下正好落在 `enable` 时刻，
/// 也就是方块由闪烁的 Ready 材质切成实心的 Active 材质。
pub const BLOCK_READY_BLINKS: f64 = 3.0;

/// 闪烁的亮度增益（最大闪烁亮度为 75%）：窗口里「亮」= 该值、
/// 「原来」= 该时刻的渐显值 × 该值 —— 两个电平一起缩放，三下闪烁的对比度保持不变。
pub const BLOCK_READY_BLINK_PEAK: f32 = 0.75;

/// 求 `easeType` 在进度 `t ∈ [0, 1]` 上的缓动值。
///
/// `13 = Zero` 恒返回 0（保持起始值，到关键帧时刻才突变），
/// `14 = One` 恒返回 1（直接取目标值），二者都是“不插值”。
pub fn ease(code: u8, t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    match code {
        0 => t,
        1 => 1. - (t * std::f32::consts::FRAC_PI_2).cos(),
        2 => (t * std::f32::consts::FRAC_PI_2).sin(),
        3 => -((std::f32::consts::PI * t).cos() - 1.) / 2.,
        4 => t * t,
        5 => 1. - (1. - t) * (1. - t),
        6 => {
            if t < 0.5 {
                2. * t * t
            } else {
                1. - (-2. * t + 2.) * (-2. * t + 2.) / 2.
            }
        }
        7 => t * t * t,
        8 => 1. - (1. - t).powi(3),
        9 => {
            if t < 0.5 {
                4. * t * t * t
            } else {
                1. - (-2. * t + 2.).powi(3) / 2.
            }
        }
        10 => t.powi(4),
        11 => 1. - (1. - t).powi(4),
        12 => {
            if t < 0.5 {
                8. * t.powi(4)
            } else {
                1. - (-2. * t + 2.).powi(4) / 2.
            }
        }
        13 => 0.,
        14 => 1.,
        // 15 = AnimationCurve：谱面未提供曲线数据，退化为线性
        _ => t,
    }
}

// ---------------------------------------------------------------------------
// 数据模型
// ---------------------------------------------------------------------------

#[derive(Deserialize, Clone, Copy, Default, Debug)]
pub struct Percentage {
    pub x: f32,
    pub y: f32,
}

impl Percentage {
    pub fn vec(self) -> Vec2 {
        vec2(self.x, self.y)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BlockAreaEvent {
    /// 归一化锚点（旋转 / 缩放中心）
    pub anchor: Vec2,
    /// 到达时刻（秒）
    pub time: f64,
    /// 分轴缓动（旋转事件只用 `x`）
    pub ease_x: u8,
    pub ease_y: u8,
    /// 旋转事件：`x` 为角度；移动事件：目标中心；缩放事件：缩放系数
    pub value: Vec2,
}

impl BlockAreaEvent {
    fn new(anchor: Vec2, time: f64, ease_x: u8, ease_y: u8, value: Vec2) -> Self {
        Self {
            anchor,
            time,
            ease_x,
            ease_y,
            value,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRotateEvent {
    #[serde(default)]
    anchor: Percentage,
    time: f64,
    #[serde(default)]
    ease_type: u8,
    #[serde(default)]
    rotation: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMoveEvent {
    #[serde(default)]
    end_position: Percentage,
    time: f64,
    #[serde(default)]
    ease_type_x: u8,
    #[serde(default)]
    ease_type_y: u8,
}

fn one() -> Percentage {
    Percentage { x: 1., y: 1. }
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawScaleEvent {
    #[serde(default)]
    anchor: Percentage,
    time: f64,
    #[serde(default)]
    ease_type_x: u8,
    #[serde(default)]
    ease_type_y: u8,
    #[serde(default = "one")]
    scale: Percentage,
}

// ---------------------------------------------------------------------------
// 谱面文件里的噪域颜色
// ---------------------------------------------------------------------------

/// `[r, g, b]` → 0~1 的 RGB。两种值域都收：任何分量大于 1 就按 0~255 解释（两种写法不重叠）。
fn zone_color_from_rgb([r, g, b]: [f32; 3]) -> [f32; 3] {
    let scale = if r > 1. || g > 1. || b > 1. { 255. } else { 1. };
    [(r / scale).clamp(0., 1.), (g / scale).clamp(0., 1.), (b / scale).clamp(0., 1.)]
}

/// `"#RRGGBB"` / `"RRGGBB"`（大小写不限）→ 0~1 的 RGB（÷255，与界面那套十六进制写法一致）。
/// 空串返回 `None`，等于没写。
fn zone_color_from_hex(hex: &str) -> Result<Option<[f32; 3]>, String> {
    let digits = hex.trim().trim_start_matches('#');
    if digits.is_empty() {
        return Ok(None);
    }
    if digits.len() != 6 || !digits.is_ascii() {
        return Err(format!("zone color must be #RRGGBB, got {hex:?}"));
    }
    let mut rgb = [0f32; 3];
    for (i, slot) in rgb.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&digits[i * 2..i * 2 + 2], 16).map_err(|_| format!("zone color is not hex: {hex:?}"))? as f32 / 255.;
    }
    Ok(Some(rgb))
}

/// 谱面里噪域颜色的反序列化：三种写法都认，内部一律换成 0~1 的 RGB。
///
/// * `[r, g, b]` 0~255 整数 —— 与谱面里按键的 `color` 同一种写法（见 `parse::pgr::RGBColor`）；
/// * `[r, g, b]` 0~1 浮点；
/// * `"#RRGGBB"` / `"RRGGBB"`。
///
/// `null` 与缺省同义（等于没写）。按键的 `color` 是 0~255，噪域按那个写法收，一份谱面里不必
/// 记两套颜色写法。
fn deserialize_zone_color<'de, D>(deserializer: D) -> Result<Option<[f32; 3]>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Repr {
        Null(()),
        Rgb([f32; 3]),
        Rgba([f32; 4]),
        Hex(String),
    }
    Ok(match Repr::deserialize(deserializer)? {
        Repr::Null(()) => None,
        Repr::Rgb(rgb) => Some(zone_color_from_rgb(rgb)),
        Repr::Rgba([r, g, b, _]) => Some(zone_color_from_rgb([r, g, b])),
        Repr::Hex(hex) => zone_color_from_hex(&hex).map_err(de::Error::custom)?,
    })
}

/// 单块噪域的材质覆盖（可选）：没写的字段沿用渲染配置里的全局值。
///
/// 原版格式里材质是**整帧一套**的（`Config` 里的 `block_area_*`），这条扩展让每块噪域各自带一套，
/// 于是同一个谱面里可以并存两种噪声 / 火花 / 颗粒。字段名与渲染配置一一对应（camelCase），
/// 前端只写与默认值不同的那几项，所以全是 `Option`。
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BlockAreaMaterial {
    pub block_area_noise_blotch: Option<bool>,
    pub block_area_spark: Option<bool>,
    pub block_area_distort: Option<bool>,
    pub block_area_hover: Option<bool>,
    pub block_area_hover_radius: Option<f32>,
    pub simplified_block_area: Option<bool>,
    pub block_area_displace_strength: Option<f32>,
    pub block_area_noise_radius: Option<f32>,
    pub block_area_noise_smoothness: Option<f32>,
    pub block_area_displace_speed: Option<f32>,
    pub block_area_edge_noise: Option<f32>,
    pub block_area_density: Option<f32>,
    pub block_area_pixel_scale: Option<f32>,
    pub block_area_alpha: Option<f32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawBlockArea {
    top_right_percentage: Percentage,
    bottom_left_percentage: Percentage,
    appear_time: f64,
    enable_time: f64,
    disable_time: f64,
    disappear_time: f64,
    /// `false` = Normal，`true` = Subtract（挖洞）
    #[serde(default)]
    pub is_subtract: bool,
    /// 这块噪域是否激活：`false` 的条目整条不生成（谱面里留着，引擎不画也不判）。
    ///
    /// 原版谱面没有这个字段，缺省就是激活；编辑器「更多 → 激活」关掉时会写 `false`。
    #[serde(default = "yes")]
    pub enable: bool,
    /// 这块噪域的调色板颜色（0~1 的 RGB）。缺省 = 原生红。
    ///
    /// 原版谱面的 `blockAreaList` 没有颜色字段（参考实现里原版噪域也永远是原生红），
    /// 所以这是 DPS 自己的可选扩展：写了就按这个色相画，没写就逐字节走原路径。
    /// 配色规则是「原版材质的饱和度 / 明度照搬，色相换成这个颜色」（片元的 `blockPalette()`）。
    /// 写法与按键的 `color` 一致（`[r, g, b]` 0~255），也认 0~1 浮点与 `"#RRGGBB"`，
    /// 见 [`deserialize_zone_color`]。
    #[serde(default, deserialize_with = "deserialize_zone_color")]
    pub color: Option<[f32; 3]>,
    /// 这块噪域自己的材质覆盖；缺省就整帧一套全局材质（原版行为）。
    #[serde(default)]
    pub material: Option<BlockAreaMaterial>,
    #[serde(default)]
    rotate_events: Vec<RawRotateEvent>,
    #[serde(default)]
    move_events: Vec<RawMoveEvent>,
    #[serde(default)]
    scale_events: Vec<RawScaleEvent>,
}

/// 4 个时间点驱动的生命周期相位。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockPhase {
    HiddenBefore,
    /// Ready：`appear` 起渐显，`enable` 前 0.5 s 转为闪烁（Ready 材质）
    Disabled,
    Active,
    /// 淡出中（Disabled 材质）
    DisabledOut,
    HiddenAfter,
}

#[derive(Clone, Debug)]
pub struct BlockArea {
    pub bottom_left: Vec2,
    pub top_right: Vec2,
    pub appear_time: f64,
    pub enable_time: f64,
    pub disable_time: f64,
    pub disappear_time: f64,
    pub is_subtract: bool,
    /// 这块噪域的调色板颜色（线性 0~1 的 RGB）。`None` = 原生红 = 走无颜色的原路径。
    ///
    /// 来源见 [`RawBlockArea::color`]；渲染侧由 [`Zone::is_colored`] 判定要不要启用彩色材质
    /// 与颜色平面。
    pub color: Option<[f32; 3]>,
    /// 这块噪域自己的材质覆盖（见 [`BlockAreaMaterial`]）。`None` = 用全局渲染配置。
    pub material: Option<BlockAreaMaterial>,
    pub rotate_events: Vec<BlockAreaEvent>,
    pub move_events: Vec<BlockAreaEvent>,
    pub scale_events: Vec<BlockAreaEvent>,
    /// 它在 `blockAreaList` 里的原始序号（从 0 起）
    pub index: usize,
    /// 「噪域优化」归组后的**形状族**（从 0 起）：几何 + 减算标记 + 相对动画都相同的条目共享它。
    ///
    /// 它只用来给「同一个噪域」挑号（见 `slot`），不是印在画面上的号。
    pub group: usize,
    /// 「噪域优化」下**真正印出来的复用号**（从 0 起）。
    ///
    /// 规则：**同一个噪域（形状族）的每一次出现都印同一个号**，而一条噪域彻底消失之后它的号
    /// 立刻可以交给下一个噪域——这就是「复用」。所以号的总数 ≈ 同时活着的噪域数的峰值，而不是
    /// 条目数、也不是噪域总数（`example/pez/ハテ…AT.pez`：14355 条 / 2649 个噪域 → 432 个号，
    /// 同时最多 268 个噪域在屏上 ⇒ 任何「同时不同号」的方案都不可能需要少于 268 个号）。
    ///
    /// 关掉「噪域优化」时印的号是 `index`，打开后印的是这个。
    pub slot: usize,
}

/// `t` 时刻的方块状态（归一化空间）。
#[derive(Clone, Copy, Debug)]
pub struct BlockState {
    pub center: Vec2,
    pub size: Vec2,
    pub rotation: f32,
    pub alpha: f32,
}

#[inline]
fn ratio(v: f64, span: f64) -> f32 {
    if span <= 0. {
        1.
    } else {
        (v / span).clamp(0., 1.) as f32
    }
}

impl BlockArea {
    /// 「强制定位」用的**合成全屏噪域**：谱面里没有（或不想要）任何噪域时，整屏铺一块。
    ///
    /// 几何取归一化空间的整块 `(0,0)-(1,1)`（= chart 空间的 `[-1,1] x [-1/aspect,1/aspect]`，
    /// 正好是可见区域）；四个时间取 `-∞ / -∞ / +∞ / +∞`，于是
    /// [`BlockArea::phase`] 对任何有限时刻都返回 `Active`、[`BlockArea::alpha`] 恒为 1，
    /// 也不会被 `Zone::from_area` 的 `HiddenBefore / HiddenAfter` 过滤掉。
    /// 三类动画事件全空 ⇒ 缩放 `(1,1)`、旋转 0、中心不动。
    ///
    /// `index` / `group` / `slot` 全填 `usize::MAX`：`draw_zone_numbers` 会把 `usize::MAX`
    /// 当成「这块不是谱面条目」而跳过（合成块本来也没有号可印），于是开着「简化噪域文字」
    /// 时不会在屏幕正中顶着一个巨大的「1」。
    pub fn force_position_fullscreen() -> Self {
        Self {
            bottom_left: vec2(0., 0.),
            top_right: vec2(1., 1.),
            appear_time: f64::NEG_INFINITY,
            enable_time: f64::NEG_INFINITY,
            disable_time: f64::INFINITY,
            disappear_time: f64::INFINITY,
            is_subtract: false,
            color: None,
            material: None,
            rotate_events: Vec::new(),
            move_events: Vec::new(),
            scale_events: Vec::new(),
            index: usize::MAX,
            group: usize::MAX,
            slot: usize::MAX,
        }
    }

    pub fn from_raw(raw: RawBlockArea, index: usize) -> Self {
        let mut rotate_events = raw
            .rotate_events
            .into_iter()
            .map(|e| BlockAreaEvent::new(e.anchor.vec(), e.time, e.ease_type, e.ease_type, vec2(e.rotation, 0.)))
            .collect::<Vec<_>>();
        let mut move_events = raw
            .move_events
            .into_iter()
            .map(|e| BlockAreaEvent::new(vec2(0.5, 0.5), e.time, e.ease_type_x, e.ease_type_y, e.end_position.vec()))
            .collect::<Vec<_>>();
        let mut scale_events = raw
            .scale_events
            .into_iter()
            .map(|e| BlockAreaEvent::new(e.anchor.vec(), e.time, e.ease_type_x, e.ease_type_y, e.scale.vec()))
            .collect::<Vec<_>>();
        rotate_events.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
        move_events.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
        scale_events.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
        Self {
            bottom_left: raw.bottom_left_percentage.vec(),
            top_right: raw.top_right_percentage.vec(),
            appear_time: raw.appear_time,
            enable_time: raw.enable_time,
            disable_time: raw.disable_time,
            disappear_time: raw.disappear_time,
            is_subtract: raw.is_subtract,
            color: raw.color,
            material: raw.material,
            rotate_events,
            move_events,
            scale_events,
            index,
            // 归组之前「每条就是它自己的那个噪域」；`group_block_areas` 再把同形状的改写掉。
            group: index,
            slot: index,
        }
    }

    /// 「谱面倒放」：时间窗与几条事件轨道一起沿时间轴翻过来 —— 出现 / 消失、启用 / 停用成对
    /// 对调，事件时刻取 `total - time` 后重新按升序排好（消费侧假定事件有序）。
    pub fn reverse(&mut self, total: f64) {
        let (appear, enable, disable, disappear) = (
            self.appear_time,
            self.enable_time,
            self.disable_time,
            self.disappear_time,
        );
        self.appear_time = total - disappear;
        self.enable_time = total - disable;
        self.disable_time = total - enable;
        self.disappear_time = total - appear;
        for events in [
            &mut self.rotate_events,
            &mut self.move_events,
            &mut self.scale_events,
        ] {
            for event in events.iter_mut() {
                event.time = total - event.time;
            }
            events.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
        }
    }

    /// 这块噪域在 `t` 时刻该不该按**已生效**（实心那一趟）画。
    ///
    /// 平时就是 `enable..disable` 那一段；`swap`（「激活性对调」）把两段画法互换：
    /// 原本生效的那段改用未生效的画法，前后两段反而按已生效画。噪域自己的出现 / 消失
    ///（`appear` / `disappear`）不受影响，遮挡与显隐也只跟着这一趟走。
    #[inline]
    pub fn is_active(&self, t: f64, swap: bool) -> bool {
        (self.phase(t) == BlockPhase::Active) != swap
    }

    pub fn phase(&self, t: f64) -> BlockPhase {
        if t < self.appear_time {
            BlockPhase::HiddenBefore
        } else if t < self.enable_time {
            BlockPhase::Disabled
        } else if t < self.disable_time {
            BlockPhase::Active
        } else if t < self.disappear_time {
            BlockPhase::DisabledOut
        } else {
            BlockPhase::HiddenAfter
        }
    }

    pub fn alpha(&self, t: f64) -> f32 {
        if t < self.appear_time || t >= self.disappear_time {
            0.
        } else if t < self.enable_time {
            // `appear -> enable` 整段线性渐显，只有最后 `BLOCK_READY_DURATION` 秒换成
            // 闪烁（不是「到这时才出现」）。
            if t >= self.enable_time - BLOCK_READY_DURATION {
                self.ready_alpha(t)
            } else {
                ratio(t - self.appear_time, self.enable_time - self.appear_time)
            }
        } else if t < self.disable_time {
            1.
        } else {
            1. - ratio(t - self.disable_time, self.disappear_time - self.disable_time)
        }
    }

    /// `enable` 前 `BLOCK_READY_DURATION` 秒内的闪烁：**不消失**，而是在「亮」与
    /// 「该时刻 `appear -> enable` 的线性渐显值」之间交替 ——
    /// 亮 → 原来 → 亮 → 原来 → 亮 → 原来 → `enable`，共三下亮，每一个「亮 + 原来」占 1/6 s。
    /// 两个电平都乘 `BLOCK_READY_BLINK_PEAK`（0.75）：最大亮度比全不透明低 25%，
    /// 同时三下闪烁的对比度与之前完全一致。
    pub fn ready_alpha(&self, t: f64) -> f32 {
        let base = ratio(t - self.appear_time, self.enable_time - self.appear_time);
        let start = (self.enable_time - BLOCK_READY_DURATION).max(self.appear_time);
        if t < start {
            return base;
        }
        let period = (self.enable_time - start) / BLOCK_READY_BLINKS;
        if period <= 0. {
            return BLOCK_READY_BLINK_PEAK;
        }
        let f = ((t - start) / period).fract() as f32;
        if f < 0.5 {
            BLOCK_READY_BLINK_PEAK
        } else {
            base * BLOCK_READY_BLINK_PEAK
        }
    }

    /// 归一化空间下的原始矩形 `(x0, y0, x1, y1)`。
    pub fn base_rect(&self) -> (f32, f32, f32, f32) {
        (
            self.bottom_left.x.min(self.top_right.x),
            self.bottom_left.y.min(self.top_right.y),
            self.bottom_left.x.max(self.top_right.x),
            self.bottom_left.y.max(self.top_right.y),
        )
    }

    /// `t` 时刻的 `(中心, 尺寸, 旋转角, alpha)`；不在生命周期内返回 `None`。
    ///
    /// 与 `index/main.js` 的 `draw_block_mask` 一致：中心取 moveEvents（缺省是矩形中心），
    /// 尺寸 = base size × |scale|，绕自身中心旋转。
    pub fn state(&self, t: f64) -> Option<BlockState> {
        let alpha = self.alpha(t);
        if alpha <= 0. {
            return None;
        }
        let (x0, y0, x1, y1) = self.base_rect();
        let base_center = vec2((x0 + x1) / 2., (y0 + y1) / 2.);
        let base_size = vec2(x1 - x0, y1 - y0);
        let center = eval_events(&self.move_events, t, base_center);
        let scale = eval_events(&self.scale_events, t, Vec2::ONE);
        let rotation = eval_events(&self.rotate_events, t, Vec2::ZERO).x;
        let size = vec2(base_size.x * scale.x.abs(), base_size.y * scale.y.abs());
        if size.x <= 1e-6 || size.y <= 1e-6 {
            return None;
        }
        Some(BlockState {
            center,
            size,
            rotation,
            alpha,
        })
    }

    /// 归一化空间下的轴对齐包围盒，已裁到 `[0, 1]²`。
    pub fn bounds(&self, t: f64) -> Option<(f32, f32, f32, f32)> {
        let st = self.state(t)?;
        let half = st.size / 2.;
        let x0 = (st.center.x - half.x).max(0.);
        let y0 = (st.center.y - half.y).max(0.);
        let x1 = (st.center.x + half.x).min(1.);
        let y1 = (st.center.y + half.y).min(1.);
        if x1 - x0 <= 1e-5 || y1 - y0 <= 1e-5 {
            return None;
        }
        Some((x0, y0, x1, y1))
    }
}

/// 在关键帧序列上求值。事件只有“到达时刻”，缓动挂在**起点**关键帧上
/// （与当前 `index/main.js` 的 `eval_xy_track` / `eval_num_track` 一致：取 `evs[i]`）；
/// 第一个关键帧之前取默认值。
fn eval_events(events: &[BlockAreaEvent], t: f64, default: Vec2) -> Vec2 {
    let Some(first) = events.first() else {
        return default;
    };
    if t < first.time {
        return default;
    }
    let mut i = 0;
    while i + 1 < events.len() && events[i + 1].time <= t {
        i += 1;
    }
    let cur = &events[i];
    let Some(next) = events.get(i + 1) else {
        return cur.value;
    };
    let span = next.time - cur.time;
    let p = if span <= 0. { 1. } else { ((t - cur.time) / span).clamp(0., 1.) as f32 };
    vec2(cur.value.x + (next.value.x - cur.value.x) * ease(cur.ease_x, p), cur.value.y + (next.value.y - cur.value.y) * ease(cur.ease_y, p))
}

// ---------------------------------------------------------------------------
// 外观参数
// ---------------------------------------------------------------------------

/// BlockArea 这一层的对外开关。
///
/// 上游材质参数（`_DisplaceStrength` / `_FillColor` / `_EdgeOpacity` … 那一整组）
/// 现在住在 `native/shader.rs` 的 `FLOATS` / `COLORS` 里，不再由这里持有。
#[derive(Clone)]
pub struct BlockAreaStyle {
    /// 整个 BlockArea 层
    pub enabled: bool,
    /// 「简化噪域」：共用同一份原生材质，只把 uniform 覆写成纯色填充
    pub simplified: bool,
    /// 「噪域优化」：把几何与动画形状相同的条目认成**同一个噪域的多次出现**，
    /// 编号共享（`BlockArea::group`）。只改编号的含义，画面逐像素不变
    pub reuse: bool,
}

impl Default for BlockAreaStyle {
    fn default() -> Self {
        Self {
            enabled: true,
            simplified: false,
            reuse: false,
        }
    }
}

// ---------------------------------------------------------------------------
// 渲染器
// ---------------------------------------------------------------------------

/// BlockArea 这一层的配置持有者。
///
/// 真正的渲染在 `native::render_all`；这里只保留开关，以及 `Chart` 里那个稳定的字段位置
///（`Chart::with_block_area_style`）。
pub struct BlockAreaRenderer {
    pub style: BlockAreaStyle,
}

impl Default for BlockAreaRenderer {
    fn default() -> Self {
        Self { style: BlockAreaStyle::default() }
    }
}

// ---------------------------------------------------------------------------
// 便捷入口
// ---------------------------------------------------------------------------

/// 从谱面 JSON 的 `blockAreaList` 字段解析。
///
/// 同一个数组里可能混着 rpe-next v220 的条目（字段是 `bottomLeft` / `topRight`），那些归
/// [`next::parse_next`] 管；这里显式跳过，免得两套字段互相污染。
/// `enable: false` 的条目也一并跳过 —— 编辑器把没激活的噪域留在谱面里，但不该画出来。
pub fn parse_block_areas(value: Option<&serde_json::Value>) -> Vec<BlockArea> {
    let Some(serde_json::Value::Array(list)) = value else {
        return Vec::new();
    };
    list.iter()
        .enumerate()
        .filter(|(_, v)| !next::is_next_block_area(v))
        .filter_map(|(i, v)| {
            serde_json::from_value::<RawBlockArea>(v.clone())
                .ok()
                .filter(|raw| raw.enable)
                .map(|raw| BlockArea::from_raw(raw, i))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 「噪域优化」：把「同一个噪域」的多次出现归成一组
// ---------------------------------------------------------------------------

/// 一个**可复用的噪域**。「噪域优化」打开后，「简化噪域文字」印的就是它的编号。
///
/// 原版 `blockAreaList` 里每一条都是「方块的某一次出现」——`disappearTime` 一过就彻底没了，
/// 想让它再出现只能再写一条。于是同一张谱常常堆着大量**几何与动画完全一样、只有 4 个时间
/// 不同**的条目（例：`example/pez/ハテ…AT.pez` 有 14355 条，归组后只剩几百个真正不同的噪域）。
///
/// `windows` 是它各次出现的下标（升序，指向 `Chart::block_areas`）。渲染**逐像素不变**：
/// 每个窗口照旧按自己的 4 个时间独立显隐、各自算掩码；变的只是编号的含义——关掉「噪域优化」
/// 时编号是「谱面里的第几条」，打开后是「第几个噪域」。
#[derive(Clone, Debug)]
pub struct BlockGroup {
    /// 噪域编号（从 0 起，按该噪域**首次出现**的先后排）
    pub index: usize,
    /// 各次出现的下标（升序，指向 `Chart::block_areas`）
    pub windows: Vec<usize>,
}

/// 「同一个噪域」的量化粒度：坐标 / 相对时间都乘它再取整，量化成可哈希的整数。
///
/// 归一化空间里坐标是 0~1（可以超出），1e-6 远小于任何可见差异；时间取**相对 `appearTime`**
/// 的秒数，1e-6 s = 1 µs。复制出来的副本通常逐位相同，量化只是为了抹掉 f32 存储的末位噪声——
/// 代价是「只差一两微秒、却正好跨过取整边界」的两条会被算成两个噪域（编号多一个，画面不受影响）。
const SHAPE_QUANT: f64 = 1_000_000.;

#[inline]
fn quantize(v: f64) -> i64 {
    (v * SHAPE_QUANT).round() as i64
}

/// 材质覆盖的可哈希写法：未设置的项与「设成默认值」要能区分（前者沿用全局配置，
/// 后者是明写），所以 `None` 单独用一个哨兵值表示。
fn push_material_key(key: &mut Vec<i64>, material: &BlockAreaMaterial) {
    fn opt_bool(key: &mut Vec<i64>, value: Option<bool>) {
        key.push(match value {
            None => 2,
            Some(false) => 0,
            Some(true) => 1,
        });
    }
    fn opt_num(key: &mut Vec<i64>, value: Option<f32>) {
        key.push(match value {
            None => i64::MIN,
            Some(v) if v.is_finite() => quantize(v as f64),
            Some(_) => i64::MAX,
        });
    }
    opt_bool(key, material.block_area_noise_blotch);
    opt_bool(key, material.block_area_spark);
    opt_bool(key, material.block_area_distort);
    opt_bool(key, material.block_area_hover);
    opt_bool(key, material.simplified_block_area);
    opt_num(key, material.block_area_hover_radius);
    opt_num(key, material.block_area_displace_strength);
    opt_num(key, material.block_area_noise_radius);
    opt_num(key, material.block_area_noise_smoothness);
    opt_num(key, material.block_area_displace_speed);
    opt_num(key, material.block_area_edge_noise);
    opt_num(key, material.block_area_density);
    opt_num(key, material.block_area_pixel_scale);
    opt_num(key, material.block_area_alpha);
}

/// 把一类事件的关键帧按「相对 `appear_time`」写进键。
#[inline]
fn push_event_key(key: &mut Vec<i64>, events: &[BlockAreaEvent], appear_time: f64) {
    key.push(events.len() as i64);
    for e in events {
        key.push(quantize(e.time - appear_time));
        key.push(e.ease_x as i64);
        key.push(e.ease_y as i64);
        key.push(quantize(e.anchor.x as f64));
        key.push(quantize(e.anchor.y as f64));
        key.push(quantize(e.value.x as f64));
        key.push(quantize(e.value.y as f64));
    }
}

impl BlockArea {
    /// 这个方块「长什么样」＝ 几何 + 是否减算 + **以 `appearTime` 归一后的动画关键帧**。
    ///
    /// 刻意**不含** 4 个时间：同一份方块整体挪一段时间再复制一份，4 个时间全变了、
    /// 相对动画却一模一样，那正是「同一个噪域又出现了一次」。
    fn push_shape_key(&self, key: &mut Vec<i64>) {
        key.push(quantize(self.bottom_left.x as f64));
        key.push(quantize(self.bottom_left.y as f64));
        key.push(quantize(self.top_right.x as f64));
        key.push(quantize(self.top_right.y as f64));
        key.push(self.is_subtract as i64);
        push_event_key(key, &self.rotate_events, self.appear_time);
        push_event_key(key, &self.move_events, self.appear_time);
        push_event_key(key, &self.scale_events, self.appear_time);
        // 材质也算「长什么样」：材质不同的两块不能并成一族，否则「噪域优化」会把它们
        // 分到同一个 `slot`，两种材质抢同一套 uniform。
        match &self.material {
            None => key.push(0),
            Some(material) => {
                key.push(1);
                push_material_key(key, material);
            }
        }
    }
}

/// 「噪域优化」的两步：先按形状归族（写回 `BlockArea::group`），再给每个噪域分一个可复用的号
/// （写回 `BlockArea::slot`，同一族的每条出现都拿到同一个号）。返回形状族（按首次出现的先后）。
///
/// 形状族编号只能是「首次出现的顺序」（谱面里没有编号字段，原版格式也没有）；真正印出来的是
/// `slot`——一条噪域死掉之后它的号立刻能被后来者接手。
pub fn group_block_areas(areas: &mut [BlockArea]) -> Vec<BlockGroup> {
    use std::collections::hash_map::DefaultHasher;
    use std::collections::HashMap;
    use std::hash::{Hash, Hasher};

    // 每个噪域留一份完整键：哈希桶里还要复核一遍，免得碰撞把两个方块并成一个。
    // 遍历时复用同一个 `key` 缓冲区，省得给上万条各分配一遍。
    let mut groups: Vec<BlockGroup> = Vec::new();
    let mut group_keys: Vec<Vec<i64>> = Vec::new();
    let mut buckets: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut key: Vec<i64> = Vec::new();

    for (i, area) in areas.iter_mut().enumerate() {
        key.clear();
        area.push_shape_key(&mut key);
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let candidates = buckets.entry(hasher.finish()).or_default();
        let group = match candidates.iter().copied().find(|g| group_keys[*g] == key) {
            Some(g) => g,
            None => {
                let g = groups.len();
                groups.push(BlockGroup {
                    index: g,
                    windows: Vec::new(),
                });
                group_keys.push(key.clone());
                candidates.push(g);
                g
            }
        };
        groups[group].windows.push(i);
        area.group = group;
    }

    // —— 编号复用：给每个噪域（形状族的全部出现）分一个号，号用完就能被下一个噪域接手 ——
    // 一条噪域 `disappearTime` 一过就彻底没用了（它不会再出现第二次），所以它的号可以交给下一个
    // 噪域用；同一个噪域的多次出现永远共享一个号（哪怕两三次出现同时在屏上——它们本来就是一个
    // 噪域）。于是**号的总数 ≈ 同时存在的噪域数的峰值**，而不是条目数、也不是噪域总数。
    // 约束只有一条「同一时刻活着的两个噪域不同号」，所以按「首次出现的先后」贪心取最小空号即可
    //（噪域的一生是 [最早出现, 最晚消失) 这段区间，区间图的色数 = 最大重叠数）。
    // 时间先量化成微秒，这样「空出来的时刻」能用整数比较，不受浮点抖动影响（与形状键同一把尺子）。
    let mut firsts: Vec<i64> = Vec::with_capacity(groups.len());
    let mut lasts: Vec<i64> = Vec::with_capacity(groups.len());
    for group in &groups {
        firsts.push(
            group
                .windows
                .iter()
                .map(|w| quantize(areas[*w].appear_time))
                .min()
                .unwrap_or(0),
        );
        lasts.push(
            group
                .windows
                .iter()
                .map(|w| quantize(areas[*w].disappear_time))
                .max()
                .unwrap_or(0),
        );
    }

    // 贪心必须**按时间顺序**推进：族本来是按它们在 `blockAreaList` 里第一次被看到的顺序建的，
    // 而谱面列表并不保证时间有序（ハテ AT 里有 281 处 `appearTime` 比上一条更早），照列表顺序扫
    // 就会把编号小的号先发给后来才出现的噪域，先出现的反倒拿到大号。实测 1665/2649 个族的号与
    // 时间顺序下的答案不同（差得最多的一族：列表顺序给 430，时间顺序给 18）——而「复用优先用编号
    // 最小的空号」正是这个功能要说的事，所以先把族按首次出现的先后排好，再顺序扫。
    // 排序键里的 `*g` 保证先后并列（同一时刻首次出现）时结果与谱面顺序一致、可复现。
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by_key(|g| (firsts[*g], *g));
    if order.iter().enumerate().any(|(pos, g)| pos != *g) {
        let mut new_pos = vec![0usize; groups.len()];
        for (pos, g) in order.iter().enumerate() {
            new_pos[*g] = pos;
        }
        let mut sorted: Vec<BlockGroup> = Vec::with_capacity(groups.len());
        for g in &order {
            sorted.push(BlockGroup {
                index: sorted.len(),
                windows: std::mem::take(&mut groups[*g].windows),
            });
        }
        groups = sorted;
        firsts = order.iter().map(|g| firsts[*g]).collect();
        lasts = order.iter().map(|g| lasts[*g]).collect();
        // 族换了位置，`BlockArea::group` 也得跟着改指，否则 `reuse` 时印出来的号会指错族。
        for area in areas.iter_mut() {
            area.group = new_pos[area.group];
        }
    }

    let mut free_at: Vec<i64> = Vec::new();
    for (pos, group) in groups.iter().enumerate() {
        let appear = firsts[pos];
        let disappear = lasts[pos];
        let slot = free_at
            .iter()
            .position(|f| *f <= appear)
            // 一个空号都没有才开新号（此时所有号都被别的噪域占着，非开不可）。
            .unwrap_or_else(|| {
                free_at.push(i64::MIN);
                free_at.len() - 1
            });
        free_at[slot] = disappear;
        for w in &group.windows {
            areas[*w].slot = slot;
        }
    }

    groups
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------
