//! 旧版 UI 的 Perfect / Good 命中序列特效。
//!
//! 两张贴图都是 6×7 的帧图集（共 42 帧），按 60fps 播放；每次命中在命中点放一枚，
//! 朝向固定为屏幕方向，相邻两次命中的图案交替翻转 180°。

use macroquad::prelude::*;

const ATLAS_COLS: usize = 6;
const ATLAS_ROWS: usize = 7;
const FRAME_COUNT: usize = ATLAS_COLS * ATLAS_ROWS;
const FRAME_TIME: f32 = 1. / 60.;
/// 612 像素画布在 1080p 下的世界单位数：612 / 1080 * 2。
const HIT_SIZE: f32 = 2. * 612. / 1080.;
/// 贴图自身的局部偏移（贴图像素），随特效缩放与翻转一起变换。
const HIT_TEXTURE_OFFSET: Vec2 = Vec2::new(9., 1.6);

struct ActiveHit {
    perfect: bool,
    pos: Vec2,
    rotation: f32,
    age: f32,
    alpha: f32,
}

pub struct OldHitFx {
    perfect: Option<Texture2D>,
    good: Option<Texture2D>,
    active: Vec<ActiveHit>,
    flip: bool,
}

impl OldHitFx {
    pub fn new(perfect: Option<Texture2D>, good: Option<Texture2D>) -> Self {
        Self {
            perfect,
            good,
            active: Vec::new(),
            flip: false,
        }
    }

    /// 生成一次命中特效；`alpha` 是「打击特效不透明度」。
    pub fn emit(&mut self, perfect: bool, pos: Vec2, alpha: f32) {
        let rotation = if self.flip { std::f32::consts::PI } else { 0. };
        self.flip = !self.flip;
        self.active.push(ActiveHit {
            perfect,
            pos,
            rotation,
            age: 0.,
            alpha: alpha.clamp(0., 1.),
        });
    }

    /// 推进并画出当前所有命中特效。`dt` 用真实时间，暂停时也会照常播完。
    pub fn draw(&mut self, dt: f32, scale: f32) {
        for hit in &mut self.active {
            hit.age += dt;
        }
        self.active.retain(|hit| hit.age < FRAME_TIME * FRAME_COUNT as f32);

        let size = HIT_SIZE * scale.max(0.);
        for hit in &self.active {
            let texture = if hit.perfect { &self.perfect } else { &self.good };
            let Some(texture) = texture.as_ref() else {
                continue;
            };
            let frame = ((hit.age / FRAME_TIME) as usize).min(FRAME_COUNT - 1);
            let frame_w = texture.width() / ATLAS_COLS as f32;
            let frame_h = texture.height() / ATLAS_ROWS as f32;
            let source = Rect::new(
                (frame % ATLAS_COLS) as f32 * frame_w,
                (frame / ATLAS_COLS) as f32 * frame_h,
                frame_w,
                frame_h,
            );
            let px = size / 612.;
            let local = HIT_TEXTURE_OFFSET * px;
            let off = vec2(
                local.x * hit.rotation.cos() - local.y * hit.rotation.sin(),
                local.x * hit.rotation.sin() + local.y * hit.rotation.cos(),
            );
            draw_texture_ex(
                *texture,
                hit.pos.x + off.x - size / 2.,
                hit.pos.y + off.y - size / 2.,
                Color::new(1., 1., 1., hit.alpha),
                DrawTextureParams {
                    dest_size: Some(vec2(size, size)),
                    source: Some(source),
                    rotation: hit.rotation,
                    ..Default::default()
                },
            );
        }
    }
}
