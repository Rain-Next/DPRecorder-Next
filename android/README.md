# DPRecorder-Next —— Android 移植说明

## 1. 架构：Tauri WebView 界面 + 新包 Kotlin 后端 + 同一套 Rust 引擎

Android 端把**界面层**从 Kotlin + Jetpack Compose 迁移到 **Tauri 2 + Vue 3 + Vuetify（WebView）**：
`DPR/src/main.ts` 在 `__DPR_ANDROID__` 下挂载 `DPR/src/android/AndroidApp.vue`，复用桌面 DPR 的渲染 / 批量 / 任务 /
网上渲染 / 扩展功能 / 设置 / 编辑工具栏页面并做移动端适配；**Kotlin 后端与 Rust 引擎保持原样**（包名统一为 `app.DPRecorder.Next`）：

| 部分 | 内容 | 处理方式 |
| --- | --- | --- |
| `DPS/`（引擎） | Rust + macroquad：谱面解析、判定、GL 渲染 | 保持原样，编成 `libdps_engine.so`；JNI 符号在 `Java_app_DPRecorder_Next_*` |
| `DPS/dps-ui/` | 引擎自带 UI（macroquad 页面） | 不参与构建；谱面内 HUD 仍由引擎画 |
| `DPR/src/android/` | Vue 3 + Vuetify 移动界面（`AndroidApp.vue`、`pages/*`、`bridge.ts`、`store.ts`、`android.css`） | **新增** |
| `DPR/src-tauri/src/android.rs` | Tauri Android 入口：只注册 `dprbridge` 移动插件（`desktop.rs` 为非 Android 桌面实现） | **新增** |
| `DPR/src-tauri/gen/android/` | Tauri Android 工程（Gradle、`MainActivity`/`PlayActivity`、`DprBridge.kt`/`DprBridgePlugin.kt`、`DprBridgePlugin` 权限 `dprbridge:default`） | **新增**，打包 APK |
| `android/app/src/main/java/app/DPRecorder/Next/` | Kotlin 后端（`engine/`、`storage/`、`chart/`、`editor/`、`net/`、`settings/`）；已删除 `ui/`、Compose `MainActivity`/`PlayActivity`/`EditorActivity`/`SplitLayout` | **保留后端**，由 gen Gradle sourceSets 引入编译 |

运行时结构：

```
┌──────────────────────────── 主进程 .MainActivity (TauriActivity) ───────────────────────────┐
│  Tauri 2 WebView（Vue 3 + Vuetify，DPR/src/android/）                                        │
│    │  invoke('plugin:dprbridge|call', { method, args })                                     │
│    ▼                                                                                         │
│  DprBridgePlugin.kt → DprBridge.kt（方法表：config / export / tasks / tools / editor / net …） │
│    │                                                                                         │
│    ├─ Kotlin 后端：EngineHost / ExportQueue / MediaCodec / SAF / 编辑器 / 网络 / 集群         │
│    │       ↑ EngineEvents（JSON）             ↓ NativeEngine（JNI 指令队列）                 │
│    │  ┌──────────────────────────────────────────────────────────────────────────┐          │
│    │  │ Rust：libdps_engine.so（dps 内核 + dps-android 宿主 / 离线导出）            │          │
│    │  └──────────────────────────────────────────────────────────────────────────┘          │
│    └─ RenderService / CliRenderService / CliReceiver（action: app.DPRecorder.Next.CLI_*）    │
├─────────────────────────────────────────────────────────────────────────────────────────────┤
│ :play 独立进程 PlayActivity —— 只保留 QuadSurface + 极简加载遮罩 TextView（不再用 Compose）   │
├─────────────────────────────────────────────────────────────────────────────────────────────┤
│ 编辑器：Vue 页面（DPR/src/android/pages/EditorPage.vue）嵌在主 WebView 里，不再有 EditorActivity│
├─────────────────────────────────────────────────────────────────────────────────────────────┤
│ CLI：command/dpr → am broadcast → CliReceiver → CliRenderService → ExportQueue                │
└─────────────────────────────────────────────────────────────────────────────────────────────┘
```

关键约束：

- **进程拆分**：Android 上每个进程各有一份 `dps_engine` 静态状态、GL 线程与 EGL 上下文。
  主进程的引擎实例只做离线导出；游玩 / 预览在 `:play` 进程里另起一份引擎（对应桌面端
  render / play 各 `spawn_exe()` 一个子进程）。导出进行中也能进谱面游玩 / 预览。
  `engine.rs` 在导出中会拒绝 `Cmd::Load`，不要把游玩搬回主进程，也不要在 `:play` 里做导出。
- **miniquad 的 Android 后端**是「普通 Activity + SurfaceView + 独立渲染线程」，
  通过 `ANativeWindow_fromSurface` 取窗口（见 `prpr-miniquad/src/native/android.rs`）。
  `QuadSurface` 必须常驻最底层，**不要**放进条件渲染里：View 一旦被移除就会收到
  `surfaceDestroyed`，渲染线程跟着停。
- **UI 只改 `DPR/src/android/`**：桥接协议在 `bridge.ts` / `types.ts` 与 `DprBridge.kt` 两侧对应；
  新增桥接方法同时补 Kotlin `DprBridge.handle`（重活放后台线程走 `DprBridgePlugin` 的 heavy 前缀）与前端 `call()`。
- **新输出目录**：`/sdcard/Android/data/app.DPRecorder.Next/files/{token,video,chart}`（应用专属外部目录，卸载即清）；
  `video/` 放成片与网渲回传，`chart/` 放转谱 / 分数计算器 / 噪域 / 谱面修改 / 编辑器导出；`DprBridge` 的 `outputs.list` 聚合两处，
  `storage.status` 探测目录可写，不再要求「所有文件访问权限」。
- **Tauri ACL**：`dprbridge` 是 app crate 内联插件，`DPR/src-tauri/build.rs` 用 `InlinedPlugin::new().commands(&["call"]).default_permission(AllowAllCommands)` 生成权限，
  `capabilities/mobile.json` 必须包含 `dprbridge:default`；三个桌面 capability 必须带 `"platforms": ["linux", "macOS", "windows"]`，否则 Android 构建解析不到桌面插件权限。

## 2. 代码位置

```
DPS/dps-android/                  新增 crate，编出 libdps_engine.so
  src/lib.rs                      JNI：miniquad 那套回调 + 引擎控制面 + probeChart
  src/engine.rs                   宿主主循环（tokio 运行时、EngineScene 场景栈）
  src/export.rs                   离线导出：逐帧渲染、RGBA→NV12（aarch64 NEON / 标量兜底）、JNI 回传
  src/egl_pb.rs                   导出用 EGL pbuffer
  src/dpe/                        工具后端：score_calc / malody / berry / pjsk / riztime_merge /
                                  noise_player / ffmpeg_source / jni
DPS/dps/src/core/audio.rs         新增：symphonia 解音频（替代 libavformat）
DPS/dps/src/core/video.rs         改造：抽出 VideoSource trait
DPS/dps/src/core/video_android.rs 新增：MediaCodec 后端
DPS/dps/src/core/sched.rs         新增：大小核调度（按 CPU 拓扑绑核，失败自动降级）
DPS/dps/src/chart_probe.rs        新增：桌面 parse_chart 与安卓 probeChart 共用的严格谱面校验
DPS/dps/Cargo.toml                prpr-avc 限定到非 Android
android/app/src/main/java/app/DPRecorder/Next/
  （gen/android）MainActivity.kt  TauriActivity 子类：挂 WebView 与 DprBridge、EngineHost、导出回调、全屏/传感器
  （gen/android）PlayActivity.kt 游玩 / 预览（:play 独立进程，QuadSurface + TextView 遮罩）
  （已删除）EditorActivity.kt / SplitLayout.kt / ui/*.kt  旧 Compose 界面；RenderConfigData/RenderPresets 在 settings/
  RenderService.kt       导出前台服务（保活 + 通知栏进度）
  CliRenderService.kt    CLI 冷启动的引擎宿主前台服务
  QuadSurface.java       引擎 GL 画面承载 View
  engine/
    NativeEngine.kt      JNI 声明
    EngineEvents.kt      事件总线（JSON → 数据类）
    EngineHost.kt        每进程引擎初始化（initializeContext / setDataPath / 渲染线程）
    ExportQueue.kt       导出队列（串行执行、任务持久化、CLI 结果回写）
    ExportCapability.kt  设备编码能力探测
    VideoEncoder.kt      MediaCodec 编码（NV12/I420 兜底、按帧序投递）
    VideoDecoder.kt      MediaCodec 解码（I420）
    AudioMux.kt / AudioMuxMedia.kt  混音封装（MediaCodec AAC + MediaMuxer，MediaCodec 失败时降级）
    Ffmpeg.kt            解出私有目录里的 ffmpeg 可执行文件（仅噪域播放器用）
    AppendantStore.kt    资源包（皮肤 / 描边 / 噪域等）识别与管理
    CliBridge.kt         CLI 广播接收与 token 鉴权（CliReceiver 在此）
    RamTempStore.kt      RAM 临时文件（装不下回退 cacheDir）
  storage/DprStorage.kt  统一输出目录 /sdcard/Android/data/app.DPRecorder.Next/files（token / video / chart）、权限门面 StorageGate、媒体库扫描
  chart/                 谱面扫描 / 导入 / 严格校验（ChartRepository、IncomingFile、ChartConfig）
  settings/GameSettings.kt  设置（转 Config JSON）
  editor/                编辑器导入 / 导出 / 草稿 / 媒体导入
command/                     命令行渲染（dpr 脚本、安装脚本、Magisk 模块、打包脚本）
.github/workflows/       android.yml（三 ABI 构建）、release.yml（v* 标签发布）
```

## 3. 逐项移植清单

### 3.1 资源路径

这一条最容易踩，之前写错过一次，表现是**点开闪一下就退回桌面**。

`prpr-miniquad` 的 `fs::load_file` 在 Android 上走 `load_file_android`，**原样**把路径交给
`AAssetManager_open`，不做任何前缀拼接 —— `assets_folder`（`set_pc_assets_folder`）只在桌面端
生效。引擎里写的是 `load_file("font.ttf")`，所以 APK 里必须正好是 `assets/font.ttf`：

```
src/main/assets/font.ttf        →  APK: assets/font.ttf        ✅ 对
src/main/assets/assets/font.ttf →  APK: assets/assets/font.ttf ❌ 多套一层，加载失败
```

`syncEngineAssets` 用 `Sync` 把仓库根的 `assets/` **平铺**到 `src/main/assets/`（生成物不入库）。

还有第二个必要条件：`AAssetManager_open` 用的是 `AASSET_MODE_BUFFER`，**打不开被 deflate
压缩的资源**（直接返回 null）。aapt2 默认只对 png / ogg 不压缩，ttf / toml / frag / yml 全会
被压掉，所以 `app/build.gradle.kts` 里要显式列一条 `noCompress`（见 §4.4）。

`dps/src/core.rs::init_assets` 在 Android 上跳过 `current_exe()` 与 `set_current_dir` ——
安卓的「程序目录」是 `/system/bin`，只读，改工作目录还会把后续相对路径全带歪。

### 3.2 数据目录

安卓没有可写的程序目录。`EngineHost` 在 `activityOnCreate` **之前**调
`setDataPath / setTempDir / setDpi`，Rust 侧把它们记进 `dps::core::appendant::DATA_ROOT`，
`appendant/`、`data/`、`respack/` 全部挂到 `getExternalFilesDir()` 下。

**工具产物与成片**统一写到 `/sdcard/Android/data/app.DPRecorder.Next/files`（`storage/DprStorage.kt` 的 `DprPaths` +
`StorageGate` 创建目录、申请权限、写完后 `DprPaths.scan` 扫进媒体库）。转谱 / 分数计算器 /
噪域播放器 / 谱面修改 / Riztime 合并 / 编辑器导出 / 渲染视频都走这里，不要再写回
`getExternalFilesDir()/dpe/...`。

### 3.3 音频：libav* → symphonia

原实现 `prpr_avc::demux_audio` 走 libavformat + libswresample，把任意容器解成 48kHz 立体声。
现在换成 `sasa::AudioClip::decode`（内部就是 symphonia 的 probe + decode）：

- 输出 `Frame(f32, f32)`，正是播放层要的结构；
- codec 覆盖由 feature 并集决定：`dps` 开了 flac/mp3/ogg/vorbis/wav/pcm，`sasa` 开了 mp3/aac；
- **不再统一重采样到 48k**，原采样率交给 sasa，播放时按设备采样率重采样，长曲目能省几百毫秒加载。

### 3.4 视频：libav* → MediaCodec

`core/video.rs` 抽出 `VideoSource` trait，两个实现：

| 平台 | 实现 | 解码器 |
| --- | --- | --- |
| 桌面 | `impl VideoSource for prpr_avc::Video` | libavcodec |
| Android | `core/video_android.rs::AndroidVideo` | `MediaCodec` + `MediaExtractor` |

Kotlin 侧 `VideoDecoder` 用 `codec.getOutputImage()` 读三个平面（不同厂商给的是 planar /
semi-planar / tiled，`Image` 会把 rowStride / pixelStride 规整好），按行拷成紧凑 **I420**，
正好对上引擎原有的 Y/U/V 三纹理与它的 YUV→RGB shader —— **渲染侧一行没改**。

原生线程上 `FindClass` 用的是 bootstrap classloader，找不到应用自己的类，所以
`NativeEngine.warmUp()` 启动时把 `VideoDecoder::class.java` 交给 native 存成全局引用。

### 3.5 界面：Tauri WebView（Vue 3 + Vuetify），谱面内交给引擎

`dps-ui` 的界面代码不参与构建。Android 的外围界面现在是 Tauri 2 WebView：
`DPR/src/main.ts` 在 `__DPR_ANDROID__` 下动态挂载 `android/AndroidApp.vue`（不加载桌面 App/路由），
页面在 `DPR/src/android/pages/`（渲染、批量、任务、网上渲染、编辑窗口、编辑器、谱面修改、分数计算器、
噪域播放器、Malody / Berry / Pjsk 导入、Riztime 合并、扩展功能、设置），全部能力经 `bridge.ts` →
`plugin:dprbridge|call` → `DprBridge.kt` 调用 Kotlin 后端。

但**谱面里那一套 HUD 不重写**：分数、连击、曲名、难度、进度条、暂停小按钮全部打开
`render_ui_*`，还是引擎自己画 —— 位置和字号都与判定动画绑在一起。

`EngineScene` 只做两件事：

- 把引擎自弹的结算页（`NextScene::Overlay`）吞掉，改推 `{"type":"finished",...}` 让界面绘制结果；
- 把暂停界面里「返回」产生的 `NextScene::Pop` 拦下来改推 `{"type":"exited"}`。
  我们的场景栈只有一层，`Main` 会把 Pop 解释成「弹不出去 → 重新 enter」，
  也就是**悄悄重开一局** —— 不拦就会变成「点了返回却在重打」。

**触摸穿透**：`:play` 的 `PlayActivity` 不再用 Compose：根布局只有常驻的 `QuadSurface` 和加载遮罩
`TextView`，遮罩加载完成后隐藏且不拦截触摸；判定、左上角暂停按钮都由引擎自己命中
（暂停按钮用的是「点两下」判定，见 `config.double_click_to_pause`）。

**`:play` 的加载遮罩**：交互游玩走原版场景栈（`LoadingScene → GameScene → EndingScene`），
引擎只回报 `loading` / `loaded` / `loading_page`，**不会**回报离线导出专用的 `started`。
`PlayActivity` 必须先订阅事件再 `loadChart`；遮罩以收到 `LoadingPage`（`shell`）或首条 `Tick`
（`started`）为隐藏条件，否则会永远停在「正在加载谱面…」。

**编辑器**：不再有 `EditorActivity` / Activity Embedding / `SplitLayout`；编辑器是主 WebView 里的
Vue 页面（从「工具 → 编辑窗口」进入），草稿读写 / 素材导入 / 导出仍走 `editor/` 下的 Kotlin 后端。

**主题与文案**：界面颜色 / 字号在 `android.css` 与 Vuetify 深色主题里；不要再引用 Compose 的
`Phi.*` 颜色对象或 `rememberStorageGate()`。

### 3.7 多语言（i18n）

移动界面当前固定简体中文（与桌面 DPR 一致）；Kotlin 侧 `i18n/I18n.kt` 的 `tr()` 仍被后端
（服务通知、CLI 状态等）使用，但 `I18n.lang` 已不再依赖 Compose 状态。

### 3.7 多语言（i18n）

界面文案支持简体中文（默认）、English、日本語、繁體中文（zh-TW / zh-HK / zh-MO）、한국어，跟随系统语言切换
（其他语言回落到 English）。实现是轻量的「中文原文即 key」方案：

- `i18n/I18n.kt`：`tr(zh, vararg args)` 按当前语言查表并填充 `{0}` 占位符；`I18n.lang` 已改为普通 `@Volatile` 变量（不再依赖 Compose 状态）。
  三个 Activity 在 `onCreate` / `onConfigurationChanged` 调 `I18n.init(this)`，`EngineHost.attach` 也会初始化（服务进程用）。
- `i18n/StringsEn.kt` / `StringsJa.kt` / `StringsTw.kt` / `StringsKo.kt`：`HashMap<中文原文, 译文>`，按块填充避免单方法过大。
- 界面代码里用户可见文案统一写 `tr("中文")`，带插值写成 `tr("已保存到 {0}", path)`；日志（`Log.*`）不翻译。
- **导航标签与配置键保持中文原文**：`Part.nav`、`activeTab`、`routeForTab`、`RenderConfigData` 的字段标签/选项值都是内部 key，
  只在显示层翻译（侧栏组件、`DprDropdown`、`CfgCell`、渲染面板字段标题），避免翻译后键对不上。
- 新增文案时：在 `tr("...")` 写中文原文，并在四个 `Strings*.kt` 里各补一条映射；缺译文会回落中文原文。

### 3.6 依赖地址

`Cargo.toml` / `Cargo.lock` 里 4 个 git 依赖指向 `github.com/2278535805/*`，该账号已改名
（原地址 404），fork 现在在 `Mivik` 名下且 commit 一致。**不能直接改 URL**：同一个 crate
会同时以两个 git 源存在，编译期报一堆 `expected miniquad::UniformType, found miniquad::UniformType`。
只在 git 传输层做 `url.<新>.insteadOf` 重写（见 §4）。

## 4. 构建

### 4.1 依赖

| 项 | 要求 |
| --- | --- |
| Rust | stable + `rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android` |
| cargo-ndk | `cargo install cargo-ndk` |
| JDK | **21**（Tauri Android 工程用 Gradle 9.6.1 / AGP 9.3.1 / Kotlin 2.2.10；wrapper 已配腾讯云镜像） |
| Android SDK | `platforms;android-36`、`build-tools;36.x`、`platform-tools` |
| NDK | r29（`NDK_HOME` / `ANDROID_NDK_HOME`） |
| Node / pnpm | Node.js 22 + pnpm 11（`DPR/package.json`、`DPR/pnpm-lock.yaml`） |
| Tauri / Rust | `DPR/src-tauri` 需要 stable Rust 与 `aarch64-linux-android` / `armv7-linux-androideabi` / `i686-linux-android` 目标；Tauri CLI 在 `DPR` devDependencies |

### 4.2 构建命令

出三个 ABI：`arm64-v8a`（64 位真机）、`armeabi-v7a`（32 位 ROM）、`x86`（模拟器）。

```bash
# 1) Rust 引擎 -> libdps_engine.so（输出到 android/app/src/main/jniLibs/<abi>/）
for abi in arm64-v8a armeabi-v7a x86; do
  cargo ndk -t "$abi" -o android/app/src/main/jniLibs build --release -p dps-android
done
# 从同一 NDK sysroot 拷 libc++_shared.so 到各 ABI 目录

# 2) 前端依赖 + Tauri Android 打包（Gradle 同时打包新包 Kotlin 后端与 jniLibs）
pnpm --dir DPR install
cd DPR
export JAVA_HOME=/path/to/jdk21 ANDROID_HOME=/path/to/android-sdk NDK_HOME=/path/to/ndk
pnpm exec tauri android build --debug --apk --target aarch64 armv7 i686
# 产物: DPR/src-tauri/gen/android/app/build/outputs/apk/**/*.apk
```

> `android/build-apk.sh` / `cd android && ./gradlew` 是迁移前旧 Compose 工程的脚本，已不再用于正式 APK；当前 APK 由
> `pnpm exec tauri android build` 产出。只检查前端可跑 `pnpm --dir DPR build:android`。

首次构建前要给 git 依赖做地址重写（否则 404）：

```bash
git config --global url."https://github.com/Mivik/prpr-macroquad".insteadOf "https://github.com/2278535805/prpr-macroquad"
git config --global url."https://github.com/Mivik/prpr-miniquad".insteadOf "https://github.com/2278535805/prpr-miniquad"
git config --global url."https://github.com/Mivik/sasa".insteadOf "https://github.com/2278535805/sasa"
export CARGO_NET_GIT_FETCH_WITH_CLI=true
```

> `prpr-macroquad` 锁定的 `60ded482` 不在任何分支 tip 上，`git clone` 不会带下来。
> 首次 `cargo fetch` 失败后需要单独 `git fetch origin 60ded482:refs/commit/60ded482`
> 灌进 `~/.cargo/git/db/prpr-macroquad-*`，再重试 —— 见 `build-native.sh` 的 `prepare_git_cache`。

### 4.3 产物大小（量级参考）

| 项 | 大小 |
| --- | --- |
| 旧版（`dps-ui` + FFmpeg） | 28MB |
| `libdps_engine.so`（release，单 ABI） | 约 11MB |
| `libc++_shared.so`（strip 后，单 ABI） | 约 1.4MB |
| APK（debug，三 ABI，Tauri WebView 壳 + 新包 Kotlin 后端 + 未压缩资源） | 约 80~110MB（以实际产物为准） |

随功能与 ABI 数增长，以 CI 产物实际大小为准。

### 4.4 必须知道的问题

**① `libc++_shared.so` 每个 ABI 都要带，否则一打开就闪退。**

`libdps_engine.so` 的 `DT_NEEDED` 里有 `libc++_shared.so`（oboe 等 C++ 依赖是按
`c++_shared` 编的）。APK 里缺它，`System.loadLibrary("dps_engine")` 直接抛
`UnsatisfiedLinkError: library "libc++_shared.so" not found`，表现就是**点开图标立刻退回桌面**，
logcat 里只有一行 `nativeloader ... ok`，很容易误判成 Rust 代码有问题。

```bash
# 用同一个 NDK 里那一份（版本/ABI 才对得上），未剥离 8.9MB，strip 后 1.4MB
SYSROOT="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib"
cp "$SYSROOT/aarch64-linux-android/libc++_shared.so" android/app/src/main/jniLibs/arm64-v8a/
cp "$SYSROOT/arm-linux-androideabi/libc++_shared.so"  android/app/src/main/jniLibs/armeabi-v7a/
cp "$SYSROOT/i686-linux-android/libc++_shared.so"     android/app/src/main/jniLibs/x86/
llvm-strip --strip-unneeded android/app/src/main/jniLibs/*/libc++_shared.so
```

`build-native.sh` / `build-native.ps1` / CI 已经把这步自动化了，不用手拷。

**② panic 消息默认看不到。**

安卓进程的 stderr 是 `/dev/null`，而 Rust 的 panic 越过 `extern "C"` 边界会直接
`abort`（`panic_cannot_unwind`），tombstone 里只剩一句 `SIGABRT` + 一堆偏移，
不知道到底是哪 panic 了。`NativeEngine.ensureLoaded()` 会在 `loadLibrary` 之后立刻调
`installPanicHook()`，把 panic 消息和 backtrace 打到 logcat：

```bash
adb logcat -s DPS
```

配合未剥离的 so 定位行号：

```bash
llvm-addr2line -f -C -e <cargo target>/aarch64-linux-android/debug/libdps_engine.so 0x<pc>
```

**③ 引擎退出会把 Activity 一起带走。**

miniquad 的 Android 后端在渲染循环结束时会对 Activity 调 `finish()`（`android.rs` 里那句
`b"finish\0"`）。所以「引擎里任何一个 `?` 提前返回」= 用户看到「闪一下就退出」。
`engine::run()` 的第一行和字体加载之后各有一条 `E/DPS` 日志，排查时先看这两条：

```
E/DPS: engine.run entered: surface ready   ← 渲染线程拿到 Surface、EGL 已建立
E/DPS: engine.run: font loaded             ← 资源读取成功，正式进主循环
E/DPS: engine 退出: 加载 font.ttf 失败      ← 就是它把 Activity 关了
```

`tracing` 在安卓上没有任何输出端，所以 `quad_main` 里的错误必须显式写 logcat，否则全静默。

**④ 大屏 Activity 重建循环（已修，别改回去）。**

早期在 24018RPACC（HyperOS 3 / API 36，屏幕 3048×2032）上，声明成 `resizeableActivity="false"`
会让 MIUI 把我们塞进「兼容窗口 / 小窗」通道，`onCreate` 每秒跑一次、`surfaceCreated` 反复触发。
现在 `MainActivity` **不声明**该属性，并把 `configChanges` 补齐为
`orientation|screenSize|screenLayout|smallestScreenSize|keyboard|keyboardHidden|uiMode|density|navigation|fontScale|locale|layoutDirection`。
编辑器已不再通过 `EditorActivity` 分屏嵌入，这条只需在 `MainActivity` 保持。

### 4.5 引擎必须跑在 Tokio 运行时里，否则「一直转圈」

**症状**：点进谱面后永远停在「正在加载谱面…」，进程还活着、界面不崩、CPU 也不忙。

**根因**：引擎读文件走 `ExternalFileSystem::load_file`，里面是
`tokio::task::spawn_blocking(...).await`。渲染线程是 miniquad 的 executor 驱动的，
**没有 Tokio 运行时上下文**，于是 `spawn_blocking` 直接 panic
（`there is no reactor running, must be called from the context of a Tokio 1.x runtime`）。
这个 panic 顺着协程掀掉整个渲染线程，而进程仍然存活 —— 表现就是转圈不停。

桌面上 `dps-ui` 是靠 `Runtime::enter()` 喂上下文，安卓宿主漏了这一步。

**修法**：`engine.rs::run()` 开头建一个 multi-thread 运行时并 `enter()`：

```rust
let rt = tokio::runtime::Builder::new_multi_thread()
    .worker_threads(2).enable_all().build()?;
let _guard = rt.enter();
```

必须是 `multi_thread`：`current_thread` 的调度器只在 `block_on` 期间被驱动，而我们的
future 是 miniquad 在轮询。

**怎么发现的**：给 `dps` 加了一个 `diag` 通道（函数指针，由 `dps-android` 接到 logcat）、
panic 钩子改成打印 payload 里那句人话 + `文件:行:列`，于是 logcat 里直接出现
`RUST PANIC at DPS/dps/src/fs.rs:372: spawn_blocking called from outside of a runtime`。

### 4.6 噪域掉帧：先换 release，再看低分辨率模式

噪域（block area）是**全屏多趟着色器**：半分辨率掩码重算 → 上传两张整屏 RGBA →
`copy_scene` 降采样 → 位移/火花/岩浆几层叠加。2K 以上的平板（本机 3048×2032）在
debug 构建下必然掉帧，这是主要矛盾。

按这个顺序处理：

1. `--release` + `assembleRelease`（体积也小 15%，见 §4.3）；
2. 还掉帧就在设置里打开 **低分辨率模式**（`lowResolutionMode`）—— 渲染视口减半后再放大，
   帧率大约翻倍，代价是画面变软。谱面不卡就别开。

### 4.7 自动演示与预览

设置页不再提供「自动演示」开关，`autoplay` 由使用场景决定：

- **导出**（`RenderConfigData.exportEngineJson`）：强制 `autoplay = true`、关闭交互，成片里不会出现暂停按钮；
- **预览**（`playEngineJsonFor(..., autoplay = true)`）：自动演示，并传 NaN 播完整谱面，不局限于谱面 info 里的试听区间；
- **手动游玩**：`autoplay = false`，判定宽度 / 判定模式（宽判 / 严判 / 自定义、常规 / 全屏 / 扫键允许）来自设置页「判定机制」，
  通过 `GameSettings.judgeMods()` 写入 `config.mods` 与 `judgeCustomWindows`（`Mods` 是位掩码，引擎反序列化同时接受整数与旗标字符串）。

## 5. 与上游的差异汇总

| 文件 | 改动 |
| --- | --- |
| `DPS/dps/src/core.rs` | `init_assets` 平台隔离；`demux_audio` 改指向 `audio.rs`；导出 `VideoSource`；`diag` 日志通道 + `diag!` 宏；导出目标 `export_target` 等 |
| `DPS/dps/src/core/resource.rs` | `export_target` / `effect_layers` / 导出+累积优先 `keep_target`；加载链路 `diag!` 打点 |
| `DPS/dps/src/scene/game.rs` | `offscreen = exporting \|\| accumulate \|\| chart_target`；导出优先 blit 进导出 FBO；`fixed_time` 导出时钟；`background_dim` 跟随配置；`diag!` 打点 |
| `DPS/dps/src/core/audio.rs` | **新增**，symphonia 解音频 |
| `DPS/dps/src/core/video.rs` | 抽出 `VideoSource` trait + 桌面实现 |
| `DPS/dps/src/core/video_android.rs` | **新增**，MediaCodec 后端 |
| `DPS/dps/src/core/sched.rs` | **新增**，大小核调度 |
| `DPS/dps/src/chart_probe.rs` | **新增**，桌面 / 安卓共用严格谱面校验 |
| `DPS/dps/src/core/appendant.rs` | `DATA_ROOT` + 安卓分支 |
| `DPS/dps/src/core/block_area/...` | 触摸特效照 Phira-Pro：用投影矩阵算 uv |
| `DPS/dps/src/log.rs` | 去掉让安卓编不过的 cfg 门控 |
| `DPS/dps/Cargo.toml` | `prpr-avc` 只在非 Android 依赖；补 `ndk-sys` |
| `DPS/dps-android/**` | **新增**，宿主 crate（JNI、主循环、导出、dpe 工具） |
| `android/**` | 保留新包 `app.DPRecorder.Next` 的 Kotlin 后端（引擎宿主/导出/MediaCodec/存储/工具/编辑器/网络/CLI）；旧 Compose 页面与 Activity 已删除 |
| `DPR/src/android/**` | **新增**，Tauri 2 WebView 移动界面（Vue 3 + Vuetify，含扩展功能页） |
| `DPR/src-tauri/gen/android/**` | **新增**，Tauri Android 工程（新包 `app.DPRecorder.Next` 的 `MainActivity`/`PlayActivity`、`DprBridge.kt`/`DprBridgePlugin.kt`） |
| `command/**` | **新增**，命令行渲染脚本与 Magisk 模块 |
| `.github/workflows/android.yml`、`release.yml` | 改为 Tauri Android 三 ABI 构建与 DPRecorder-Next 命名发布（保留 dps 单测 / CLI 打包） |
| `assets/blockarea/TouchHover.png` | 替换为 Phira-Pro 官方素材 |

## 6. 已知限制

1. **验证范围有限**：主要在 24018RPACC（arm64-v8a / API 36 / HyperOS 3，3048×2032）上验证过，
   另有 `armeabi-v7a` 测试机 `7T641_S75E`。音画同步、判定手感、重特效谱面的帧率尚未系统测过
   （噪域掉帧按 §4.6 处理）。
2. **三 ABI：`arm64-v8a`、`armeabi-v7a`、`x86`**（`x86_64` 暂未出）。
   - `x86` 给模拟器用；导出管线的 RGBA→NV12 在非 aarch64 上走标量实现（NEON 路径仅 aarch64），速度慢一些但结果一致。
   - 噪域播放器依赖的 ffmpeg 二进制只带了 `arm64-v8a` / `armeabi-v7a` 两份，x86 上该功能会提示不支持的 ABI。
3. **视频走 CPU 拷贝**。每帧把 I420 从 Java 堆拷到 native（1080p 约 3MB/帧）。
   背景视频一般 720p 以下够用；要更快得改用 `SurfaceTexture` + `samplerExternalOES`，
   那是另一套渲染管线（引擎现在是三张 Y/U/V 纹理）。
4. **导入支持 zip 与单文件**（`.pez` / `.zip` / `.mcz` / `.pezp` / 分享 / 「用 DPR 打开」），
   目录形式的谱面需要 adb 推进 `Android/data/app.DPRecorder.Next/files/charts/`。
5. **没有做谱面成绩持久化**，结算数据只在内存里。
