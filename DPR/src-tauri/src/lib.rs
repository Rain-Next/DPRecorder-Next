//! DPRecorder 的 Rust 入口。
//!
//! - 桌面端（Windows / macOS / Linux）：沿用原来的 Tauri 2 桌面壳，实现全部代码在 `desktop.rs`；
//! - Android：走 Tauri 2 mobile，Rust 侧只负责注册 `dprbridge` 移动插件，业务能力全部由
//!   Kotlin 侧现有引擎宿主 / 导出队列 / 存储 / CLI 服务通过 JNI + Tauri 插件桥接提供；
//! - iOS：不再构建 Tauri iOS 壳（`desktop.rs` 用 `current_exe()` 起子进程做预览/导出，
//!   在 iOS 沙盒不可用）。iOS 产物请用仓库根的 `DPRecorder.xcodeproj`（DPS Metal 工程）。

#[cfg(not(any(target_os = "android", target_os = "ios")))]
include!("desktop.rs");

#[cfg(target_os = "ios")]
compile_error!(
    "DPRecorder-Next 的 iOS 产物改由 DPRecorder.xcodeproj（DPS Metal 原生工程，见 .github/workflows/ios.yml）构建；Tauri iOS 壳依赖 current_exe() 子进程，在 iOS 沙盒内不可用，已停用。"
);

#[cfg(target_os = "android")]
mod android;

#[cfg(target_os = "android")]
pub use android::run;
