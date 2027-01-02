//! 配置里的颜色：写得出的地方一律是 `#rrggbb`，读得回来的既认色号也认 `[r, g, b]` 数组。
//!
//! `RenderConfig` 的字段在内存里仍是 `[f32; 3]`（0~1），只有序列化时才换成文本 ——
//! 这样 `presets.toml` / `config.toml` / `tasks.json` 里看到的是能直接抄进输入框的色号，
//! 而早先写成三个浮点的旧文件也照样读得回来。反序列化只影响读，不会把数组再写出去。

use serde::de::{self, Unexpected};
use serde::{Deserialize, Deserializer, Serializer};

/// 0~1 的三分量 → `#RRGGBB`（大写，与界面上的输入框同一种写法）。
///
/// 按 8 位色深取整，用的是 [`crate::common::color8`] 的同一套口径（默认值写成十进制
/// `0.9` 时 f32 是 0.89999998，乘 255 得 229.49999，不补那一点就会取成 229）。
pub fn to_hex(rgb: &[f32; 3]) -> String {
    let mut out = String::with_capacity(7);
    out.push('#');
    for it in rgb {
        let byte = crate::common::color8((*it as f64).clamp(0., 1.)).clamp(0, 255) as u8;
        out.push_str(&format!("{byte:02X}"));
    }
    out
}

/// `#RRGGBB`（`#` 可省、大小写都认）→ 0~1 的三分量。认不出来返回 `None`。
pub fn from_hex(text: &str) -> Option<[f32; 3]> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 || !digits.chars().all(|it| it.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some([
        ((value >> 16) & 0xff) as f32 / 255.,
        ((value >> 8) & 0xff) as f32 / 255.,
        (value & 0xff) as f32 / 255.,
    ])
}

/// 文件里能出现的两种写法。
#[derive(Deserialize)]
#[serde(untagged)]
enum Repr {
    Hex(String),
    Rgb([f32; 3]),
}

impl Repr {
    fn into_rgb<E: de::Error>(self) -> Result<[f32; 3], E> {
        match self {
            Repr::Hex(text) => from_hex(&text)
                .ok_or_else(|| E::invalid_value(Unexpected::Str(&text), &"`#RRGGBB` 或三个 0~1 的数")),
            Repr::Rgb(rgb) => Ok(rgb),
        }
    }
}

pub fn serialize<S: Serializer>(rgb: &[f32; 3], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&to_hex(rgb))
}

pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[f32; 3], D::Error> {
    Repr::deserialize(deserializer)?.into_rgb()
}

/// `Option<[f32; 3]>` 的那一份，配合 `#[serde(with = "crate::color_hex::option")]`。
///
/// `None`（比如「纯色背景」没填）写 `null` / 不写这一行，读回来还是 `None`。
pub mod option {
    use super::*;

    pub fn serialize<S: Serializer>(rgb: &Option<[f32; 3]>, serializer: S) -> Result<S::Ok, S::Error> {
        match rgb {
            Some(rgb) => serializer.serialize_some(&to_hex(rgb)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<[f32; 3]>, D::Error> {
        match Option::<Repr>::deserialize(deserializer)? {
            Some(repr) => Ok(Some(repr.into_rgb()?)),
            None => Ok(None),
        }
    }
}
