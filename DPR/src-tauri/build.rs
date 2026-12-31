fn main() {
    // Android 由 Tauri mobile 构建：没有桌面 FFmpeg 静态库，也不链接桌面专属的 z。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        let lib_path = format!(
            "{}/static-lib/{}",
            std::env::var("CARGO_MANIFEST_DIR").unwrap(),
            std::env::var("TARGET").unwrap()
        );
        println!("cargo:rustc-link-search={lib_path}");
        println!("cargo:rustc-link-lib=z");
        println!("cargo:rerun-if-changed={lib_path}");

        // 渲染入口是一大串 async fn（`render_main` 等），debug 构建的状态机很大；
        // Windows 默认主线程栈只有 1 MB，轮询时会把栈顶爆掉（0xC00000FD / has overflowed its stack）。
        // 把主线程栈预留放大到 16 MB，其它进程不受影响。
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            println!("cargo:rustc-link-arg-bins=/STACK:16777216");
        }
    } else {
        println!("cargo:rerun-if-changed=tauri.conf.json");
    }

    // `dprbridge` 是定义在 app crate 里的移动插件（不是独立 plugin crate）。
    // 必须在这里声明为 inlined plugin 并生成 allow-call 权限，否则 Tauri v2 的 ACL
    // 会在运行时以 `Command plugin:dprbridge|call not allowed by ACL` 拒绝所有桥接调用。
    let attributes = tauri_build::Attributes::new().plugin(
        "dprbridge",
        tauri_build::InlinedPlugin::new()
            .commands(&["call"])
            .default_permission(tauri_build::DefaultPermissionRule::AllowAllCommands),
    );
    tauri_build::try_build(attributes).expect("failed to run tauri-build");
}
