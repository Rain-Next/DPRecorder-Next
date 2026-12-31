# AGENT.md —— 给 AI 编码代理与贡献者的仓库指南

> 动手前先读本文。若与用户当前指令冲突，以用户指令为准。
> 本仓库大量代码由 AI 生成：**模型输出可能有错**，一切以代码与实测为准（声明见 [`NOTICE`](../NOTICE) 第 1 节）。

## 1. 项目概览

**DPRecorder-Next** 是 [DPRecorder-Next](https://github.com/DaogeMM/DPRecorder) 的 Android 移植分支，也是 **Phigros / RPE 谱面渲染器**，分三块：

- **DPS**（`DPS/`）：Rust 引擎与播放器 —— 谱面解析、判定、macroquad/GL 渲染；
- **DPR**（`DPR/`）：Tauri 2 桌面壳 —— Vue 3 界面 + Rust 后端（`src-tauri/`，crate `dpr`）；
- **Android 版**（`DPR/src/android/` + `DPR/src-tauri/gen/android/` + `android/` + `DPS/dps-android/`）：Tauri 2 + Vue 3 + Vuetify WebView 界面（复用桌面 DPR 页面并做移动适配）；新包 `app.DPRecorder.Next` 的 Kotlin 后端 + JNI 宿主经 `DprBridgePlugin` 暴露给前端，引擎仍编成 `libdps_engine.so`（JNI 符号 `Java_app_DPRecorder_Next_*`）。

本仓库 `RainSapce/DPRecorder-Next` 是 [DaogeMM/DPRecorder](https://github.com/DaogeMM/DPRecorder) 的 **fork**，由 **RainSpace**（[@RainSapce](https://github.com/RainSapce)）维护，主要维护 Android 移植，桌面端跟随上游同步。应用 ID `app.DPRecorder.Next`，当前版本 `1.4.7-android`。

## 2. 仓库地图

| 路径 | 作用 |
| --- | --- |
| `DPS/dps/` | 引擎核心库（`dps`）：解析、判定、渲染、`core/audio.rs`（symphonia）、`core/video.rs`（`VideoSource`）、`core/video_android.rs`（MediaCodec）、`rizline/`、`scene/game.rs` 等 |
| `DPS/dps-android/` | **本仓库新增**的 Android 宿主 crate（`dps-android`，编出 `libdps_engine.so`）：`src/lib.rs`（JNI）、`src/engine.rs`（主循环）、`src/export.rs`、`src/dpe/`（谱面导出、FFmpeg 源、判定/计分等） |
| `DPS/dps-ui/` | 引擎自带 UI（macroquad 页面）；Android 不用它，外围界面由 `DPR/src/android/` 的 Vue/Vuetify 页面承担，谱面内 HUD 仍由引擎画 |
| `DPS/dps-main/` | 瘦入口可执行文件 `DPRecorder-Next` |
| `DPS/prpr-avc/`、`DPS/prpr-pbc/` | 桌面音视频编解码（FFmpeg 静态库）、谱面格式转换 CLI |
| `DPS/vendor/` | `prpr-macroquad` / `prpr-miniquad` / `sasa` 三个 fork 的源码，由根 `Cargo.toml` 的 `[patch]` 引入 |
| `DPR/src/` | 桌面前端（Vue 3 + Vuetify）；`DPR/src/android/` 是 Android 移动界面（`AndroidApp.vue`、`pages/*`、`bridge.ts`、`store.ts`、`android.css`） |
| `DPR/src-tauri/` | Tauri 2 Rust 壳：`src/desktop.rs`（桌面）、`src/android.rs`（Android 注册 `dprbridge` 插件）；`gen/android/` 为 Android Gradle 工程（新包 `app.DPRecorder.Next` 的 `MainActivity`/`PlayActivity`、`DprBridge.kt`/`DprBridgePlugin.kt`） |
| `android/app/src/main/java/app/DPRecorder/Next/` | Android Kotlin 后端（新包）：`QuadSurface.java`（在 `quad_native`）、`engine/`（`NativeEngine`、`EngineHost`、`ExportQueue`、`VideoDecoder`、`Ffmpeg`…）、`chart/`、`settings/`（`GameSettings`、已移入的 `RenderConfigData`/`RenderPresets`）、`editor/`、`net/`、`storage/`；`ui/`、Compose `MainActivity`/`PlayActivity`/`EditorActivity`/`SplitLayout` 与旧包 `com.daogemm.dpr` 已删除 |
| `DPR/src-tauri/gen/android/app/build.gradle.kts` | `versionName` / `versionCode`、`minSdk 26`、`targetSdk 28`、三 ABI、`noCompress`、`syncEngineAssets`、sourceSets 引入 `android/` 新包后端与 jniLibs |
| `assets/` | 运行资源的**唯一真源**（桌面直接读；Android 由 Gradle 同步进 APK） |
| `docs/` | `docs/rpen-rendering.md`（RPEN 噪域/渲染改动表）、本文件 |
| `LICENSES/` | 第三方许可证原文（Apache-2.0 / MIT-ch-rzl-rust / MPL-2.0） |
| `.github/workflows/` | `debug.yml`（推送 main / 手动 → 调用四平台 reusable workflow 构建 debug 版本并上传 artifact）、`release.yml`（`v*` 标签 / 手动填 tag → 调用四平台构建 release 并发布 GitHub Release）、`android.yml`（Android 三 ABI）、`linux.yml` / `macos.yml` / `windows.yml`（各平台打包，可被调用也可手动运行） |

## 3. 必须守住的约束

1. **许可证**：整体 GPL-3.0-only。只并入与 GPL-3.0 兼容的代码/素材；新增或改动第三方代码时，同步更新 `NOTICE` 与 `LICENSES/`（保留原版权声明）。
2. **AI 生成声明**：`NOTICE` 第 1 节与 `README.md` 的警告块必须保留并保持准确。
3. **不入库**：`target/`、`android/.gradle/`、`android/build/`、`android/app/build/`、`android/local.properties`、`android/app/src/main/jniLibs/`、生成的 `android/app/src/main/assets/*`、`DPR/src-tauri/gen/android/app/build/`、`DPR/src-tauri/gen/android/app/src/main/jniLibs` / `assets` 里的生成物、`node_modules/`、`dist/`、`*.so`、密钥/keystore、日志——均已被 `.gitignore` 排除，不要强制添加。
4. **资源只改根 `assets/`**：Android 的 `app/src/main/assets/` 是 `syncEngineAssets`（Gradle `Sync`）从根 `assets/` **平铺**生成的，改了会被覆盖。APK 里必须正好是 `assets/font.ttf`，**不要多套一层 `assets/assets/`**（路径规则见 `android/README.md` §3.1）。新增资源类型时检查 `noCompress` 列表（`ttf/otf/yml/yaml/json/toml/txt/frag/vert/glsl/bin`），否则 `AAssetManager` 读不到压缩资源。
5. **不要再改依赖地址**：`2278535805/*` 的 4 个 git 依赖已失效，不要在 `Cargo.toml` / `Cargo.lock` 里把 URL 改成 `Mivik/*`（会导致同 crate 双源、编译期类型不匹配）。用 git 层 `url.<新>.insteadOf` 重写（见 `android/README.md` §3.6 / §4.2 与 CI 的 `GIT_CONFIG_COUNT`），或走根 `Cargo.toml` 已有的 `[patch]` + `DPS/vendor/`。
6. **版本号同步**：根 `Cargo.toml` 的 `[workspace.package] version`、`DPR/src-tauri/gen/android/app/build.gradle.kts` 的 `versionName` / `versionCode`（当前 `1.4.7-android` / `10601`）必须一起改；Release tag 用 `vX.Y.Z` 且与版本一致。
7. **别弄坏桌面端**：Android 专属改动放在 `DPR/src/android/`、`DPR/src-tauri/gen/android/`、`android/` 或 `DPS/dps-android/`；`DPR/src/` 除 `main.ts` / `vite.config.ts` / `env.d.ts` 的 Android 分支外不要动桌面页面；必须在 `DPS/dps/` 里动共享代码时，用 `#[cfg(target_os = "android")]` 或 trait（如 `VideoSource`）隔离，并在 `android/README.md` §5 的差异表登记。
8. **文档与代码冲突时以代码和构建文件为准**（部分注释/文档有历史遗留）；顺手修文档，别照抄过时描述。

## 4. 构建、检查与验证

### Android

依赖：**JDK 21**、Android SDK（`platforms;android-36`、`build-tools;36.x`、`platform-tools`）、NDK（r29）、Node.js 22 + pnpm 11、Rust 目标 `aarch64-linux-android` / `armv7-linux-androideabi` / `i686-linux-android`、`cargo-ndk`。Tauri CLI 来自 `DPR` devDependencies。

```bash
# 0) 前端依赖
pnpm --dir DPR install

# 1) 三 ABI 引擎原生库（输出到 android/app/src/main/jniLibs/<abi>/，目录已被忽略）
for abi in arm64-v8a armeabi-v7a x86; do
  cargo ndk -t "$abi" -o android/app/src/main/jniLibs build -p dps-android --release
done

# 2) 从同一个 NDK sysroot 拷 libc++_shared.so 到各 ABI 目录（缺了一打开就闪退）

# 3) Tauri Android 打包（Gradle 会编译新包 Kotlin 后端 + jniLibs + Vue 前端）
cd DPR
export JAVA_HOME=/path/to/jdk21 ANDROID_HOME=/path/to/android-sdk NDK_HOME=/path/to/ndk
pnpm exec tauri android build --debug --apk --target aarch64 armv7 i686
# 产物：DPR/src-tauri/gen/android/app/build/outputs/apk/**/*.apk
```

只检查前端/类型：`pnpm --dir DPR build:android` 或 `pnpm --dir DPR type-check`。
`android/build-native.sh`（Windows 为 `build-native.ps1`）仍可用于一键编译引擎原生库；旧的 `android/build-apk.sh` 只对应迁移前的 Gradle Compose 工程，不再用于正式 APK。APK 同样用 debug 签名，不是生产签名。

**首选验证方式**：提交后看 GitHub Actions `debug` 工作流（推 `main` 且命中 `paths` 过滤，或手动 `Run workflow`）；它调用 `android.yml` 等四个平台 workflow。成功产物名 `DPRecorder-Next-<run_number>-triple-abi`，由 Tauri Android 工程产出三 ABI APK。

### 桌面端

为保持可读性，README 只给摘要；完整步骤在这里。

需要 Windows 10/11 (x64)、Rust（MSVC target）、Microsoft C++ Build Tools、WebView2 Runtime、Node.js 20.19+ 或 22.12+ 与 pnpm。首次构建按顺序：

1. **FFmpeg 静态库**（`prpr-avc` 链接用，仓库不带）：到 [prpr-avc-ffmpeg](https://github.com/TeamFlos/prpr-avc-ffmpeg/releases/latest) 下载 `x86_64-pc-windows-msvc.tar.gz`，把 `libavcodec.a`、`libavformat.a`、`libavutil.a`、`libswresample.a`、`libswscale.a` 解压到 `DPS\prpr-avc\static-lib\x86_64-pc-windows-msvc\`。`z.lib` 已在仓库该目录（缺了会报 `LNK1181`）；换自编库可设 `PRPR_AVC_LIBS` 指向。
2. **前端依赖**：`pnpm --dir DPR install`（一次即可）。
3. **网页版引擎**（编辑器预览用）：`powershell -NoProfile -ExecutionPolicy Bypass -File DPR\public\player\build.ps1`。需要 `rustup target add wasm32-unknown-unknown` 与 `cargo install wasm-bindgen-cli --version 0.2.129`（与 `Cargo.lock` 的 `wasm-bindgen` 一致）。

```powershell
cd <仓库根>
.\run_recorder.bat              # 开发模式启动记录器（等价于 DPR 里 cargo tauri dev）
.\run_simulator.bat             # 开发模式启动 DPRecorder-Next（cargo run -p dps-main）
cd DPR && cargo tauri build     # 出安装包 → <仓库根>\target\release\bundle\
```

- 只编 Rust 后端：`cargo build -p dpr` → `target\debug\DPRecorder-Next.exe`；无界面渲染 `DPRecorder-Next --render -i <谱面.pez|.json> -o <输出目录>`（另有 `--batch` / `--watch` / `--preview` / `--play` / `--tweakoffset`）。macOS / Linux 为同名可执行文件（`.app/Contents/MacOS/DPRecorder-Next` 或 `/usr/bin/DPRecorder-Next`），command 参数一致，详见 `command/README.md`（`DPRecorder-Next` 是图形界面本体，`--render` 等是同一可执行文件的 command 模式，不是独立 CLI 程序）。
- 改过前端要先 `pnpm build` 才会进 exe；`cargo build -p dpr` 默认是 dev 形态（加载 `devUrl`，配 `pnpm dev`），正式带前端需 `--features custom-protocol`（`cargo tauri build` 即如此）。
- 运行时目录跟随 exe（`assets/`、`config.toml`、`appendant/`、`output/`、`logs/` 都在 exe 旁），`target/` 位置不要随便挪。
- 改到 `DPS/dps` 共享代码时应至少保证桌面侧可编译（例如 `cargo check -p dps` / `cargo build -p dpr`，按本机环境）。

#### macOS（仅 Apple Silicon / arm64）与 Linux

- **FFmpeg 静态库**：从同一发布页下载 `aarch64-apple-darwin.tar.gz` 或 `x86_64-unknown-linux-gnu.tar.gz`，把 `libav*.a` / `libsw*.a` 解压到 `DPS/prpr-avc/static-lib/<target>/`。
- **系统依赖**：Linux（Ubuntu 22.04）需 `libwebkit2gtk-4.1-dev build-essential libgtk-3-dev libasound2-dev libayatana-appindicator3-dev librsvg2-dev patchelf libfuse2 zlib1g-dev`；macOS 用 Xcode Command Line Tools。
- **构建**：
  ```bash
  pnpm --dir DPR install
  cd DPR
  pnpm exec tauri build --target aarch64-apple-darwin --bundles app,dmg      # macOS
  pnpm exec tauri build --target x86_64-unknown-linux-gnu --bundles deb,appimage  # Linux
  ```
  CI 见 `.github/workflows/debug.yml` / `release.yml`（调用 `linux.yml` / `macos.yml` / `windows.yml`）。`pez-icon` 的 COM 图标处理器只在 Windows 构建，资源清单按平台拆在 `tauri.windows.conf.json` / `tauri.macos.conf.json` / `tauri.linux.conf.json`。
- **运行时**：渲染成片需系统 `ffmpeg` 在 PATH 中或放在程序目录旁（设置页的自动下载仅 Windows 可用）。macOS 应用使用标准用户目录（`~/Library/Application Support/app.DPRecorder.Next`），不往 `.app` 内写配置；资源目录兼容 `Contents/Resources` 与 Linux `/usr/lib/DPRecorder-Next`。

### 检查清单

- 仓库没有独立测试套件/测试工作流，以「编译通过 + 相关设备/桌面实测」为准；改动渲染、判定、音频、输入路径时说明测了什么、在什么设备上测的。
- 只改文档也要自查链接、版本号、文件名与实际仓库一致。

## 5. Android 端必须知道的运行时约束（踩坑记录）

详细版见 `android/README.md`，改代码前务必过一遍相关小节：

- **资源**：APK 内 `assets/` 必须是平铺的根 `assets/` 内容；`ttf/toml/frag/yml…` 必须在 `noCompress` 里，否则启动即「加载 font.ttf 失败」→ 主循环退出 → `miniquad` 调 `finish()` 把 Activity 一起关掉（表现为闪退）。
- **`libc++_shared.so`**：每个 ABI 都要带（`dps-android` 的 `DT_NEEDED`），缺了 `loadLibrary` 直接 `UnsatisfiedLinkError`。
- **Tokio 运行时**：`engine.rs::run()` 必须建 **multi-thread** 运行时并 `enter()`；引擎的 `ExternalFileSystem::load_file` 里是 `spawn_blocking`，没有运行时上下文会 panic，表现为进谱面一直转圈。
- **日志与 panic**：Android 上 `tracing` 无输出；用 `diag` 通道 / `diag!` 宏，panic 由 `NativeEngine.ensureLoaded()` 装的 hook 打到 logcat，查看：`adb logcat -s DPS`。`engine::run()` 里的错误分支要显式打日志，别静默 `?` 返回。
- **进程拆分（导出与游玩并行）**：主进程的引擎实例只负责离线导出（`ExportQueue`）；游玩 / 预览由 `PlayActivity` 在独立进程 `:play`（manifest `android:process=":play"`）里再起一份引擎，对应桌面端 `render` / `play` 各一个子进程。每个进程只有一份 `dps_engine` 静态状态、GL 线程与 EGL 上下文：`QuadNative.initializeContext` / `activityOnCreate` 每进程只能初始化一次（`PlayActivity` 退出时直接结束 `:play` 进程），不要把游玩装载搬回主进程（`engine.rs` 在导出中会拒绝 `Cmd::Load`），也不要在 `:play` 里做导出。
- **`:play` 的加载遮罩**：交互游玩走原版场景栈（`LoadingScene → GameScene → EndingScene`），引擎只会回报 `loading` / `loaded` / `loading_page`，**不会**回报离线导出专用的 `started`。`PlayActivity` 必须先订阅事件再 `loadChart`；加载遮罩 `TextView` 以收到 `LoadingPage`（`shell`）或首条 `Tick`（`started`）为隐藏条件，不能只看 `started`，否则会永远停在「正在加载谱面…」。
- **WebView 界面与桥接**：移动界面在 `DPR/src/android/`，所有原生能力走 `call(method,args)` → `plugin:dprbridge|call` → `DprBridge.kt`；更新 `DprBridge.kt` 时同步 `types.ts` / 页面调用。`DprBridgePlugin` 把 `tools.*` / `editor.*` / `chart.byPath` / `file.image` 丢到后台线程，其余走主线程 Handler；`pick.*` 与 `storage.request` 走 SAF / 权限回调。`settings.save` 参数是扁平 settings 对象（不是 `{settings: ...}`）。`build.rs` 必须保留 `dprbridge` 的 InlinedPlugin 权限声明，`capabilities/mobile.json` 含 `dprbridge:default`。
- **画面与触摸**：`QuadSurface` 必须常驻最底层，**不要**放进条件渲染（移除后 `surfaceDestroyed` 会停渲染线程）。`:play` 页除加载遮罩 `TextView` 外不要覆盖可点击组件（否则触摸被拦截，引擎收不到按键；暂停按钮是「点两下」）。谱面内 HUD 与判定动画由引擎 `render_ui_*` 绘制，不要搬进 WebView 或 Kotlin 重写。
- **场景栈**：`EngineScene` 拦引擎自弹的结算 `NextScene::Overlay` 与暂停返回 `NextScene::Pop`，转成 `finished` / `exited` 事件交给界面；别让 Pop 落到 `Main`（会被当成重新进入）。
- **结算页 RKS**：`EndingScene.player_rks` 取的是 `BasicPlayer.rks`（由 `LoadingScene::new` 的 `player` 参数一路传给 `GameScene` → `EndingScene`），不是 `Config.player_rks`；`engine.rs::load_native` 必须传 `Some(BasicPlayer { rks: Some(config.player_rks), .. })`，否则结算页玩家名下方 RKS 画空串。
- **导出参数**：渲染页点「渲染」、批量页点「开始批量渲染」都会先弹 `ExportSpecDialog` 选分辨率 / 帧率（留空默认 `1920x1080` · `60 FPS`；宽高需为偶数且在 64~7680 × 64~4320 内，FPS 1~240）。结果写进 `RenderConfigData` 的 `resolution` / `fps` 槽位并落盘，入队规格取 `exportFormat()` / `exportSpec()`，别再写死 1920x1080@60；导出分辨率同时决定 `toEngineJson()` 的 `resolution` 与 `aspectRatio`。
- **导出打击特效（对齐 DPR 桌面端）**：粒子与 Milthm 散射只有一条路径，统一在 `game.rs::render` 的 `res.chart_onto()` 阶段绘制，随后随附加着色器 / MSAA 解析 / 整帧 blit 一起进入输出目标（导出时即 `export_target`）；不要在 blit 之后另起一趟 `deferred_particle_dt` 补画粒子，否则会绕过特效、MSAA 与同一套相机/视口，成片里粒子与音符错位或掉帧。导出期间的粒子帧步长取 `Resource::export_frame_dt = 1/fps`（`engine.rs` 开渲前写入，结束 / 取消清零），不能用墙钟 `real_time()`；实时路径 dt 同样 clamp 到 0.2s 以内。拖影 / 鬼影仍随 `keep_target` 累积，不能绕过 blit。
- **谱面导入校验**：`DPS/dps/src/chart_probe.rs::validate_chart` 是桌面 `parse_chart` 与 Android `probeChart` 共用的严格校验口，检查信息文件、必要结构、格式版本、整份谱面解析结果与按键有效性；失败返回带具体中文原因的 `{"error":"..."}`（Android）或 `InvokeError`（桌面）。不要在 Kotlin / Tauri 侧退回 `load_info` 的容错默认值把任意文件当谱面导入，也不要把校验失败的谱面退回「普通素材」混进编辑器草稿。
- **统一输出目录与权限**：所有产物写应用专属外部目录 `/sdcard/Android/data/app.DPRecorder.Next/files`，按用途分 `token/`（CLI 鉴权与状态）、`video/`（导出成片与网上渲染回传）、`chart/`（转谱 / 分数计算器 / 噪域播放器 / 谱面修改 / Riztime 合并 / 编辑器导出）；由 `android/app/src/main/java/app/DPRecorder/Next/storage/DprStorage.kt` 的 `DprPaths` + `StorageGate` 统一创建目录与申请权限；targetSdk 28 下 Android 11+ 的「所有文件访问权限」就是运行时授予 `WRITE_EXTERNAL_STORAGE`（Manifest 同时声明 `MANAGE_EXTERNAL_STORAGE` 与 `requestLegacyExternalStorage`）。别把新工具的输出再写回 `getExternalFilesDir()/dpe/...`，文件管理器看不到；成片写完后用 `DprPaths.scan` 扫进媒体库，便于相册/播放器打开。
- **视频**：Android 走 `VideoDecoder`（MediaCodec）→ 按行拷成紧凑 I420 → native 的 Y/U/V 三纹理，渲染侧 shader 不变；是 CPU 拷贝，重活别再加到主线程/JNI 热路径。
- **Kotlin 导出管线**：`VideoEncoder.dequeueInputBuffer` 的参数单位是**微秒**（10_000 = 10ms），`FEED_TIMEOUT_MS` 用 `SystemClock.elapsedRealtime()` 计真实耗时；写入兜底必须按协商后的 `colorFormat` 选 NV12/I420，半平面 U/V 是否共享内存用一次性写入探测而非 `ByteBuffer` 对象身份判断。`AudioMuxMedia` 解码 PCM 只能用原始 `FloatArray`（`PcmBuilder`），禁止 `MutableList<Float>` 装箱。`MainActivity.onExportDone` 必须用 `JSONObject` 转义 `reason`，`EngineEvents.emit` 解析失败要打日志并对 `export_error` 兜底通知队列；`RenderService` 用 `START_NOT_STICKY`（`intent == null` 直接 `stopSelf`）；`ExportQueue` 删除输出要同时兼容 `content://` 与 `file://`。
- **SDK 版本**：`minSdk 26`、`targetSdk 28` 是刻意的 —— 噪域播放器等要 `exec` 解到私有目录的 FFmpeg 可执行文件，API 29+ 的 W^X 限制会禁止；不要随手抬到 33/34/35。`configChanges` 等 Manifest 设置与 `resizeableActivity` 相关项不要改回会触发大屏 Activity 重建循环的写法（`android/README.md` §4.4④）。
- **命令行渲染（不依赖 Magisk）**：`command/dpr` 是对齐桌面端 `DPR/src-tauri/src/cli.rs` 的 POSIX sh CLI（`--render` / `--batch` / `--watch`，退出码 0/1/2/3），**无需 root / Magisk**，adb shell、Termux、root shell 都能直接跑；由 `command/build.sh` 一次打成通用 `DPRecorder-Next-cli.zip`（含 `install.sh` / `uninstall.sh` / `README.md`，默认装到 Termux `$PREFIX/bin` 或 `/data/local/bin`）与可选的 `DPRecorder-Next-cli-magisk.zip`（Magisk / KernelSU / APatch 挂载到 `/system/bin/dpr`，模块元数据在 `command/magisk/`），两边共用同一份 `command/dpr`，顶层不再有独立的 `magisk/` 目录。CLI 不自己建 EGL 上下文，而是先发 `app.DPRecorder.Next.CLI_PING` 同步 `/sdcard/Android/data/app.DPRecorder.Next/files/token/token`（拿不到再 `am start` 兜底）、鉴权后发 `app.DPRecorder.Next.CLI_RENDER` 广播；`CliBridge` 校验 token 与权限、用 `ChartRepository.probe/take` 验谱面、在主线程构造 `ExportTask` 交给 `MainActivity.exportQueue.enqueueTask`。临时文件按 `/data/local/tmp` → `$TMPDIR` → `files/token` 顺序选择，兼容 Termux 普通 app 用户。结果与 `--output` / `--config` / `--preset` / `--skip-existing` 由 `ExportTask` 的 `cli*` 字段承载，终态由 `ExportQueue.reportCli` 原子写 `cliResultFile`；重启后被标失败的 CLI 任务也在 `load()` 里立即回报，避免 shell 死等。不要在 Receiver 里直接操作界面状态或绕过 `ExportQueue` 自己起渲染。
- **验证范围有限**：主要在 24018RPACC（HyperOS 3 / API 36 / 3048×2032）上验证过，另有 `armeabi-v7a` 测试机 `7T641_S75E`；不要假定其他机型、音画同步或重特效帧率已经没问题（`android/README.md` §6）。噪域掉帧先确认是 release 引擎库，再考虑设置里的低分辨率模式。

## 6. 常见改动该动哪里

- **新增/修改渲染或判定配置项**：Rust 配置结构（`DPS/dps` 内的配置/`GameSettings` 对应字段）→ 桌面 `DPR/src/components/ConfigView.vue`（及前后端数据模型/字段表）→ Android `android/app/src/main/java/app/DPRecorder/Next/settings/GameSettings.kt` 与 `settings/RenderConfigData.kt`（字段表驱动：`DPR/src/android/pages/RenderPage.vue` / `SettingsPage.vue` 自动渲染）、`DprBridge.kt` 的 settings/config JSON、传给引擎的 Config JSON；跑通 JNI 字段往返。
- **渲染行为改动**：改完在 `docs/rpen-rendering.md` 的表格补一行（行为 + 主要文件）。
- **Android 专属能力**：优先放 `DPR/src/android/`（界面/桥接调用）、`DPR/src-tauri/gen/android/`（`DprBridge.kt`）或 `android/`（Kotlin 后端）、`DPS/dps-android/`；确实要改 `DPS/dps` 时加平台隔离并在 `android/README.md` §5 登记。
- **新增运行资源**：放根 `assets/`；确认 Android `noCompress` 覆盖其扩展名，并在真机/CI APK 里检查资源路径。
- **新增依赖**：先确认许可证与 GPL-3.0 兼容并更新 `NOTICE`；Rust 侧重写根 `Cargo.toml` 与 `Cargo.lock`（只改本机依赖地址无效，见约束 5）；前端锁文件是 `DPR/pnpm-lock.yaml`。
- **命令行 / Magisk 模块**：改 `command/dpr` 的参数或回报协议时，同步检查 `CliBridge.kt`（广播 extras、结果字段）与 `ExportQueue.kt`（`cli*` 字段的持久化与终态回报），并跑 `bash command/build.sh`，确认两个 zip 内脚本均为 0755 且 LF 行尾。
- **上游同步**：桌面端以 `DaogeMM/DPRecorder` 为准合并，保持 `DPS/dps` 的 Android 差异最小，合并后确认 `android` 与 `release` 工作流仍能构建。

## 7. 发布流程

1. 改版本：根 `Cargo.toml` `[workspace.package] version` = `X.Y.Z`；`DPR/src-tauri/gen/android/app/build.gradle.kts` 的 `versionName = "X.Y.Z"`、`versionCode` 递增（当前 1.4.7-android → 10601）；必要时同步文档中的版本描述。
2. 合并/推送到 `main`，等 `android` 工作流通过。
3. 打 tag 并推送：`git tag vX.Y.Z && git push origin vX.Y.Z`；或在 Actions 手动运行 `release` 工作流，输入 tag（如 `v1.4.0`）。
4. `release.yml` 调用四平台 workflow 构建 release（Android 走 Tauri Android 编译三 ABI APK；Windows NSIS；Linux deb/AppImage；macOS dmg）→ `publish` job 汇总产物并按 `DPRecorder-Next-<TAG>-<平台>` 重命名 → `gh release create "$TAG"`（Release 已存在时改为 `gh release upload --clobber`）。
5. 到 Releases 核对：标题、tag、APK 资产、自动生成的说明。**不要移动或复用已发布的 tag**；若只是重传产物，重跑 `release` 工作流并检查 APK 校验值。

## 8. 资料索引

| 想了解 | 看哪里 |
| --- | --- |
| 功能、构建、目录总览 | `README.md` |
| 许可、出处、AI 声明 | `NOTICE`、`LICENSES/`、`Cargo.toml` 工作区元数据 |
| Android 移植架构与踩坑 | `android/README.md` |
| 噪域 / 渲染改动清单 | `docs/rpen-rendering.md` |
| 三个 vendor fork 的来源 | `DPS/vendor/README.md` |
| CI / 发布 | `.github/workflows/debug.yml`、`release.yml`、`android.yml`、`linux.yml`、`macos.yml`、`windows.yml` |
| 版本与 SDK 配置 | 根 `Cargo.toml`、`DPR/src-tauri/gen/android/app/build.gradle.kts` |
