//! Android（Tauri 2 mobile）入口。
//!
//! 这里刻意保持极薄：界面是 Vue 3 + Vuetify 的 WebView，引擎、导出队列、MediaCodec、
//! SAF 存储与 CLI 服务全部沿用 `android/app/src/main/java/com/daogemm/dpr/` 下已有的 Kotlin 实现，
//! 由 `DprBridgePlugin` 统一通过 `plugin:dprbridge|call` 暴露给前端。

use tauri::{
    plugin::{Builder, TauriPlugin},
    Runtime,
};

/// `dprbridge` 移动插件：把 Kotlin 侧的 `DprBridgePlugin` 注册进 Tauri。
fn bridge_plugin<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("dprbridge")
        .setup(|_app, api| {
            api.register_android_plugin("app.DPRecorder.Next", "DprBridgePlugin")?;
            Ok(())
        })
        .build()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(bridge_plugin())
        .run(tauri::generate_context!())
        .expect("error while running DPRecorder on Android");
}
