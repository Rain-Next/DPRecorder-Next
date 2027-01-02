//! rpe-next v220 噪域：`blockAreaList` 里字段是 `bottomLeft` / `topRight` 的那一类。
//!
//! 与原生百分比噪域（父模块的 [`super::BlockArea`]）刻意分开，因为两者的输入空间不同：
//! * 时间：rpe-next 用**全局 beat**，靠谱面 `BPMList` 换算成秒（[`Tempo`]）；原生用秒。
//! * 坐标：rpe-next 用 RPE 1350x900 画布的**画布单位**，原点在画布中心，x ∈ [-675, 675]、
//!   y ∈ [-450, 450]；原生用 (0,0)~(1,1) 的归一化百分比。
//! * 形状：rpe-next 由 `bottomLeft` / `topRight` 定矩形，横移 / 纵移 / 旋转 / 横缩放 / 纵缩放
//!   是五条**独立轨道**，事件可带 1..29 号标准缓动或 bezier；原生只有三类事件。
//!
//! 换算：一个画布单位在 chart 空间里是 `UNIT = 2 / 1350`（x 半宽 1 对应 675 单位）。
//! 纵向要再乘 `1.5 / aspect`：画布纵向 450 单位、chart 空间纵向半高是 `1 / aspect`，
//! 而 `450 * UNIT * (1.5 / aspect) == 1 / aspect`。这等价于参考实现 `Zone::y_scale` 的作用，
//! 本模块把它**折进** `Zone::center.y` 与 `Zone::half.y` —— DPS 的 [`Zone`] 没有 `y_scale`，
//! 掩码与着色器都只认 chart 空间里绕中心旋转的矩形。
//!
//! 精度：解析、缓动、bezier 求根、仿射矩阵合成全部在 `f64` 里做（与参考实现逐位一致），
//! 只在最后产出 [`Zone`] 时舍入到 `f32`；这个舍入在 chart 空间里远小于一个像素。
//!
//! 已知偏差：参考实现是「先在画布空间旋转、再整体纵向压扁」，`aspect != 1.5` 时那是平行四边形；
//! [`Zone`] 只能表达旋转矩形，所以这里按「chart 空间里绕中心旋转的矩形」处理。轴对齐矩形在
//! 任何 aspect 下都完全一致，`aspect == 1.5` 时与参考实现完全一致，其余情况旋转块有
//! `O(1 - 1.5 / aspect)` 的二阶偏差；渲染与遮挡判定用同一套几何，二者始终自洽。

use super::layers::{NoiseLayers, DEFAULT_LAYER_ID};
use super::native::touch_inset_world;
use crate::core::{Vector, Zone};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use tracing::warn;

/// 时间比较容差。beat 换算成秒会有累加误差，边界判定一律用 `time + EPS` 比较，
/// 免得同一时刻因为误差被判成「还没到」。
const EPS: f64 = 1e-9;
/// RPE 1350x900 画布单位 → chart 空间的换算系数（x 方向）。
const UNIT: f64 = 2. / 1350.;

/// 画布单位下的一个点 / 一角的坐标。
#[derive(Clone, Copy, Debug, Deserialize)]
struct Position {
    x: f64,
    y: f64,
}

/// RPE 用 `[整数, 分子, 分母]` 表示 beat，`value() = 整数 + 分子 / 分母`，允许负数。
#[derive(Clone, Copy, Deserialize)]
struct Beat([i64; 3]);

impl Beat {
    fn value(self) -> Result<f64> {
        ensure!(
            self.0[2] > 0 && self.0.iter().all(|v| v.unsigned_abs() <= 9_007_199_254_740_991),
            "invalid beat fraction"
        );
        Ok(self.0[0] as f64 + self.0[1] as f64 / self.0[2] as f64)
    }
}

/// 谱面 BPM 表 → beat 到秒的换算（`beat, bpm, 该段起点的秒` 三元组）。
///
/// 独立于判定线自己的 BPM（那条要除 `bpmFactor`，这里不除），也不叠谱面音频 offset：
/// 谱面 offset 已经在 `res.time` 里减掉了，所以第一条 BPM 从 beat 0 起算即可。
pub struct Tempo(Vec<(f64, f64, f64)>);

impl Tempo {
    pub fn new(entries: impl IntoIterator<Item = (f64, f64)>) -> Result<Self> {
        let mut entries: Vec<_> = entries.into_iter().collect();
        ensure!(!entries.is_empty(), "empty BPMList");
        ensure!(
            entries.iter().all(|(beat, bpm)| beat.is_finite() && bpm.is_finite() && *bpm > 0.),
            "invalid BPMList"
        );
        entries.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut result = Vec::with_capacity(entries.len());
        // 第一段从 beat 0 起算，所以第一项之前若还有负 beat，秒数自然是负的。
        let mut seconds = entries[0].0 * 60. / entries[0].1;
        for (i, &(beat, bpm)) in entries.iter().enumerate() {
            if i != 0 {
                seconds += (beat - entries[i - 1].0) * 60. / entries[i - 1].1;
            }
            result.push((beat, bpm, seconds));
        }
        Ok(Self(result))
    }

    /// `beat` 时刻在第几秒（相对谱面起点）。
    pub fn seconds(&self, beat: f64) -> f64 {
        let i = self.0.partition_point(|e| e.0 <= beat).saturating_sub(1);
        let (b, bpm, sec) = self.0[i];
        sec + (beat - b) * 60. / bpm
    }

    fn time(&self, beat: Beat) -> Result<f64> {
        Ok(self.seconds(beat.value()?))
    }
}

fn one() -> f64 {
    1.
}

fn linear() -> u8 {
    1
}

fn points() -> [f64; 4] {
    [0., 0., 1., 1.]
}

/// 布尔开关，允许写成 `true` / `false` 或 `0` / `1`，缺省为假。
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(untagged)]
enum Flag {
    #[default]
    Absent,
    Bool(bool),
    Number(u8),
}

impl Flag {
    fn get(self) -> Result<bool> {
        match self {
            Self::Absent => Ok(false),
            Self::Bool(v) => Ok(v),
            Self::Number(v) => {
                ensure!(v <= 1, "flag must be 0/1 or boolean");
                Ok(v == 1)
            }
        }
    }
}

/// `readyFlash`：`true` / 缺省 = 0.5 秒，`false` = 0，数字 = 该秒数（取到毫秒）。
#[derive(Default, Deserialize)]
#[serde(untagged)]
enum Ready {
    #[default]
    Absent,
    Bool(bool),
    Seconds(f64),
}

impl Ready {
    fn seconds(self) -> f64 {
        match self {
            Self::Absent | Self::Bool(true) => 0.5,
            Self::Bool(false) => 0.,
            Self::Seconds(v) => (v.max(0.) * 1000.).round() / 1000.,
        }
    }
}

/// 一条动画事件：在 `startTime..endTime` 之间把某个量从 `start` 变到 `end`。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    start_time: Beat,
    end_time: Beat,
    start: f64,
    end: f64,
    /// 1..29，见 [`curve`]；缺省线性。
    #[serde(default = "linear")]
    easing_type: u8,
    /// 缓动只在这个归一化区间 `[easing_left, easing_right]` 内取值，其余部分夹住。
    #[serde(default)]
    easing_left: f64,
    #[serde(default = "one")]
    easing_right: f64,
    #[serde(default)]
    bezier: Flag,
    /// `[x1, y1, x2, y2]`，三次 bezier 的两个控制点（端点固定为 (0,0)/(1,1)）。
    #[serde(default = "points")]
    bezier_points: [f64; 4],
    /// 瞬变事件：要求 `start == end`。
    #[serde(default)]
    inst: Flag,
    /// 旋转 / 缩放绕哪个画布点做；横移纵移轨道不允许带。
    anchor: Option<Position>,
    /// 合成链用：本事件的变换从哪个值「接着」算，缺省用 `start` / `end`。
    transform_start: Option<f64>,
    transform_end: Option<f64>,
    /// 零时长的累积步进，同一时刻可链多条。
    #[serde(default)]
    transform_step: bool,
}

/// 一个生效区间：只有落在它里面才计入遮挡，区间开始前 `readyFlash` 秒是闪烁窗口。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Interval {
    start_time: Beat,
    end_time: Beat,
    #[serde(default)]
    ready_flash: Ready,
}

/// 一条 rpe-next 噪域的原始数据（`blockAreaList` 里的一个元素）。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AreaData {
    bottom_left: Position,
    top_right: Position,
    appear_time: Beat,
    disappear_time: Beat,
    /// 减算块：不画外观、只从遮挡里「减掉」一块（奇偶规则里算一次反转）。
    #[serde(default)]
    is_invert: bool,
    #[serde(default)]
    active_intervals: Vec<Interval>,
    #[serde(default)]
    move_x_events: Vec<Event>,
    #[serde(default)]
    move_y_events: Vec<Event>,
    #[serde(default)]
    rotate_events: Vec<Event>,
    #[serde(default)]
    scale_x_events: Vec<Event>,
    #[serde(default)]
    scale_y_events: Vec<Event>,
    /// 这块噪域的颜色，写法与按键的 `color` 一致（见 [`super::RawBlockArea::color`]）。
    #[serde(default, deserialize_with = "super::deserialize_zone_color")]
    color: Option<[f32; 3]>,
    /// v230 起这一条属于哪一层（`noiseAreaLayers` 的 `id`）；缺省归 [`DEFAULT_LAYER_ID`]。
    #[serde(default)]
    layer_id: Option<String>,
}

/// 齐次仿射矩阵（`f64`，与参考实现一致）。
type Affine = nalgebra::Matrix3<f64>;

#[derive(Clone, Copy)]
enum Axis {
    /// 绝对位移（横移 / 纵移）：不做矩阵合成，只把采样值当成坐标。
    Move,
    X,
    Y,
    Rotate,
}

impl Axis {
    /// 旋转 / 缩放要绕 `anchor` 做，所以必须有锚点；位移不需要。
    fn anchored(self) -> bool {
        !matches!(self, Self::Move)
    }

    /// 从 `from` 变到 `to` 这一步的仿射（绕 `anchor`）。
    fn relative(self, from: f64, to: f64, anchor: Position) -> Affine {
        let mut m = Affine::identity();
        match self {
            Self::Move => {}
            Self::Rotate => {
                let (s, c) = (to - from).to_radians().sin_cos();
                m[(0, 0)] = c;
                m[(0, 1)] = s;
                m[(1, 0)] = -s;
                m[(1, 1)] = c;
                m[(0, 2)] = anchor.x - c * anchor.x - s * anchor.y;
                m[(1, 2)] = anchor.y + s * anchor.x - c * anchor.y;
            }
            _ => {
                // 缩放用前后比值：`from == 0` 或结果非有限时退化成不变（不做除法）。
                let ratio = to / from;
                let scale = if from == 0. || !ratio.is_finite() { 1. } else { ratio };
                let i = usize::from(matches!(self, Self::Y));
                m[(i, i)] = scale;
                m[(i, 2)] = (if i == 0 { anchor.x } else { anchor.y }) * (1. - scale);
            }
        }
        m
    }
}

struct TimedEvent {
    data: Event,
    /// `startTime` / `endTime` 换算成秒后的结果。
    start: f64,
    end: f64,
    /// 本事件开始前的累积仿射（前面的锚定事件都已结算进去）。
    prefix: Affine,
}

/// 一条轨道：同一类事件按时序排好，采样出某个时刻的「值 + 正在跑的事件」。
struct Track {
    events: Vec<TimedEvent>,
    axis: Axis,
    fallback: f64,
}

impl Track {
    fn new(events: Vec<Event>, axis: Axis, fallback: f64, center: Position, tempo: &Tempo) -> Result<Self> {
        let mut result = Self { events: Vec::with_capacity(events.len()), axis, fallback };
        for data in events {
            let start = tempo.time(data.start_time)?;
            let end = tempo.time(data.end_time)?;
            ensure!(start <= end, "event starts after its end");
            ensure!(data.start.is_finite() && data.end.is_finite(), "non-finite event value");
            ensure!((1..=29).contains(&data.easing_type), "easingType must be 1..29");
            ensure!(
                data.easing_left >= 0. && data.easing_right <= 1. && data.easing_left < data.easing_right,
                "invalid easing bounds"
            );
            ensure!(!data.inst.get()? || data.start == data.end, "inst requires equal start/end values");
            if data.bezier.get()? {
                ensure!(
                    data.bezier_points.iter().all(|v| v.is_finite())
                        && (0. ..=1.).contains(&data.bezier_points[0])
                        && (0. ..=1.).contains(&data.bezier_points[2]),
                    "invalid bezierPoints"
                );
            }
            if axis.anchored() {
                let a = data.anchor.context("missing transform anchor")?;
                ensure!(a.x.is_finite() && a.y.is_finite(), "invalid anchor");
            } else {
                ensure!(
                    data.transform_start.is_none() && data.transform_end.is_none() && !data.transform_step,
                    "transform metadata on movement track"
                );
            }
            ensure!(
                data.transform_start.into_iter().chain(data.transform_end).all(|v| v.is_finite()),
                "invalid transform reference"
            );
            ensure!(!data.transform_step || start == end, "transformStep requires zero duration");
            result.events.push(TimedEvent { data, start, end, prefix: Affine::identity() });
        }
        // 稳定排序：同一时刻的瞬变步进要保持文件里的先后顺序，累积仿射才对得上。
        result.events.sort_by(|a, b| a.start.total_cmp(&b.start));
        for i in 1..result.events.len() {
            let (before, after) = result.events.split_at_mut(i);
            let prev = &before[i - 1];
            let next = &mut after[0];
            // 同一时刻的零时长 transformStep 允许首尾相接，其余情况必须留出间隔。
            let chain = axis.anchored() && prev.start == next.start && prev.start == prev.end && prev.data.transform_step;
            ensure!(next.start >= prev.end && (next.start != prev.start || chain), "overlapping events");
            if axis.anchored() {
                let anchor = prev.data.anchor.unwrap_or(center);
                let from = prev.data.transform_start.unwrap_or(prev.data.start);
                let end = prev.data.transform_end.unwrap_or(prev.data.end);
                let next_from = next.data.transform_start.unwrap_or(next.data.start);
                next.prefix = axis.relative(end, next_from, anchor) * axis.relative(from, end, anchor) * prev.prefix;
            }
        }
        Ok(result)
    }

    /// 采样：`(值, 正在跑的事件)`。一个事件都没命中的时候用 `fallback`。
    fn sample(&self, time: f64) -> (f64, Option<&TimedEvent>) {
        let n = self.events.partition_point(|e| e.start <= time + EPS);
        if n == 0 {
            return (self.fallback, None);
        }
        let entry = &self.events[n - 1];
        let e = &entry.data;
        if e.start == e.end {
            return (e.start, Some(entry));
        }
        let p = if entry.end == entry.start {
            1.
        } else {
            ((time - entry.start) / (entry.end - entry.start)).clamp(0., 1.)
        };
        let eased = if e.bezier.get().unwrap_or(false) {
            // 解 x(t) = p 再取 y：不能直接对 y 用进度，否则和导出器的曲线形状对不上。
            // 控制点不量化，40 次二分足够把 t 压到 1e-12。
            let [x1, y1, x2, y2] = e.bezier_points;
            let component =
                |t: f64, a, b| 3. * t * (1. - t).powi(2) * a + 3. * t * t * (1. - t) * b + t.powi(3);
            let (mut lo, mut hi) = (0., 1.);
            for _ in 0..40 {
                let mid = (lo + hi) / 2.;
                if component(mid, x1, x2) < p {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            component((lo + hi) / 2., y1, y2)
        } else {
            // easingLeft / easingRight 把缓动曲线的一段区间拉伸到整个事件时长。
            let f = |v: f64| curve(e.easing_type, v);
            let base = f(e.easing_left);
            let range = f(e.easing_right) - base;
            if range.abs() < 1e-12 {
                p
            } else {
                (f(e.easing_left + (e.easing_right - e.easing_left) * p) - base) / range
            }
        };
        (e.start + (e.end - e.start) * eased, Some(entry))
    }

    /// 把事件带来的仿射作用到点上（没命中事件就是恒等）。
    fn transform(&self, point: nalgebra::Vector3<f64>, sample: (f64, Option<&TimedEvent>), center: Position) -> nalgebra::Vector3<f64> {
        if let Some(e) = sample.1 {
            self.axis.relative(
                e.data.transform_start.unwrap_or(e.data.start),
                sample.0,
                e.data.anchor.unwrap_or(center),
            ) * e.prefix
                * point
        } else {
            point
        }
    }
}

/// 标准缓动曲线（`easingType` 1..29），全部在 `f64` 里算。
///
/// 不能用判定线那套 `RPE_TWEEN_MAP` 表：那套的指数端点与 Back / Elastic 的 InOut 参数都不一样，
/// 换过来会让噪域几何和导出器画出来的对不上。
fn curve(id: u8, p: f64) -> f64 {
    use std::f64::consts::PI;
    // (族, 方向)：方向 0 = In、1 = Out、2 = InOut。
    let (family, direction) = match id {
        1 => return p,
        2 => (1, 1),
        3 => (1, 0),
        4 => (2, 1),
        5 => (2, 0),
        6 => (1, 2),
        7 => (2, 2),
        8 => (3, 1),
        9 => (3, 0),
        10 => (4, 1),
        11 => (4, 0),
        12 => (3, 2),
        13 => (4, 2),
        14 => (5, 1),
        15 => (5, 0),
        16 => (6, 1),
        17 => (6, 0),
        18 => (7, 1),
        19 => (7, 0),
        20 => (8, 1),
        21 => (8, 0),
        22 => (7, 2),
        23 => (8, 2),
        24 => (9, 1),
        25 => (9, 0),
        26 => (10, 1),
        27 => (10, 0),
        28 => (10, 2),
        29 => (9, 2),
        _ => return p,
    };
    // Bounce 的四个落地段（位移 / 抬升）。
    let bounce_out = |x: f64| {
        let (shift, offset) = if x < 4. / 11. {
            (0., 0.)
        } else if x < 8. / 11. {
            (6. / 11., 0.75)
        } else if x < 10. / 11. {
            (9. / 11., 0.9375)
        } else {
            (21. / 22., 0.984375)
        };
        121. / 16. * (x - shift).powi(2) + offset
    };
    let inside = |x: f64| match family {
        1 => 1. - (x * PI / 2.).cos(),
        2..=5 => x.powi(family),
        6 => {
            if x == 0. {
                0.
            } else {
                2_f64.powf(10. * (x - 1.))
            }
        }
        7 => 1. - (1. - x * x).abs().sqrt(),
        8 => x * x * ((1.70158 + 1.) * x - 1.70158),
        9 => {
            if x == 0. || x == 1. {
                x
            } else {
                -2_f64.powf(10. * x - 10.) * ((10. * x - 10.75) * 2. * PI / 3.).sin()
            }
        }
        10 => 1. - bounce_out(1. - x),
        _ => x,
    };
    match direction {
        0 => inside(p),
        1 => 1. - inside(1. - p),
        // Back / Elastic 的 InOut 不能靠 `1 - inside(1 - p)` 拼，各有自己的分段参数。
        _ if family == 8 => {
            let k = 1.70158 * 1.525;
            if p < 0.5 {
                let x = 2. * p;
                x * x * ((k + 1.) * x - k) / 2.
            } else {
                let x = 2. * p - 2.;
                (x * x * ((k + 1.) * x + k) + 2.) / 2.
            }
        }
        _ if family == 9 => {
            if p == 0. || p == 1. {
                p
            } else {
                let wave = ((20. * p - 11.125) * 2. * PI / 4.5).sin() / 2.;
                if p < 0.5 {
                    -2_f64.powf(20. * p - 10.) * wave
                } else {
                    2_f64.powf(10. - 20. * p) * wave + 1.
                }
            }
        }
        _ => {
            if p < 0.5 {
                inside(2. * p) / 2.
            } else {
                1. - inside(2. - 2. * p) / 2.
            }
        }
    }
}

/// 解析并校验好的一条 rpe-next 噪域。
pub struct NextArea {
    /// 矩形中心（画布单位）。
    center: Position,
    /// 矩形半宽半高（画布单位，忽略符号）。
    half: Position,
    /// `appearTime` / `disappearTime` 换算成秒后的可见窗口（左闭右开）。
    appear: f64,
    disappear: f64,
    /// 生效区间 `(start, end, readyFlash 秒)`，已按 start 排序、同起点合并、并裁到可见窗口内。
    ///
    /// 含零长度区间：它们不会让噪域生效，只用来放 ready 闪烁。
    intervals: Vec<(f64, f64, f64)>,
    /// 真正会生效的区间 `(start, end)`，即 [`Self::intervals`] 里长度非零的那些。
    ///
    /// 判「此刻是否生效」只看这里：零长度区间若插在别的区间中间，不能把那一整段判成不生效。
    activations: Vec<(f64, f64)>,
    /// 减算块标记（见 `AreaData::is_invert`）。
    invert: bool,
    /// 横移、纵移、旋转、横缩放、纵缩放。
    tracks: [Track; 5],
    /// 这块噪域的颜色（`None` = 原生红），见 [`super::RawBlockArea::color`]。
    color: Option<[f32; 3]>,
    /// 谱面里的 `layerId` 原值，解析时先留着，由 [`assign_layers`] 折算成层号。
    layer_id: Option<String>,
    /// 层号（`noiseAreaLayers` 的下标）；没归层时是 0。
    layer: usize,
}

/// 某一时刻解算出来的结果。
struct Sample {
    zone: Zone,
    /// 1 = ready（紧接着的生效区间开始前那段闪烁窗口），2 = active（计入遮挡）。
    state: u8,
    /// 这块噪域所在的层，遮挡判定按层各自合成。
    layer: usize,
}

impl NextArea {
    pub(crate) fn layer(&self) -> usize { self.layer }

    fn from_value(value: &Value, tempo: &Tempo) -> Result<Self> {
        let data: AreaData = serde_json::from_value(value.clone())?;
        Self::new(data, tempo)
    }

    fn new(data: AreaData, tempo: &Tempo) -> Result<Self> {
        let center = Position {
            x: (data.bottom_left.x + data.top_right.x) / 2.,
            y: (data.bottom_left.y + data.top_right.y) / 2.,
        };
        // 上右角可能给到左下角的另一侧，取绝对值当半尺寸。
        let half = Position {
            x: (data.top_right.x - data.bottom_left.x).abs() / 2.,
            y: (data.top_right.y - data.bottom_left.y).abs() / 2.,
        };
        ensure!([center.x, center.y, half.x, half.y].iter().all(|v| v.is_finite()), "invalid rectangle");
        let appear = tempo.time(data.appear_time)?;
        let disappear = tempo.time(data.disappear_time)?;
        ensure!(appear <= disappear, "appearTime is after disappearTime");
        let mut raw_intervals = Vec::new();
        for i in data.active_intervals {
            let start = tempo.time(i.start_time)?;
            let end = tempo.time(i.end_time)?;
            ensure!(start <= end, "invalid active interval");
            // 零长度区间不激活这块噪域，但它的 `readyFlash` 仍然要放出来（编辑器里常拿它
            // 当「这一刻闪一下」用），所以照样留着。
            let (start, end) = (start.max(appear), end.min(disappear));
            if start > end {
                continue;
            }
            raw_intervals.push((start, end, i.ready_flash.seconds()));
        }
        raw_intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
        // 同起点的区间并成一条：后一条覆盖前一条的尾巴，ready 闪烁取长的那个。
        let mut intervals: Vec<(f64, f64, f64)> = Vec::with_capacity(raw_intervals.len());
        for (start, end, ready) in raw_intervals {
            match intervals.last_mut() {
                Some(last) if (last.0 - start).abs() <= EPS => {
                    last.1 = last.1.max(end);
                    last.2 = last.2.max(ready);
                }
                _ => intervals.push((start, end, ready)),
            }
        }
        // 只有「真的会让噪域生效」的区间之间不允许重叠；零长度区间只是闪烁锚点，
        // 它与别的区间重合是正常的。
        let mut previous_end = f64::NEG_INFINITY;
        for &(start, end, _) in intervals.iter().filter(|(start, end, _)| start < end) {
            ensure!(start >= previous_end - EPS, "overlapping active intervals");
            previous_end = previous_end.max(end);
        }
        let activations = intervals
            .iter()
            .filter(|(start, end, _)| start < end)
            .map(|&(start, end, _)| (start, end))
            .collect();
        let track = |events, axis, fallback, name: &str| {
            Track::new(events, axis, fallback, center, tempo).with_context(|| name.to_owned())
        };
        Ok(Self {
            center,
            half,
            appear,
            disappear,
            intervals,
            activations,
            invert: data.is_invert,
            tracks: [
                track(data.move_x_events, Axis::Move, center.x, "moveXEvents")?,
                track(data.move_y_events, Axis::Move, center.y, "moveYEvents")?,
                track(data.rotate_events, Axis::Rotate, 0., "rotateEvents")?,
                track(data.scale_x_events, Axis::X, 1., "scaleXEvents")?,
                track(data.scale_y_events, Axis::Y, 1., "scaleYEvents")?,
            ],
            color: data.color,
            layer_id: data.layer_id,
            layer: 0,
        })
    }

    /// 解算 `time` 时刻的矩形；不在可见窗口内（或退化成零面积）返回 `None`。
    fn sample(&self, time: f64, aspect: f32) -> Option<Sample> {
        if time + EPS < self.appear || time + EPS >= self.disappear {
            return None;
        }
        let n = self.activations.partition_point(|i| i.0 <= time + EPS);
        let active = n != 0 && time + EPS < self.activations[n - 1].1;
        // ready 看的是「下一个还没开始的区间」，含零长度的那种。
        let next = self.intervals.get(self.intervals.partition_point(|i| i.0 <= time + EPS));
        let ready = !active && next.is_some_and(|&(a, _, r)| r > 0. && time + EPS >= a - r);
        // ready 期闪三次：`(1 + cos(φ·6π)) / 2`，φ 是 ready 窗口里的进度。
        let ready_mix = match (ready, next) {
            (true, Some(&(start, _, ready_for))) if ready_for > 0. => {
                let phase = ((time + EPS - (start - ready_for)) / ready_for).clamp(0., 1.);
                ((1. + (phase * 6. * std::f64::consts::PI).cos()) / 2.) as f32
            }
            _ => 1.,
        };
        let values = [
            self.tracks[0].sample(time),
            self.tracks[1].sample(time),
            self.tracks[2].sample(time),
            self.tracks[3].sample(time),
            self.tracks[4].sample(time),
        ];
        // 变换顺序：先绕锚点缩放、旋转，最后才整体平移到采样出来的位置。
        let mut p = nalgebra::Vector3::new(self.center.x, self.center.y, 1.);
        for i in [3, 4, 2] {
            p = self.tracks[i].transform(p, values[i], self.center);
        }
        p.x += values[0].0 - self.center.x;
        p.y += values[1].0 - self.center.y;
        // 缩放后的半尺寸仍在画布单位里，先判零面积再换算到 chart 空间。
        let half_x = (self.half.x * values[3].0).abs();
        let half_y = (self.half.y * values[4].0).abs();
        if half_x == 0. || half_y == 0. {
            return None;
        }
        // `aspect` 折进纵向：见模块文档。
        let k = 1.5 / aspect as f64;
        let zone = Zone {
            center: Vector::new((p.x * UNIT) as f32, (p.y * UNIT * k) as f32),
            half: Vector::new((half_x * UNIT) as f32, (half_y * UNIT * k) as f32),
            angle: -(values[2].0.to_radians() as f32),
            invert: self.invert,
            active,
            ready,
            ready_mix,
            // 没有 `enableTime`，「没生效」就是「没在生效区间里」。
            before_enable: !active,
            opacity: 1.,
            // 不参与「简化噪域文字」编号。
            index: usize::MAX,
            judge_cover: 0,
            // 谱面里给了颜色就跟原生噪域一样走彩色材质（按它的色相旋转原版配色）。
            color: self.color,
            // rpe-next 格式没有逐块材质，沿用全局配置。
            material: None,
        };
        Some(Sample { zone, state: if active { 2 } else if ready { 1 } else { 0 }, layer: self.layer })
    }
}

/// 这个条目是不是 rpe-next 噪域（`bottomLeft` / `topRight` 是它的独有字段）。
pub fn is_next_block_area(value: &Value) -> bool {
    value.get("bottomLeft").is_some() || value.get("topRight").is_some()
}

/// 这个条目是不是原生百分比噪域（`bottomLeftPercentage` / `topRightPercentage`）。
pub fn is_native_block_area(value: &Value) -> bool {
    value.get("bottomLeftPercentage").is_some() || value.get("topRightPercentage").is_some()
}

/// 逐条解析 `blockAreaList` 里的 rpe-next 条目，不是 next 形状的跳过。
///
/// 容错口径与原生 [`super::parse_block_areas`] 一致：单条坏数据只丢这一条。
pub fn parse_next(list: &[Value], tempo: &Tempo) -> Vec<NextArea> {
    list.iter()
        .enumerate()
        .filter(|(_, value)| is_next_block_area(value) && !is_native_block_area(value))
        .filter_map(|(index, value)| match NextArea::from_value(value, tempo) {
            Ok(area) => Some(area),
            Err(error) => {
                warn!("blockAreaList[{index}]: {error:#}");
                None
            }
        })
        .collect()
}

/// 把解析好的噪域按 `layerId` 归到 [`NoiseLayers`] 的层号上。
///
/// 未知层归入第一层（谱面里删掉了一层、噪域还指着它时不该整块消失），最后按层号稳定排序：
/// 同层内保持谱面顺序，层与层之间按 `noiseAreaLayers` 的顺序 —— 也就是绘制顺序。
pub fn assign_layers(areas: &mut [NextArea], layers: &NoiseLayers) {
    let mut missing: Vec<String> = Vec::new();
    for area in areas.iter_mut() {
        let id = area.layer_id.as_deref().unwrap_or(DEFAULT_LAYER_ID);
        match layers.index(id) {
            Some(index) => area.layer = index,
            None => {
                if !missing.iter().any(|known| known == id) {
                    missing.push(id.to_owned());
                }
                area.layer = 0;
            }
        }
    }
    for id in missing {
        warn!("blockAreaList: 噪域引用了不存在的层 {id:?}，已归入第一层");
    }
    areas.sort_by_key(|area| area.layer);
}

/// `time` 时刻所有可见噪域解算出来的 [`Zone`]，直接交给原生渲染那一趟一起画。
///
/// 顺序就是 [`NextArea`] 的顺序：`assign_layers` 已经按层排好，所以层叠关系与谱面一致。
pub fn zones(areas: &[NextArea], time: f64, aspect: f32) -> Vec<Zone> {
    areas.iter().filter_map(|area| area.sample(time, aspect)).map(|sample| sample.zone).collect()
}

/// 点是否落在矩形内（`inset` 是 chart 空间的内缩，负值可以当外扩）。
///
/// 几何与掩码栅格化保持一致：`Rotation2::new(-angle) * (p - center)` 之后比半宽半高。
/// 减算块（`invert`）反过来向外扩，与原生噪域同一套语义。
fn contains(zone: &Zone, p: Vector, inset: f32) -> bool {
    let (s, c) = zone.angle.sin_cos();
    let d = p - zone.center;
    let local = Vector::new(c * d.x + s * d.y, -s * d.x + c * d.y);
    let sign = if zone.invert { 1. } else { -1. };
    let ix = inset.min(zone.half.x * 0.5);
    let iy = inset.min(zone.half.y * 0.5);
    local.x.abs() <= zone.half.x + sign * ix && local.y.abs() <= zone.half.y + sign * iy
}

/// 触摸点是否被 rpe-next 噪域挡住。
///
/// 按层各自合成：层内「有普通块」与「反转次数」按奇偶相消，层与层之间取或 —— 每层是一张
/// 独立的噪域图，两层的减算块不该跨层抵消。
///
/// `single_inversion` 对应谱面的 `noiseAreaOptions.ignoreTripleInversion` 与 v230 起的
/// 层模型（见 `parse::rpe`）：为真时只有**恰好一次**反转才算减掉覆盖，三次反转不再翻回去。
///
/// 只统计 `active` 的块；要求零内缩与外扩内缩两次都成立，这样贴着边缘的手指不会漏过去。
pub fn blocked(areas: &[NextArea], point: Vector, time: f64, aspect: f32, single_inversion: bool) -> bool {
    let samples: Vec<_> = areas.iter().filter_map(|area| area.sample(time, aspect)).collect();
    let mut layers: Vec<usize> = samples.iter().map(|sample| sample.layer).collect();
    layers.sort_unstable();
    layers.dedup();
    let coverage = |layer: usize, inset: f32| {
        let (mut normal, mut inversions) = (false, 0u32);
        for sample in samples.iter().filter(|sample| sample.state == 2 && sample.layer == layer) {
            if contains(&sample.zone, point, inset) {
                if sample.zone.invert {
                    inversions += 1;
                } else {
                    normal = true;
                }
            }
        }
        normal ^ if single_inversion { inversions == 1 } else { inversions % 2 == 1 }
    };
    layers.into_iter().any(|layer| coverage(layer, 0.) && coverage(layer, touch_inset_world(aspect)))
}
