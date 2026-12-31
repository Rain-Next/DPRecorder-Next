//! DPRecorder 的 Rust 入口。
//!
//! - 桌面端（Windows / macOS / Linux）：沿用原来的 Tauri 2 桌面壳，实现全部代码在 `desktop.rs`；
//! - Android：走 Tauri 2 mobile，Rust 侧只负责注册 `dprbridge` 移动插件，业务能力全部由
//!   Kotlin 侧现有引擎宿主 / 导出队列 / 存储 / CLI 服务通过 JNI + Tauri 插件桥接提供。

#[cfg(not(target_os = "android"))]
include!("desktop.rs");

#[cfg(target_os = "android")]
mod android;

#[cfg(target_os = "android")]
pub use android::run;
