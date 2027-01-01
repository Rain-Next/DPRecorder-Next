# DPRecorder-Next

**Phigros / RPE 谱面渲染器**，[DaogeMM/DPRecorder](https://github.com/DaogeMM/DPRecorder) 的 fork 与扩展分支。

> 由 [Rain-Next](https://github.com/Rain-Next) 维护，仓库位于 [Rain-Next/DPRecorder-Next](https://github.com/Rain-Next/DPRecorder-Next)。桌面端跟随上游同步，本仓库新增 Android 端、iOS / iPadOS、网上渲染、集群渲染与多平台打包。

> [!WARNING]
> **本项目是 vibe coding 的产物。** 代码、文档、重构与整合大量由 AI 生成 —— 用的是 **DeepSeek V4.1 Flash**（DeepSeek 官方 API，模型 id `deepseek-flash`），人类作者负责提需求、做决定与验收。AI 输出**可能包含错误、过时或不安全的内容**，一切以仓库里的代码和你在本机的实测结果为准；构建、提交、再分发之前请自行审查与测试。完整声明见 [`NOTICE.md`](NOTICE.md) 第 1 节。

| 路径 | 作用 |
| --- | --- |
| `DPS/` | 引擎与播放器：`dps`（核心库）、`dps-ui`（macroquad 界面，iOS 独立工程用）、`dps-main`（瘦入口 exe，桌面 command 模式与 iOS 游玩）、`prpr-avc`（音视频编解码 / FFmpeg）、`prpr-pbc`（谱面格式转换 CLI）、`dps-android`（Android 宿主 + JNI，编出 `libdps_engine.so`）；`vendor/` 为 macroquad / miniquad / sasa 三个 fork |
| `DPR/` | Tauri 2 + Vue 3 + Vuetify 前端，桌面端与 Android 共用：`DPR/src/` 桌面界面（顶栏 `Render` / `Editor` / `Extender`）、`DPR/src/android/` Android 移动界面、`DPR/share/` 浏览器分享页；`DPR/src-tauri/` 是 Rust 后端（crate `dpr`，exe `DPRecorder-Next`，编辑器的预览窗口也由它拉起，代码在 `src/dpe/`）；`DPR/src-tauri/gen/android/` 是 Android Tauri 宿主工程 |
| `android/` | Android Kotlin 后端（包 `app.DPRecorder.Next`）：引擎宿主、导出队列、MediaCodec、音频混音、SAF / 存储、CLI 桥、网上渲染发送端 / 分享服务、集群工作节点、编辑器导出；旧 Jetpack Compose 界面已删除 |
| `command/` | 命令行：桌面端 `DPRecorder-Next` 的 command 模式说明 + Android `dpr` 脚本（`build.sh` / `install.sh` / `magisk/`） |
| `assets/` | 随仓库分发的运行资源（默认皮肤、字体、音效、图标），也是唯一真源：Android 由 Gradle 任务 `syncEngineAssets` 平铺进 APK，iOS 以 folder reference 打进 `.app` |
| `DPRecorder.xcodeproj`、`DPRecorder.app/Info.plist`、`xcode/` | 独立 iOS / iPadOS 工程（wgpu + Metal，CAMetalLayer + CADisplayLink，DPS 游玩 / 预览）；`xcode/LocalSigning.xcconfig` 本机签名配置不入库 |
| `docs/` | [`docs/AGENT.md`](docs/AGENT.md)（贡献者与 AI 代理指南）、[`docs/rpen-rendering.md`](docs/rpen-rendering.md)（RPEN 噪域 / 渲染改动表） |
| `Cargo.toml` | 工作区根：`DPS/` 的 crate + `DPR/src-tauri` |
| `NOTICE.md`、`LICENSES/` | 代码谱系、第三方出处、许可与致谢 |

## fork 网络

```text
Phigros（Pigeon Games，闭源游戏）—— 谱面格式与素材被非官方引用
└─ Phira（TeamFlos，GPL-3.0，prpr 引擎）
   ├─ phira-render（TeamFlos，Apache-2.0，Phira 谱面渲染器）
   │  └─ Phi-Recorder（2278535805，GPL-3.0）
   │     └─ DPR/   ← 桌面渲染器，整个目录是它的 fork
   ├─ phire（2278535805，GPL-3.0；crate 原名 phire / phire-ui）
   │  └─ DPS/   ← 引擎，整个目录是它的 fork
   └─ Phira-Pro（Phira-Pro，GPL-3.0）
      ├─ DPS/dps/src/core/block_area/   ← 噪域（blockArea）实现，逐字移植
      └─ DPRecorder.xcodeproj、DPS/vendor/prpr-miniquad/src/native/ios.rs   ← iOS 工程与生命周期参考

DaogeMM/DPRecorder（GPL-3.0）—— 本仓库的 fork 来源，桌面端跟随它同步
└─ DPRecorder-Next（本仓库，Rain-Next/DPRecorder-Next，GPL-3.0）
   ├─ android/、DPS/dps-android/、DPR/src-tauri/gen/android/   ← Android 端（Kotlin 后端 + Tauri 界面）
   ├─ DPR/src-tauri/src/netrender.rs、DPR/share/、DPR/src-tauri/src/cluster.rs   ← 网上渲染（链接分享 + LocalSend）、集群渲染
   ├─ DPRecorder.xcodeproj、xcode/   ← iOS / iPadOS 独立工程（参考 Phira-Pro）
   └─ command/   ← 桌面 command 模式说明 + Android CLI 脚本

RE:CH-RZL-RUST（CHCAT1320，MIT，Rizline 播放器 / 离线渲染器，不在这条谱系上）
└─ DPS/dps/src/rizline/   ← Rizline 谱面的判定线、按键与演出，逐行移植

Mil-Recorder（Maturing-Etern，GPL-3.0，基于 easy-phi 的 Milthm 渲染器，不在这条谱系上）
└─ DPS/dps/src/scene/game.rs 的 Milthm UI   ← HUD、判定线、命中特效与背景处理照它改写

PhiZone/player（MPL-2.0，不在上面这条谱系上）
└─ DPS/dps/src/core/shaders/   ← 10 个基础片段着色器逐字取自 static/game/shaders/

LocalSend（Tien Nam Do，Apache-2.0，局域网文件传输）
└─ DPR/src-tauri/src/netrender.rs、DPR/share/、android/.../net/NetRenderClient.kt / ShareServer.kt   ← 按 LocalSend v2 协议独立实现「网上渲染」
```

逐项出处、许可证与致谢见 [`NOTICE.md`](NOTICE.md)；第三方许可证原文见 `LICENSES/`。

## 主要功能

- **渲染 / 批量 / 任务（Render）**：谱面信息、分辨率与帧率（最高 8K / 240fps）、编码器与质量、抗锯齿、皮肤与资源包、噪域、判定线 / 按键渲染、音频混音与响度、起止时间、谱面修改（扫线式 / 旋转式等）与 Riztime 合并。
- **编辑器（Editor）**：谱面编辑、谱面修改、分数计算器、噪域播放器、Malody / Berry / Pjsk 导入、Riztime 合并。
- **Extender（顶栏第三部分）**：集中放特色功能入口（侧栏固定显示），服务启停在各功能页内。
  - **网上渲染**（端口 `1016`，链接分享与 LocalSend 并存）：
    - *链接分享*：桌面端与 Android 端都可作服务端，生成带随机令牌的局域网链接 `http://<主机IP>:1016/s/<token>`；同一 WiFi 下任意浏览器打开（Vue 3 + Vuetify 分享页）上传谱面 → 自动渲染 → 直接下载成片，无需安装客户端；刷新链接让旧链接立即失效。
    - *LocalSend 协议*：桌面端作服务端（UDP 组播 `224.0.0.167:53317` 发现），接收 `.pez` / `.zip` / `.json` / `.pec`，可自动渲染并回传成片；Android 端也可作发送端，选谱面 → 发到电脑 → 收成片（存到 `files/video`）。
  - **集群渲染**：桌面端（Windows / macOS / Linux）可作主节点（HTTP 默认端口 `1017`），添加谱面任务后自动分发给局域网内工作节点；节点失联 30 秒任务重排（最多 3 次），成片回传后汇总到输出目录。桌面端与 Android 端都可作工作节点（Android 在「网上渲染」页底部「集群渲染（作为工作节点）」区块连接）。
- **Android 端**：界面为 Tauri 2 + Vue 3 + Vuetify（WebView），复用桌面页面并做触控适配；后端沿用 `android/` 的 Kotlin 与同一套 `DPS` 引擎（JNI，`libdps_engine.so`），三 ABI（`arm64-v8a` / `armeabi-v7a` / `x86`），输出目录统一在 `/sdcard/Android/data/app.DPRecorder.Next/files/{token,video,chart}`，支持导出与 `command/` 命令行渲染（无需 root / Magisk）。设置页「开发者选项」含详细日志 / 调试项 / 游玩按钮 / 性能覆盖层 / 详细性能 / 慢帧告警 / 命令耗时日志 / 禁用动画 / 布局边界 / 栅格 / 清空界面记忆，并可复制设备信息；「关于」页致谢 Android 移植作者 XylosK14 与原作者 DaogeMM。
- **iOS / iPadOS**：`ios.yml` 用 `xcodebuild` 构建独立 `DPRecorder.xcodeproj` 的 DPS 原生工程并导出未签名 IPA（`dps-main` + wgpu/Metal：`CAMetalLayer` 承载画面，`CADisplayLink` 驱动主线程帧循环；`load_file` 从 app bundle 的 resourcePath 读取 `assets/...` 子目录；进入后台先同步暂停引擎再停显示链路，回前台先恢复显示链路再恢复引擎）。旧 Tauri 2 WebView 壳不再由 CI 构建：它复用桌面 `desktop.rs`，依赖 `current_exe()` 子进程做预览/导出，在 iOS 沙盒中不可用。
- **平台化版本号**：Android 显示 `1.4.7-android`（`versionName`），Windows 显示 `1.4.7-windows`，macOS 显示 `1.4.7-macos`，Linux 按实际包形态显示 `1.4.7-linux-deb` / `-rpm` / `-appimage` / `-pacman` / `-tar.gz`。

## 下载安装

- **Android**：在 [Releases](https://github.com/Rain-Next/DPRecorder-Next/releases) 下载最新的 `DPRecorder-Next-vX.Y.Z-android-triple-abi.apk`（三 ABI，debug 签名，侧载测试用）；CLI 包为 `DPRecorder-Next-cli-<TAG>.zip` 与 `DPRecorder-Next-cli-magisk-<TAG>.zip`。
- **桌面端**：在 Actions 的 `debug` 工作流（推送 `main` 触发）或各平台工作流手动运行的 artifact 下载：
  - Windows x64：`DPRecorder-Next-windows-x64`（NSIS 安装包 `*setup.exe`）
  - Linux x64：`DPRecorder-Next-linux-x64`（deb / rpm / AppImage / tar.gz / Arch pacman `.pkg.tar.zst`）
  - macOS（仅 Apple Silicon）：`DPRecorder-Next-macos-arm64`（dmg）
- **iOS / iPadOS**：`ios.yml`（可手动或由 `release.yml` 调用）构建 `DPRecorder.xcodeproj` 的 Metal 工程，产出 `DPRecorder-Next-<版本>-ios-arm64-unsigned.ipa`（未签名，自行用 AltStore / Sideloadly 等重签安装）。

## 构建方式

### 桌面端（Windows 10/11 x64、macOS Apple Silicon、Linux x86_64）

需要 Rust、Node.js 20.19+ / 22.12+ + pnpm；Windows 另需 MSVC Build Tools 与 WebView2 Runtime，Linux 需 WebKitGTK 4.1 / GTK3 / ALSA 等开发包。**出片**用的 `ffmpeg.exe` 不用预装：Windows 设置页可一键下载（macOS / Linux 请自行安装 `ffmpeg` 或放到程序目录旁）。初次构建按顺序走：

1. **FFmpeg 静态库**（`prpr-avc` 链接用，仓库不带）：到 [prpr-avc-ffmpeg](https://github.com/TeamFlos/prpr-avc-ffmpeg/releases/latest) 下载对应 `<target>.tar.gz`（`x86_64-pc-windows-msvc` / `aarch64-apple-darwin` / `x86_64-unknown-linux-gnu`），把里面的 `libav*.a` / `libsw*.a` 解压到 `DPS/prpr-avc/static-lib/<target>/`。Windows 该目录已带 `z.lib`（缺了链接器报 `LNK1181`）；想换自己编的一套就设 `PRPR_AVC_LIBS` 指向那个目录。新版静态库若移除了 `swr_alloc_set_opts`（`LNK2019`），需改用 `swr_alloc_set_opts2` 或固定旧版库。
2. **前端依赖**：`pnpm --dir DPR install`（只需一次）。
3. **网页版引擎**（编辑器预览用，产物不进仓库）：`powershell -NoProfile -ExecutionPolicy Bypass -File DPR\public\player\build.ps1`（Linux/macOS 用 `DPS/build_wasm.sh`）。需要 `rustup target add wasm32-unknown-unknown` 与 `cargo install wasm-bindgen-cli --version 0.2.129`（与 `Cargo.lock` 的 `wasm-bindgen` 一致）。

```powershell
cd <仓库根>

.\run_recorder.bat              # 开发模式启动记录器（等价于在 DPR\ 里 cargo tauri dev）
.\run_simulator.bat             # 开发模式启动引擎独立界面（cargo run -p dps-main）

cd DPR
cargo tauri build               # 出安装包 → <仓库根>\target\release\bundle\
cargo tauri build --bundles nsis                                                    # Windows NSIS 安装包
cargo tauri build --bundles deb,rpm,appimage,tar.gz                                 # Linux（Arch pacman 包由 linux.yml 额外生成）
cargo tauri build --target aarch64-apple-darwin --bundles app,dmg                   # macOS arm64
```

- 只编 Rust 后端：`cargo build -p dpr` → `target/debug/DPRecorder-Next.exe`；无界面渲染：`DPRecorder-Next.exe --render -i <谱面.pez|.json> -o <输出目录>`；批量 / 监视：`--batch <目录>` / `--watch <目录>`；另有 `--preview` / `--play` / `--tweakoffset` / `--json` / `--skip-existing` / `--version`，详见 [`command/README.md`](command/README.md)。
- 预览窗口：`cargo build -p dpr` 之后由界面里的「预览」拉起（入口是 `DPRecorder-Next.exe dpe-preview --input <谱面>`）。
- `cargo build -p dpr` 默认是 dev 形态（不把前端打进 exe，加载 `devUrl`，要配合 `pnpm dev`）；正式形态带 `--features custom-protocol`，`cargo tauri build` 就是。改过前端要先 `pnpm build` 才会进 exe。
- 打包资源清单按平台拆在 `tauri.windows.conf.json` / `tauri.macos.conf.json` / `tauri.linux.conf.json`；macOS 用户数据在 `~/Library/Application Support/app.DPRecorder.Next`。
- `target/` 默认在仓库根、已被 `.gitignore` 排除；DPR 的运行时工作目录跟着 exe 走（`assets/`、`config.toml`、`appendant/`、`output/`、`logs/` 等都在 exe 旁边）。
- 完整细节（wasm 引擎、命令行参数、检查清单）见 [`docs/AGENT.md`](docs/AGENT.md#桌面端)。

**CI / 发布**：`.github/workflows/debug.yml`（推送 `main` / 手动）调用 `android.yml`、`linux.yml`、`macos.yml`、`windows.yml` 构建 debug 版本；`ios.yml` 可手动运行或由 `release.yml` 调用，构建的是独立的 `DPRecorder.xcodeproj` Metal 工程；`release.yml`（`v*` 标签 / 手动填 tag）构建五平台 release 并发布 GitHub Release（APK + CLI zip、Windows NSIS、Linux deb / rpm / AppImage / tar.gz / Arch pacman、macOS dmg、iOS 未签名 IPA）。各平台工作流也可单独手动运行。

### Android

需要 JDK 21、Android SDK（`platforms;android-36`、`build-tools;36.x`）、NDK r29、`cargo-ndk`、Node.js 22 + pnpm，以及 Rust 目标 `aarch64-linux-android` / `armv7-linux-androideabi` / `i686-linux-android`。

```bash
# 1) 前端依赖
pnpm --dir DPR install
# 2) 引擎三 ABI 原生库（落在 android/app/src/main/jniLibs，Gradle 会一并打包）
for abi in arm64-v8a armeabi-v7a x86; do
  cargo ndk -t "$abi" -o android/app/src/main/jniLibs build -p dps-android --release
done
# 从同一 NDK sysroot 拷 libc++_shared.so 到各 ABI 目录（缺了会一打开就闪退）
# 3) Tauri Android 打包（beforeBuildCommand 跑 build:android：type-check + build-only:android + build:share）
cd DPR
export JAVA_HOME=/path/to/jdk21 ANDROID_HOME=/path/to/android-sdk NDK_HOME=/path/to/ndk
pnpm exec tauri android build --debug --apk --target aarch64 armv7 i686
# 产物: DPR/src-tauri/gen/android/app/build/outputs/apk/.../*.apk
```

只检查前端 / 类型可跑 `pnpm --dir DPR build:android`；也可用 `android/build-native.sh`（Windows 为 `build-native.ps1`）一键编译原生库，Kotlin 后端可单独用 `android/gradlew` 编译验证。首次构建的依赖重写、已知限制与排查见 [`android/README.md`](android/README.md)。发版前同步根 `Cargo.toml` 的 `[workspace.package] version`、`DPR/src-tauri/gen/android/app/tauri.properties` 的 `tauri.android.versionName`、`android/app/build.gradle.kts` 的 `versionName` / `versionCode`。

### iOS / iPadOS

- **独立 Xcode 工程**（DPS 游玩 / 预览，`ios.yml` 与发布用）：scheme `DPRecorder`，Bundle ID `app.DPRecorder.Next`，`TARGETED_DEVICE_FAMILY = 1,2`（iPhone + iPad），`DPRecorder.app/Info.plist`（横屏 / 后台音频 / 文件共享 / `CADisableMinimumFrameDurationOnPhone`），`xcode/` 放 xcconfig 与 LaunchScreen；构建阶段调用 `cargo build -p dps-main --bin DPRecorder-Next --target aarch64-apple-ios`，并把根 `assets/` 以 folder reference 打进 `.app`。
- **旧 Tauri iOS 壳**：`DPR/src-tauri` 仍保留桌面/Android 代码，但 iOS 端不再由 CI 构建；`dpr` 在 `target_os = "ios"` 下会直接 `compile_error!` 防止误出不可用 IPA。Tauri iOS 复用 `desktop.rs`，预览/渲染/导出依赖 `std::env::current_exe()` 启动子进程，在 iOS app 沙盒内不可用；如需 iOS 端请走上面的 Metal 工程。

```bash
# 1) FFmpeg 静态库（iOS arm64）
TARGET=aarch64-apple-ios; DEST="DPS/prpr-avc/static-lib/$TARGET"; mkdir -p "$DEST" /tmp/fflibs
curl -fsSL -o /tmp/fflibs/ff.tar.gz "https://github.com/TeamFlos/prpr-avc-ffmpeg/releases/latest/download/${TARGET}.tar.gz"
tar -xzf /tmp/fflibs/ff.tar.gz -C /tmp/fflibs
find /tmp/fflibs -type f \( -name '*.a' -o -name '*.lib' \) -exec cp {} "$DEST"/ \;
rustup target add aarch64-apple-ios
# 2) xcodebuild 构建未签名 Metal IPA（与 ios.yml 相同；也可直接打开 Xcode Run）
xcodebuild -project DPRecorder.xcodeproj -scheme DPRecorder -configuration Release \
  -sdk iphoneos -destination 'generic/platform=iOS' \
  -derivedDataPath target/ios-xcodebuild \
  CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY="" build
# 从 target/ios-xcodebuild/Build/Products/Release-iphoneos/DPRecorder-Next.app 打包 Payload/*.app 即可
# 3) 真机安装需复制 xcode/LocalSigning.xcconfig.example → xcode/LocalSigning.xcconfig 填 Team 后重签
```

## 许可与出处

- 整体以 [GNU GPL-3.0](LICENSE) 发布；逐项出处、版权与致谢见 [`NOTICE.md`](NOTICE.md)，第三方组件与依赖的许可证见 [`LICENSES/`](LICENSES/)、[`Cargo.lock`](Cargo.lock)、[`DPR/pnpm-lock.yaml`](DPR/pnpm-lock.yaml)。
- Android 端的移植实现参考了 **[XylosK14/DPRecorder-Android](https://github.com/XylosK14/DPRecorder-Android)**，感谢其工作。
- 「网上渲染」按 **Apache-2.0** 实现 LocalSend v2 协议（协议来自 [localsend/localsend](https://github.com/localsend/localsend)，原文见 [`LICENSES/Apache-2.0.txt`](LICENSES/Apache-2.0.txt)），并入本仓库后整体按 GPL-3.0 分发。
- **非官方**：与 Pigeon Games（Phigros）、TeamFlos（Phira）、Mojang AB / Microsoft 均无任何隶属、授权或赞助关系；相关游戏名与商标归各自权利人。请勿用它伪造游玩成绩或官方内容。

界面与配置项仍在变动，细节一律以代码与实测为准。问题与建议请在本仓库开 [Issue](https://github.com/Rain-Next/DPRecorder-Next/issues)；桌面端上游问题请找 [DaogeMM/DPRecorder](https://github.com/DaogeMM/DPRecorder)。
