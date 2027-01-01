# AGENT.md —— 给 AI 编码代理与贡献者的仓库指南

> 动手前先读本文。若与用户当前指令冲突，以用户指令为准。
> 本仓库大量代码由 AI 生成：**模型输出可能有错**，一切以代码与实测为准（声明见 [`NOTICE.md`](../NOTICE.md) 第 1 节）。

## 1. 项目概览

**DPRecorder-Next** 是 [DaogeMM/DPRecorder](https://github.com/DaogeMM/DPRecorder) 的 fork 与扩展分支，也是 **Phigros / RPE 谱面渲染器**。仓库位于 [Rain-Next/DPRecorder-Next](https://github.com/Rain-Next/DPRecorder-Next)，由 [Rain-Next](https://github.com/Rain-Next) 维护；桌面端跟随上游同步，本仓库新增 Android、iOS / iPadOS、网上渲染（链接分享 + LocalSend）、集群渲染与多平台打包。应用 ID `app.DPRecorder.Next`，当前版本 `1.4.7-android`（桌面端按平台显示为 `1.4.7-windows` / `1.4.7-macos` / `1.4.7-linux-<包格式>`，见 `DPR/src-tauri/src/common.rs::platform_version`）。

分四块：

- **DPS**（`DPS/`）：Rust 引擎与播放器 —— 谱面解析、判定、渲染（Vulkan / Metal）；
- **DPR**（`DPR/`）：Tauri 2 + Vue 3 + Vuetify，桌面端与 Android 共用前端；
  - `DPR/src/` 桌面界面（Render / Editor / Extender 三部分），`DPR/src/android/` Android 移动界面，`DPR/share/` 浏览器分享页（`build:share` → `dist-share`）；
  - `DPR/src-tauri/` Rust 壳（crate `dpr`，`netrender.rs`、`cluster.rs`、`render/`、`dpe/` 等）；`DPR/src-tauri/gen/android/` 为 Android Tauri 宿主工程（`MainActivity` / `PlayActivity` / `DprBridge` / `DprBridgePlugin`）；
- **Android Kotlin 后端**（`android/` + `DPS/dps-android/`）：JNI 宿主、导出队列、MediaCodec 编码、音频混音、SAF / 存储、CLI、网络（LocalSend 发送端、分享服务、集群 worker）、编辑器导出；旧 Compose 界面已删除；
- **iOS / iPadOS**：`ios.yml` 用 `xcodebuild` 构建独立 Xcode 工程 `DPRecorder.xcodeproj`（参考 Phira-Pro，构建 `dps-main` 的 DPS 游玩 / 预览，wgpu + Metal）；旧 Tauri iOS 壳已停用（其 `desktop.rs` 依赖 `current_exe()` 子进程，在沙盒内不可用）。

## 2. 仓库地图

| 路径 | 作用 |
| --- | --- |
| `DPS/dps/` | 引擎核心库（`dps`）：解析、判定、渲染、`core/audio.rs`（symphonia）、`core/video.rs`（`VideoSource`）、`core/video_android.rs`（MediaCodec）、`rizline/`、`scene/game.rs`、`chart_probe.rs`（严格校验）、`core/block_area/`（噪域） |
| `DPS/dps-android/` | Android 宿主 crate（`dps-android`，编出 `libdps_engine.so`）：`src/lib.rs`（JNI）、`src/engine.rs`（主循环 / `HostRoot`）、`src/export.rs`、`src/dpe/` |
| `DPS/dps-ui/`、`DPS/dps-main/` | 引擎自带 UI（macroquad，iOS 独立工程用）与瘦入口可执行文件 `DPRecorder-Next`（桌面 command 模式与 iOS 游玩） |
| `DPS/prpr-avc/`、`DPS/prpr-pbc/` | 桌面音视频编解码（FFmpeg 静态库）、谱面格式转换 CLI |
| `DPS/vendor/` | `prpr-macroquad` / `prpr-miniquad` / `sasa` fork 源码，由根 `Cargo.toml` 的 `[patch]` 引入；`prpr-miniquad/src/graphics_vk/` 是 wgpu 后端（Vulkan / Metal），`native/ios.rs`、`native/android.rs` 为平台原生层 |
| `DPR/src/` | 桌面前端（Vue 3 + Vuetify + Vuetify 路由）：`RenderView` / `BatchView` / `TasksView` / `NetRenderView` / `ClusterView` / `ExtendView` / `SettingsView` / 编辑器各页；`locales/` 多语言；`design/` 与 `assets/main.css` 样式 |
| `DPR/src/android/` | Android 移动界面（`AndroidApp.vue`、`pages/`、`components/`、`bridge.ts`、`store.ts`、`types.ts`、`devtools.ts`） |
| `DPR/src/mobile/bridge.ts`、`DPR/src/pick.ts` | 前端到原生桥接的命令映射（桌面 invoke / Android 走 `plugin:dprbridge\|call`） |
| `DPR/src-tauri/src/` | `desktop.rs`（桌面入口与命令注册）、`android.rs`（Android 壳）、`netrender.rs`（网上渲染，端口 1016）、`cluster.rs`（集群渲染，端口 1017）、`render/`、`dpe/`、`diagnose.rs`、`common.rs` |
| `DPR/src-tauri/gen/android/` | Tauri Android 宿主工程：`app/src/main/java/app/DPRecorder/Next/`（`MainActivity` / `PlayActivity` / `DprBridge` / `DprBridgePlugin`）、`app/build.gradle.kts`（`syncEngineAssets` / `syncShareAssets`）、`app/tauri.properties` |
| `android/app/src/main/java/app/DPRecorder/Next/` | Kotlin 后端：`storage/DprStorage.kt`（`DprPaths` / `StorageGate`）、`engine/`（`EngineHost` / `ExportQueue` / `NativeEngine` / `VideoEncoder` / `AudioMuxMedia` / `CliBridge`）、`chart/ChartRepository.kt`、`net/`（`NetRenderClient` / `ShareServer` / `ClusterWorker`）、`settings/`（`RenderConfigData` / `GameSettings`）、`i18n/`、`editor/` |
| `android/app/build.gradle.kts` | Kotlin 后端模块配置：`versionName` / `versionCode`、`minSdk 26`、`targetSdk 28`、三 ABI（`arm64-v8a` / `armeabi-v7a` / `x86`）、`noCompress`、`syncEngineAssets` |
| `assets/` | 运行资源**唯一真源**（桌面直接读；Android 由 Gradle 平铺进 APK；iOS 以 folder reference 打进 `.app`） |
| `command/` | 桌面 command 说明 + Android `dpr` 脚本、`build.sh`、`install.sh`、`magisk/`；`command/dpr` 与桌面 `DPR/src-tauri/src/desktop.rs` 的参数语义保持一致 |
| `DPRecorder.xcodeproj/`、`DPRecorder.app/Info.plist`、`xcode/` | 独立 iOS / iPadOS 工程（wgpu + Metal，CAMetalLayer + CADisplayLink，DPS 游玩 / 预览）；`xcode/LocalSigning.xcconfig` 不入库 |
| `docs/` | 本文件、`docs/rpen-rendering.md`（RPEN 噪域 / 渲染改动表） |
| `.github/workflows/` | `debug.yml`（推 main / 手动，调用各平台 reusable workflow）、`release.yml`（tag / 手动，汇总并发布 Release）、`android.yml` / `linux.yml` / `macos.yml` / `windows.yml` / `ios.yml`（均带 `workflow_call` + `profile: debug\|release`） |
| `LICENSES/` | 第三方许可证原文（Apache-2.0 / MIT-ch-rzl-rust / MPL-2.0） |

## 3. 必须守住的约束

1. **许可证**：整体 GPL-3.0-only。只并入与 GPL-3.0 兼容的代码 / 素材；新增或改动第三方代码时，同步更新 `NOTICE.md` 与 `LICENSES/`（保留原版权声明）。
2. **AI 生成声明**：`NOTICE.md` 第 1 节与 `README.md` 的警告块必须保留并保持准确。
3. **不入库**：`target/`、`android/.gradle/`、`android/build/`、`android/app/build/`、`android/local.properties`、`android/app/src/main/jniLibs/`、Android 生成到 APK 的 `assets/*`、`DPR/dist*/`、`node_modules/`、`xcode/LocalSigning.xcconfig`、`DPR/src-tauri/gen/apple`（Tauri iOS 生成物，按 `.gitignore` 规则）、`*.ipa`、密钥 / keystore、日志——均已由 `.gitignore` 排除，不要强制添加。
4. **资源只改根 `assets/`**：Android 的 `assets/` 由 Gradle 任务 `syncEngineAssets`（`Sync`）从根 `assets/` **平铺**生成，改了会被覆盖。APK 里必须正好是 `assets/font.ttf` 这类顶层路径，**不要多套一层 `assets/assets/`**。新增资源类型时检查 `noCompress`（`ttf/otf/yml/yaml/json/toml/txt/frag/vert/glsl/bin`），否则 `AssetManager` 读不到压缩资源。
5. **不要再改依赖地址**：`2278535805/*` 的 4 个 git 依赖已失效，不要在 `Cargo.toml` / `Cargo.lock` 里把 URL 改成 `Mivik/*`（会导致同 crate 双源、编译期类型不匹配）。用 git 层 `url.<新>.insteadOf` 重写（CI 的 `GIT_CONFIG_COUNT`，见工作流），或走根 `Cargo.toml` 的 `[patch]` + `DPS/vendor/`。
6. **版本号同步**：根 `Cargo.toml` 的 `[workspace.package] version`（当前 `1.4.7-android`）、`DPR/src-tauri/gen/android/app/tauri.properties` 的 `tauri.android.versionName`、`android/app/build.gradle.kts` 的 `versionName` / `versionCode`（当前 `1.4.7-android` / `10601`）、`xcode/Version.xcconfig` 一起改；Release tag 用 `vX.Y.Z` 且与版本一致。桌面端显示的 `-windows` / `-linux-*` 后缀由 `platform_version()` 运行时拼出，不用改版本号。
7. **别弄坏其他平台**：Android 专属改动优先放 `android/`、`DPR/src-tauri/gen/android/` 或 `DPS/dps-android/`；必须在 `DPS/dps/` 动共享代码时用 `#[cfg(target_os = "android")]` 或 trait（如 `VideoSource`）隔离，并在 `android/README.md` 的差异表登记；动 `DPS/vendor/prpr-miniquad/src/graphics_vk/` 时同时考虑 Vulkan（Windows / Linux / Android）与 Metal（macOS / iOS）两端。
8. **文档与代码冲突时以代码和构建文件为准**（部分注释 / 文档有历史遗留）；顺手修文档，别照抄过时描述。
9. **WebView 界面约束**：界面已统一为 Tauri 2 + Vue 3 + Vuetify，不要再新增 Jetpack Compose 页面；Android 需要原生能力时在 `DprBridge.kt` 加命令，并在 `DPR/src/mobile/bridge.ts` 做映射。Vuetify 运行时主题变量依赖 WebView 注入的样式表，`DPR/src/assets/main.css` 里对关键不透明度变量做了静态兜底，别删。

## 4. 构建、检查与验证

### Android

依赖：**JDK 21**、Android SDK（`platforms;android-36`、`build-tools;36.x`）、NDK r29、Rust 目标 `aarch64-linux-android` / `armv7-linux-androideabi` / `i686-linux-android`、`cargo-ndk`、Node.js 22 + pnpm 11。

```bash
# 1) 前端依赖
pnpm --dir DPR install
# 2) 三 ABI 原生库（输出到 android/app/src/main/jniLibs/<abi>/，目录已被忽略）
for abi in arm64-v8a armeabi-v7a x86; do
  cargo ndk -t "$abi" -o android/app/src/main/jniLibs build -p dps-android --release
done
# 3) 从同一个 NDK sysroot 拷 libc++_shared.so 到各 ABI 目录（缺了一打开就闪退）
# 4) Tauri Android 打包（beforeBuildCommand 跑 build:android：type-check + build-only:android + build:share）
cd DPR
pnpm exec tauri android build --debug --apk --target aarch64 armv7 i686
# 产物：DPR/src-tauri/gen/android/app/build/outputs/apk/.../*.apk
```

本机脚本：`android/build-native.sh [release|dev]`（Windows 为 `build-native.ps1`）、`android/build-apk.sh [debug|release]`。Kotlin 后端可单独用 `android/gradlew :app:compileDebugKotlin` 做编译验证。

**首选验证方式**：提交后看 GitHub Actions `debug` 工作流（推 `main` 或手动 `Run workflow`）；它调用 `android.yml` 等平台 workflow。成功产物名 `DPRecorder-Next-<run_number>-triple-abi`（内含重命名后的 `.apk`）与 CLI zip。注意 `tauri.conf.json` 的 `bundle.resources` 引用了 `../dist-share`，Android 构建前必须先生成分享页（`pnpm build:android` 已包含 `build:share`），否则 `tauri-build` 会报 `resource path ../dist-share doesn't exist`。

### 桌面端

为保持可读性，README 只给摘要；完整步骤在这里。

需要 Windows 10/11 (x64)、macOS（Apple Silicon）或 Linux x86_64；Rust、Node.js 20.19+ / 22.12+、pnpm；Windows 另需 MSVC Build Tools 与 WebView2 Runtime，Linux 需 WebKitGTK 4.1 / GTK3 / ALSA 等开发包。首次构建按顺序：

1. **FFmpeg 静态库**（`prpr-avc` 链接用，仓库不带）：到 [prpr-avc-ffmpeg](https://github.com/TeamFlos/prpr-avc-ffmpeg/releases/latest) 下载对应 `<target>.tar.gz`（`x86_64-pc-windows-msvc` / `aarch64-apple-darwin` / `x86_64-unknown-linux-gnu`），把 `libav*.a` / `libsw*.a` 解压到 `DPS/prpr-avc/static-lib/<target>/`。Windows 该目录已带 `z.lib`（缺了会报 `LNK1181`）；换自编库可设 `PRPR_AVC_LIBS` 指向。注意新版静态库可能移除了 `swr_alloc_set_opts`（改名为 `swr_alloc_set_opts2`），遇到 `LNK2019` 需同步源码或固定旧版库。
2. **前端依赖**：`pnpm --dir DPR install`（一次即可）。
3. **网页版引擎**（编辑器预览用）：`powershell -NoProfile -ExecutionPolicy Bypass -File DPR\public\player\build.ps1`（Linux/macOS 用 `DPS/build_wasm.sh`）。需要 `rustup target add wasm32-unknown-unknown` 与 `cargo install wasm-bindgen-cli --version 0.2.129`（与 `Cargo.lock` 的 `wasm-bindgen` 一致）。

```powershell
cd <仓库根>
.\run_recorder.bat              # 开发模式启动记录器（等价于 DPR 里 cargo tauri dev）
.\run_simulator.bat             # 开发模式启动引擎独立界面（cargo run -p dps-main）
cd DPR && cargo tauri build     # 出安装包 → target/release/bundle/
```

- 只编 Rust 后端：`cargo build -p dpr` → `target/debug/DPRecorder-Next.exe`；无界面渲染 `DPRecorder-Next --render -i <谱面.pez|.json> -o <输出>`（另有 `--batch` / `--watch` / `--preview` / `--play` / `--tweakoffset` / `--json` / `--skip-existing` / `--version`）。macOS / Linux 为同名可执行文件，command 参数一致，详见 `command/README.md`（`DPRecorder-Next` 是图形界面本体，`--render` 等是同一可执行文件的 command 模式，不是独立 CLI 程序）。
- 改过前端要先构建（`pnpm --dir DPR build`）才会进二进制；`cargo build -p dpr` 默认是 dev 形态（加载 `devUrl`，配 `pnpm dev`），正式带前端需 `--features custom-protocol`（`cargo tauri build` 与 `build-before-tauri.mjs` 即如此）。
- 运行时目录跟随 exe（`assets/`、`config.toml`、`appendant/`、`output/`、`logs/` 都在 exe 旁），`target/` 位置不要随便挪；macOS 应用使用标准用户目录（`~/Library/Application Support/app.DPRecorder.Next`）。
- 打包：`--bundles nsis`（Windows 仅安装程序）、`--bundles deb,rpm,appimage,tar.gz`（Linux，Arch pacman 由 `linux.yml` 额外生成）、`--bundles app,dmg --target aarch64-apple-darwin`（macOS）。资源清单按平台拆在 `tauri.windows.conf.json` / `tauri.macos.conf.json` / `tauri.linux.conf.json`。
- 改到 `DPS/dps` 共享代码时应至少保证桌面侧可编译（`cargo check -p dps`），并按需 `cargo check -p dpr`。
- 运行时 FFmpeg：渲染成片需系统 `ffmpeg` 在 PATH 或放在程序目录旁（设置页自动下载仅 Windows 可用）。

### iOS / iPadOS

- **`ios.yml`**：在 macOS runner 上直接 `xcodebuild -project DPRecorder.xcodeproj -scheme DPRecorder`（关闭签名），把 `.app` 打成 `Payload/` 下的未签名 IPA。不要再把 `ios.yml` 改回 `tauri ios build`：Tauri iOS 壳复用桌面 `desktop.rs`，预览/导出依赖 `std::env::current_exe()` 子进程，在 iOS 沙盒内不可用；`DPR/src-tauri/src/lib.rs` 在 iOS 目标上会 `compile_error!` 防误出包。
- **独立 Xcode 工程**：`DPRecorder.xcodeproj` 的构建阶段执行 `cargo build -p dps-main --bin DPRecorder-Next --target aarch64-apple-ios`，把产物与根 `assets/` 拷进 `.app`；`Info.plist` 已含 `CADisableMinimumFrameDurationOnPhone`、`UIFileSharingEnabled`、后台音频。
- **iOS 原生层**：`DPS/vendor/prpr-miniquad/src/native/ios.rs` 使用 wgpu Metal 后端：`UIView` 由 `CAMetalLayer` 承载画面，`CADisplayLink` 在主线程驱动帧循环，`raw-window-handle` 提供 `UiKitWindowHandle`；屏幕/触摸坐标统一为物理像素（`dpi_scale = 1.0`、`high_dpi = true`），不要再乘一次 `UIScreen.scale`。`load_file` 相对 NSBundle `resourcePath` 拼接（支持 `assets/...` 子目录），`dps-ui` 启动时把 Documents 登记为 `appendant` 数据根并写 `Documents/logs`。进入后台先同步暂停 `Main`（停 BGM、冻结时间轴）再暂停 `CADisplayLink`，回前台先恢复显示链路再同步恢复 `Main`；`UIPasteboard` 剪贴板、120Hz 请求保持 Phira-Pro 的处理。本机若无 Xcode 不要臆造可编译结论，改动需交 CI 验证。

### 检查清单

- 仓库没有独立测试套件 / 测试工作流，以「编译通过 + 相关设备 / 桌面实测」为准；**用户要求时测试由用户本人完成**，助手只负责读码、改码、静态校验（JSON/YAML/XML、脚本语法）并说明验证步骤。
- 只改文档也要自查链接、版本号、文件名与实际仓库一致。

## 5. Android 端必须知道的运行时约束（踩坑记录）

详细版见 `android/README.md`，改代码前务必过一遍相关小节：

- **资源**：APK 内 `assets/` 必须是平铺的根 `assets/` 内容；`ttf/toml/frag/yml…` 必须在 `noCompress` 里，否则启动即「加载 font.ttf 失败」→ 主循环退出 → `miniquad` 调 `finish()` 把 Activity 一起关掉（表现为闪退）。分享页构建到 `DPR/dist-share` 后由 `syncShareAssets` 同步进 APK 的 `assets/share/`。
- **`libc++_shared.so`**：每个 ABI 都要带（`dps-android` 的 `DT_NEEDED`），缺了 `loadLibrary` 直接 `UnsatisfiedLinkError`。
- **Tokio 运行时**：`engine.rs::run()` 必须建 **multi-thread** 运行时并 `enter()`；引擎的 `ExternalFileSystem::load_file` 里是 `spawn_blocking`，没有运行时上下文会 panic，表现为进谱面一直转圈。
- **日志与 panic**：Android 上 `tracing` 无输出；用 `diag` 通道 / `diag!` 宏，panic 由 `NativeEngine.ensureLoaded()` 装的 hook 打到 logcat，查看：`adb logcat -s DPS`。`engine::run()` 里的错误分支要显式打日志，别静默 `?` 返回；资源包加载与 `GameScene` 创建失败会经 `HostRoot::on_result` 上报 `{"type":"error","message":...}`，不要再误报成 `exited`。
- **进程拆分（导出与游玩并行）**：主进程的引擎实例只负责离线导出（`ExportQueue`）；游玩 / 预览由 `PlayActivity` 在独立进程 `:play`（Manifest `android:process=":play"`）里再起一份引擎。每个进程只有一份 `dps_engine` 静态状态、GL 线程与 EGL 上下文：`QuadNative.initializeContext` / `activityOnCreate` 的 `ndk_context` 仅首次初始化，`DPS/vendor/prpr-miniquad/src/native/android.rs` 已改为可重复绑定（先 release 再 init）以支持 `:play` 进程内重进；不要把游玩装载搬回主进程（`engine.rs` 在导出中会拒绝 `Cmd::Load`），也不要在 `:play` 里做导出。
- **`:play` 的加载遮罩**：交互游玩走原版场景栈（`LoadingScene → GameScene → EndingScene`），引擎只会回报 `loading` / `loaded` / `loading_page`，**不会**回报离线导出专用的 `started`。`PlayActivity` 先订阅事件（`CoroutineStart.UNDISPATCHED`）再 `loadChart`；原生遮罩以收到 `LoadingPage` 或首条 `Tick` 为撤除条件，并保留 `failed` 文本（「加载失败 + 原因 + 按返回键退出」），避免出错时白屏或永远停在加载中。引擎事件类型 `exited` 只表示用户主动退出（根场景回到 `HostRoot`），失败走 `error`。
- **画面与触摸**：`QuadSurface`（`android/app/src/main/java/app/DPRecorder/Next/QuadSurface.java`）必须常驻最底层，不要移除；游玩页除加载遮罩外不要覆盖可点击控件，否则触摸被吃掉、引擎收不到按键。谱面内 HUD 与判定动画由引擎 `render_ui_*` 绘制，不要搬到前端重写。
- **场景栈**：`EngineScene` 拦引擎自弹的结算 `NextScene::Overlay` 与暂停返回 `NextScene::Pop`，转成 `finished` / `exited` 事件；别让 Pop 落到 `Main`（会被当成重新进入）。
- **结算页 RKS**：`EndingScene.player_rks` 取的是 `BasicPlayer.rks`（由 `LoadingScene::new` 的 `player` 参数一路传给 `GameScene` → `EndingScene`），不是 `Config.player_rks`；`engine.rs::load_native` 必须传 `Some(BasicPlayer { rks: Some(config.player_rks), .. })`，否则结算页玩家名下方 RKS 画空串。
- **导出参数**：渲染页点「渲染」、批量页点「开始批量渲染」都会先弹「导出参数」选分辨率 / 帧率（留空默认 `1920x1080` @ `60 FPS`；宽高需为偶数且 64~7680 × 64~4320，FPS 1~240）。结果写进 `RenderConfigData` 的 `resolution` / `fps` 槽位并落盘（`exportFormat()` / `exportSpec()`），别再写死 1920x1080@60；导出分辨率同时决定 `toEngineJson()` 的 `resolution` 与 `aspectRatio`。
- **导出打击特效（对齐 DPR 桌面端）**：粒子与 Milthm 散射只有一条路径，统一在 `game.rs::render` 的 `res.chart_onto()` 阶段绘制，随后随附加着色器 / MSAA 解析 / 整帧 blit 一起进入输出目标（导出时即 `export_target`）；不要在 blit 之后另起一趟补画粒子。导出期间的粒子帧步长取 `Resource::export_frame_dt = 1/fps`（`engine.rs` 开渲前写入，结束 / 取消清零），不能用墙钟 `real_time()`；实时路径 dt 同样 clamp 到 0.2s 以内。拖影 / 鬼影仍随 `keep_target` 累积，不能绕过 blit。
- **谱面导入校验**：`DPS/dps/src/chart_probe.rs::validate_chart` 是桌面 `parse_chart` 与 Android `probeChart` 共用的严格校验口，检查信息文件、必要结构、格式版本、整份谱面解析结果与按键有效性；失败返回带具体中文原因的 `{"error":"..."}`（Android）或 `InvokeError`（桌面）。不要在 Kotlin / Tauri 侧退回 `load_info` 的容错默认值把任意文件当谱面导入，也不要把校验失败的谱面退回「普通素材」混进编辑器草稿。Android 选中压缩包后解包目录名可能保留 `.pez` 后缀，`DprBridge.kt` 的 `chart.takePath` 对目录走 `ChartRepository.probe`、对文件走 `ChartRepository.take`。
- **统一输出目录与权限**：所有产物写应用专属外部目录 `/sdcard/Android/data/app.DPRecorder.Next/files`，按用途分 `token/`（CLI 鉴权、`status.json`、结果 JSON）、`video/`（导出成片与网上渲染回传）、`chart/`（转谱 / 分数计算器 / 噪域播放器 / 谱面修改 / Riztime 合并 / 编辑器导出）；由 `android/.../storage/DprStorage.kt` 的 `DprPaths` + `StorageGate` 统一创建目录与申请权限；targetSdk 28 下 Android 11+ 的「所有文件访问权限」就是运行时授予 `WRITE_EXTERNAL_STORAGE`（Manifest 同时声明 `MANAGE_EXTERNAL_STORAGE` 与 `requestLegacyExternalStorage`）。别把新工具的输出再写回 `getExternalFilesDir()/dpe/...`；成片写完后用 `DprPaths.scan` 扫进媒体库。
- **视频**：Android 走 `VideoDecoder`（MediaCodec）→ 按行拷成紧凑 I420 → native 的 Y/U/V 三纹理，渲染侧 shader 不变；是 CPU 拷贝，重活别再加到主线程 / JNI 热路径。
- **Kotlin 导出管线**：`VideoEncoder.dequeueInputBuffer` 的参数单位是**微秒**（10_000 = 10ms），`FEED_TIMEOUT_MS` 用 `SystemClock.elapsedRealtime()` 计真实耗时；写入兜底必须按协商后的 `colorFormat` 选 NV12 / I420，半平面 U/V 是否共享内存用一次性写入探测而非 `ByteBuffer` 对象身份判断。`VideoEncoder` 输出的 `MediaMuxer` 异常不得穿过 JNI（先探测 addTrack/start 再回退 cacheDir）。`AudioMuxMedia` 解码 PCM 只能用原始 `FloatArray`（`PcmBuilder`），禁止 `MutableList<Float>` 装箱；保留晚于请求帧的解码块并补齐起始 / 中途空隙静音。导出完成的回调必须用 `JSONObject` 转义 `reason`，解析失败要打日志并对 `export_error` 兜底通知队列；`ExportQueue` 删除输出要同时兼容 `content://` 与 `file://`。
- **SDK 版本**：`minSdk 26`、`targetSdk 28` 是刻意的 —— 噪域播放器等要 `exec` 解到私有目录的 FFmpeg 可执行文件，API 29+ 的 W^X 限制会禁止；不要随手抬到 33/34/35。`configChanges` 等 Manifest 设置与 `resizeableActivity` 相关项不要改回会触发 Activity 重建循环的写法。
- **网络（明文 HTTP）**：Manifest 设 `android:usesCleartextTraffic="true"`，否则局域网 `http://` 的网上渲染与集群请求会被拦截。`ShareServer.kt` 与 `ClusterWorker.kt` 共用 `Jobs` 线程池；`ClusterWorker` 用代次 `AtomicBoolean` + `interrupt/join` 防重复启动。集群下载 / 上传时大文件需定长流、关透明 gzip、按 `Content-Length` 校验并周期续心跳，否则主节点 30s 超时会判定失联重排、OkHttp 抛 `unexpected end of stream`。
- **命令行渲染（不依赖 Magisk）**：`command/dpr` 对齐桌面端 command 模式（`--render` / `--batch` / `--watch`，退出码 0/1/2/3），无需 root；由 `command/build.sh` 打成通用 `DPRecorder-Next-cli.zip`（含 `install.sh` / `uninstall.sh` / `README.md`）与可选 `DPRecorder-Next-cli-magisk.zip`（Magisk / KernelSU / APatch 挂载到 `/system/bin/dpr`，模块元数据在 `command/magisk/`）。CLI 不自己建 EGL 上下文，而是发 `app.DPRecorder.Next.CLI_PING` 同步 `files/token/token`（拿不到再 `am start` 兜底）、鉴权后发 `app.DPRecorder.Next.CLI_RENDER` 广播；`CliBridge` 校验 token 与权限、用 `ChartRepository.probe/take` 验谱面、在主线程构造 `ExportTask` 交给 `ExportQueue`。临时文件按 `/data/local/tmp` → `$TMPDIR` → `files/token` 顺序选择。结果与 `--output` / `--config` / `--preset` / `--skip-existing` 由 `ExportTask` 的 `cli*` 字段承载，终态由 `ExportQueue.reportCli` 原子写结果文件；不要在 Receiver 里绕过 `ExportQueue` 自己起渲染。
- **验证范围有限**：主要在 24018RPACC（HyperOS 3 / API 36 / 3048×2032）上验证过，另有 `armeabi-v7a` 测试机 `7T641_S75E`；不要假定其他机型、音画同步或重特效帧率已经没问题。噪域掉帧先确认是 release 引擎库，再考虑设置里的低分辨率模式。

## 6. 常见改动该动哪里

- **新增 / 修改渲染或判定配置项**：Rust 配置结构（`DPS/dps` 内的配置）→ 桌面 `DPR/src/components/ConfigView.vue` 及 `DPR/src/config/`（字段表 / 门控 / 转换）→ Android `android/.../settings/RenderConfigData.kt` 与 `DPR/src/android/pages/RenderPage.vue` / 设置页；跑通 `toEngineJson()` 字段往返。
- **Android 原生新命令**：`DprBridge.kt` 的 `handle()` 分支 + `DprBridgePlugin.kt` 转发 → `DPR/src/mobile/bridge.ts` 映射 → 前端 `call(...)`；参数缺失与错误统一走 `fail(...)`。
- **界面改动**：桌面页在 `DPR/src/`，移动页在 `DPR/src/android/pages/`；多语言词条在 `DPR/src/locales/zh-CN/*.json`（其余语言按 key 对齐）。
- **渲染行为改动**：改完在 `docs/rpen-rendering.md` 的表格补一行（行为 + 主要文件）。
- **Android 专属能力**：优先放 `android/`（Kotlin）或 `DPS/dps-android/`；确实要改 `DPS/dps` 时加平台隔离并在 `android/README.md` 差异表登记。
- **新增运行资源**：放根 `assets/`；确认 Android `noCompress` 覆盖其扩展名，并在真机 / CI APK 里检查资源路径。
- **新增依赖**：先确认许可证与 GPL-3.0 兼容并更新 `NOTICE.md`；Rust 侧重写根 `Cargo.toml` 与 `Cargo.lock`（只改本机依赖地址无效，见约束 5）；前端锁文件是 `DPR/pnpm-lock.yaml`。
- **命令行 / Magisk 模块**：改 `command/dpr` 的参数或回报协议时，同步检查 `CliBridge.kt`（广播 extras、结果字段）与 `ExportQueue.kt`（`cli*` 字段的持久化与终态回报），并跑 `bash command/build.sh`，确认两个 zip 内脚本均为 0755 且 LF 行尾。
- **网上渲染 / 集群**：改 `netrender.rs` 注意 `MAX_*` 上限与路径校验、分享令牌刷新后旧链接失效；分享页改动要同步 `DPR/share/` 并重新 `build:share`；集群协议改动同时更新 `cluster.rs`、`DPR/src/ClusterView.vue`、`ClusterWorker.kt` 与 `DPR/src/android/pages/NetRenderPage.vue`。
- **上游同步**：桌面端以 `DaogeMM/DPRecorder` 为准合并，保持 `DPS/dps` 的 Android 差异最小；合并后确认 `debug.yml` 与各平台工作流仍能构建。

## 7. 发布流程

1. 改版本：根 `Cargo.toml` `[workspace.package] version` = `X.Y.Z-android`；`DPR/src-tauri/gen/android/app/tauri.properties` 的 `tauri.android.versionName`、`android/app/build.gradle.kts` 的 `versionName` / `versionCode` 递增（当前 10601）；`xcode/Version.xcconfig` 同步；必要时更新文档。
2. 合并 / 推送到 `main`，等 `debug` 工作流各平台通过。
3. 打 tag 并推送：`git tag vX.Y.Z && git push origin vX.Y.Z`；或在 Actions 手动运行 `release` 工作流并输入 tag。
4. `release.yml` 调用 `android.yml` / `windows.yml` / `linux.yml` / `macos.yml` / `ios.yml` 构建 release，`publish` job 汇总并按 `DPRecorder-Next-<TAG>-<平台>` 重命名后 `gh release create`（已存在时 `gh release upload --clobber`）：APK + CLI zip、Windows `*setup.exe`、Linux deb / rpm / AppImage / tar.gz / `.pkg.tar.zst`、macOS dmg、iOS 未签名 IPA。
5. 到 Releases 核对：标题、tag、资产与自动生成的说明。**不要移动或复用已发布的 tag**；若只是重传产物，重跑 `release` 工作流并检查校验值。

## 8. 资料索引

| 想了解 | 看哪里 |
| --- | --- |
| 功能、构建、目录总览 | `README.md` |
| 许可、出处、AI 声明 | `NOTICE.md`、`LICENSES/`、`Cargo.toml` 工作区元数据 |
| Android 移植架构与踩坑 | `android/README.md` |
| 噪域 / 渲染改动清单 | `docs/rpen-rendering.md` |
| 三个 vendor fork 的来源 | `DPS/vendor/README.md` |
| CI / 发布 | `.github/workflows/debug.yml`、`release.yml`、`android.yml`、`linux.yml`、`macos.yml`、`windows.yml`、`ios.yml` |
| 版本与 SDK 配置 | 根 `Cargo.toml`、`DPR/src-tauri/gen/android/app/tauri.properties`、`android/app/build.gradle.kts`、`xcode/Version.xcconfig` |
