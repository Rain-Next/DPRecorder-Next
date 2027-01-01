# DPRecorder-Next

**Phigros / RPE 谱面渲染器**[DaogeMM/DPRecorder](https://github.com/DaogeMM/DPRecorder) 的移植与扩展分支

> 由 **RainSpace**（[@RainSapce](https://github.com/RainSapce)）维护。桌面端跟随上游同步，并新增 Android 端、网上渲染与多平台打包。
> 贡献者 / AI 代理指南见 [`docs/AGENT.md`](docs/AGENT.md)，Android 细节见 [`android/README.md`](android/README.md)，代码谱系与致谢见 [`NOTICE`](NOTICE.md)。

> [!WARNING]
> **本项目是 vibe coding 的产物。** 代码、文档与重构大量由 AI 生成 ，人类作者负责需求、决策与验收。AI 输出**可能包含错误、过时或不安全的内容**，一切以仓库代码和本机实测为准；构建、提交、再分发前请自行审查与测试。完整声明见 [`NOTICE`](NOTICE.md) 第 1 节。


## 主要功能

- **渲染 / 批量 / 任务**：谱面信息、分辨率与帧率（最高 8K / 240fps）、编码器与质量、抗锯齿、皮肤与资源包、噪域、判定线 / 按键渲染、音频混音与响度、渲染起始 / 结束时间、谱面修改（扫线式 / 旋转式等）与 Riztime 合并。
- **编辑器（Editor）**：编辑窗口、谱面修改、分数计算器、噪域播放器、Malody / Berry / Pjsk 导入、Riztime 合并。
- **Android 端**：Tauri 2 + Vue 3 + Vuetify（WebView）移动界面，复用桌面 DPR 的渲染 / 任务 / 设置 / 编辑工具页面并做触控适配；继续使用原 Kotlin 后端（新包名 `app.DPRecorder.Next`）与同一套 `DPS` 引擎（JNI），三 ABI（`arm64-v8a` / `armeabi-v7a` / `x86`），支持导出、命令行渲染（`command/`）。
  - 设置页内置「开发者选项」分组（总开关 + 详细日志 / 调试项 / 游玩按钮 / 性能覆盖层 / 详细性能 / 慢帧告警 / 命令耗时日志 / 禁用动画 / 布局边界 / 栅格 / 清空界面记忆），也可在任意页面 1.2 秒内连续点击屏幕左上角 5 次打开完整覆盖层面板（含复制设备信息）。
  - 安卓返回键 / 手势返回走 WebView 历史栈（工具面板、编辑器、工具页可逐级返回）；「关于」页展示 Android 移植作者 XylosK14 与原作者 DaogeMM 及致谢。
- **Extender（顶栏第三部分）**：集中放置「网上渲染」「集群渲染」，侧栏固定显示这两个入口；服务启停仍在各自功能页内。
- **网上渲染（链接分享 + LocalSend 并存）**：
  - **链接分享**：桌面端与 Android 端都可作为服务端（默认端口 `1016`），生成带随机令牌的局域网链接 `http://<主机IP>:1016/s/<token>`；同一 WiFi 下任意浏览器打开链接（Vue 3 + Vuetify 分享页）上传谱面 → 自动渲染 → 直接下载成片，无需安装客户端；刷新链接使旧链接立即失效。
  - **LocalSend 协议**：桌面端作为服务端（UDP 组播 `224.0.0.167:53317` 发现），接收局域网设备发来的 `.pez` / `.zip` / `.json` / `.pec`，可自动渲染并回传成片；Android 端也可作为发送端选择谱面 → 发送到电脑 → 接收回传的成片（保存到 `/sdcard/Android/data/app.DPRecorder.Next/files/video`）。
- **集群渲染**：
  - 桌面端（Windows / macOS / Linux）「集群渲染」页可作主节点（HTTP 默认端口 `1017`）：添加谱面任务后自动分发给局域网内多个工作节点，节点失联 30 秒任务重新排队（最多 3 次），成片回传后汇总到输出目录；
  - 桌面端与 Android 端都可作为工作节点：连接主节点 → 拉取任务 → 下载谱面 → 本机引擎渲染 → 上传成片（Android 在「网上渲染」页底部的「集群渲染（作为工作节点）」区块连接）。

## 下载安装

- **Android**：在 [Releases](https://github.com/RainSapce/DPRecorder-Next/releases) 下载最新的 `DPRecorder-Next-vX.Y.Z-android-triple-abi.apk`（三 ABI，debug 签名，侧载测试用）。
- **桌面端**：在 Actions 的 `debug` 工作流（推送 main 触发）或各平台工作流手动运行的 artifact 下载：
  - Linux x64：`DPRecorder-Next-linux-x64`（deb / rpm / AppImage / tar.gz / Arch pacman `.pkg.tar.zst`）
  - macOS（仅 Apple Silicon）：`DPRecorder-Next-macos-arm64`（dmg）
  - Windows x64：`DPRecorder-Next-windows-x64`（NSIS 安装包）
  - iOS / iPadOS（arm64）：`DPRecorder-Next-ios-arm64`（未签名 IPA，需自行重签；由 `ios.yml` / `release` 构建）

## 目录

| 路径 | 作用 |
| --- | --- |
| `DPS/` | 引擎（Rust）6 个 crate：`dps` 核心库、`dps-android`（Android 宿主 + JNI）、`dps-ui`、`dps-main`、`prpr-avc`、`prpr-pbc` |
| `DPR/` | 桌面端与 Android 共用（Tauri 2 + Vue 3 + Vuetify）：`DPR/src/` 为桌面界面，`DPR/src/android/` 为 Android 移动界面，`DPR/src-tauri/` 为 Rust 壳；`DPR/src-tauri/gen/android/` 为 Android Tauri 工程 |
| `android/` | Android Kotlin 后端（包 `app.DPRecorder.Next`：引擎宿主 / 导出队列 / MediaCodec / SAF / CLI / 网络 / 工具 / 编辑器导出）与引擎原生库产出目录；旧 Compose 界面已删除 |
| `command/` | 命令行说明（桌面端 `DPRecorder-Next` 的 command 模式 + Android `dpr` 脚本），见 [`command/README.md`](command/README.md) |
| `assets/` | 运行资源真源（Android 构建时由 Gradle 任务 `syncEngineAssets` 平铺进 APK；iOS 以 folder reference 打进 `.app`） |
| `DPRecorder.xcodeproj`、`DPRecorder.app/Info.plist`、`xcode/` | iOS / iPadOS 工程（GLKView + OpenGL ES，DPS 游玩/预览）；`xcode/LocalSigning.xcconfig` 本机签名配置不入库 |
| `docs/` | [`docs/AGENT.md`](docs/AGENT.md)（贡献者指南）、[`docs/rpen-rendering.md`](docs/rpen-rendering.md)（RPEN 噪域与渲染） |
| `NOTICE`、`LICENSES/` | 代码谱系、第三方出处、许可与致谢 |

## 从源码构建

### Android

需要 JDK 21、Android SDK（`platforms;android-36`、build-tools 36.x）、NDK r29、`cargo-ndk`、Node.js 22 + pnpm 11，以及 Rust 目标 `aarch64-linux-android` / `armv7-linux-androideabi` / `i686-linux-android`。

- **CI（推荐）**：推送到 `main` 自动触发 `.github/workflows/debug.yml`（四平台 debug 构建），Android 产物为 artifact `DPRecorder-Next-<run_number>-triple-abi`（由 Tauri Android 工程产出的三 ABI APK，debug 签名）；发版用 `release.yml`。
- **发布**：推送 `v*` 标签，或手动运行 `release` 工作流并填 tag，生成 Release 并上传 APK 与 Android CLI 包。发版前同步根 `Cargo.toml` 的 `[workspace.package] version` 与 `DPR/src-tauri/gen/android/app/build.gradle.kts` 的 `versionName` / `versionCode`。
- **本地构建**：

```bash
# 1) 前端依赖
pnpm --dir DPR install
# 2) 引擎三 ABI 原生库（落在 android/app/src/main/jniLibs，Gradle 会一并打包）
for abi in arm64-v8a armeabi-v7a x86; do
  cargo ndk -t "$abi" -o android/app/src/main/jniLibs build -p dps-android --release
done
# 从同一 NDK sysroot 拷 libc++_shared.so 到各 ABI 目录（缺了会一打开就闪退）
# 3) Tauri Android 打包（Gradle 同时编译 android/ 下的新包 Kotlin 后端与 Vue 前端）
cd DPR
export JAVA_HOME=/path/to/jdk21 ANDROID_HOME=/path/to/android-sdk NDK_HOME=/path/to/ndk
pnpm exec tauri android build --debug --apk --target aarch64 armv7 i686
# 产物: DPR/src-tauri/gen/android/app/build/outputs/apk/.../*.apk
```

只检查前端/类型可跑 `pnpm --dir DPR build:android`。也可用 `android/build-native.sh`（Windows 为 `build-native.ps1`）一键编译原生库。首次构建的依赖重写、已知限制与排查见 [`android/README.md`](android/README.md)。

### 桌面端

支持 **Windows 10/11 x64**、**macOS（仅 Apple Silicon / arm64）**、**Linux x86_64**。需要 Rust、Node.js 20.19+ / 22.12+、pnpm，以及 `prpr-avc` 的 FFmpeg 静态库；Windows 另需 MSVC 工具链与 WebView2 Runtime，Linux 需 WebKitGTK 4.1 / GTK3 / ALSA 等开发包。

- **CI**：
  - `.github/workflows/debug.yml`：推送 `main` / 手动 → 调用 `android.yml`、`linux.yml`、`macos.yml`、`windows.yml`（reusable workflow）构建四平台 debug 版本，artifact 名带 `-debug` 后缀（Android 仍为 `DPRecorder-Next-<run_number>-triple-abi`，由 Tauri Android 工程产出）
  - `.github/workflows/release.yml`：推 `v*` 标签 / 手动填 tag → 构建四平台 release 版本并发布 GitHub Release（APK + CLI zip、Windows NSIS、Linux deb/rpm/AppImage/tar.gz/Arch pacman、macOS dmg）
  - 平台工作流也可单独手动运行：`linux.yml` → `DPRecorder-Next-linux-x64`（deb / rpm / AppImage / tar.gz / Arch pacman）、`macos.yml` → `DPRecorder-Next-macos-arm64`（`macos-13` 交叉编译 `aarch64-apple-darwin`，dmg）、`windows.yml` → `DPRecorder-Next-windows-x64`（NSIS）
- **FFmpeg 静态库**：从 [prpr-avc-ffmpeg](https://github.com/TeamFlos/prpr-avc-ffmpeg/releases/latest) 下载对应 `<target>.tar.gz`，解压 `libav*.a` / `libsw*.a` 到 `DPS/prpr-avc/static-lib/<target>/`。
- **本地构建**：

```bash
pnpm --dir DPR install
cd DPR
pnpm exec tauri build                                   # 本机平台
pnpm exec tauri build --target aarch64-apple-darwin --bundles app,dmg    # macOS arm64
pnpm exec tauri build --target x86_64-unknown-linux-gnu --bundles deb,appimage
pnpm exec tauri build --target x86_64-pc-windows-msvc --bundles nsis
```

- **下载 / 产物**：`ios.yml`（可手动或由 `release.yml` 调用）→ `DPRecorder-Next-ios-arm64`（`DPRecorder-Next-ios-arm64.ipa`，未签名，自行用 AltStore / Sideloadly 等重签安装）；`debug` 时为 `DPRecorder-Next-ios-arm64-debug`。
- **iOS / iPadOS**：
  - `.github/workflows/ios.yml` 在 macOS runner 上走 Tauri 2 iOS：`pnpm tauri ios init --ci` → `pnpm tauri ios build --target aarch64 --no-sign --ci`（需要 Xcode + xcodegen / cocoapods），IPA 输出到 `DPR/src-tauri/gen/apple/build`。
  - 另附独立 `DPRecorder.xcodeproj`（参考 [Phira-Pro](https://github.com/Phira-Pro/Phira-Pro) 的 Xcode 工程，编译 `dps-main` 的 DPS 游玩/预览：scheme `DPRecorder`，`TARGETED_DEVICE_FAMILY = 1,2`，`DPRecorder.app/Info.plist` 横屏 / 后台音频 / 文件共享 / `CADisableMinimumFrameDurationOnPhone`，`xcode/` 为 xcconfig 与 LaunchScreen）。
  - 引擎 iOS 生命周期按 Phira-Pro 修复（`DPS/vendor/prpr-miniquad/src/native/ios.rs`）：`UIPasteboard` 剪贴板、进后台暂停 `GLKViewController`、回前台恢复并重新请求 120Hz。
- **iOS 本地构建**（需要 macOS + Xcode + pnpm）：

```bash
# 1) FFmpeg 静态库（iOS arm64）
TARGET=aarch64-apple-ios; DEST="DPS/prpr-avc/static-lib/$TARGET"; mkdir -p "$DEST" /tmp/fflibs
curl -fsSL -o /tmp/fflibs/ff.tar.gz "https://github.com/TeamFlos/prpr-avc-ffmpeg/releases/latest/download/${TARGET}.tar.gz"
tar -xzf /tmp/fflibs/ff.tar.gz -C /tmp/fflibs
find /tmp/fflibs -type f \( -name '*.a' -o -name '*.lib' \) -exec cp {} "$DEST"/ \;
rustup target add aarch64-apple-ios
# 2) Tauri iOS 未签名构建（与 ios.yml 相同）
cd DPR && pnpm install --frozen-lockfile && node scripts/build-before-tauri.mjs
pnpm exec tauri ios init --ci && pnpm exec tauri ios build --target aarch64 --no-sign --ci
```

- **运行时 FFmpeg**：渲染成片需要 ffmpeg 可执行文件；Windows 可在设置页一键下载，macOS / Linux 请自行安装（`brew install ffmpeg` / `apt install ffmpeg`）或放到程序目录旁。
- **命令行**：`DPRecorder-Next --render -i <谱面> -o <输出>`，另有 `--batch <目录>` / `--watch <目录>` / `--json` / `--skip-existing` 等，详见 [`command/README.md`](command/README.md)。
- 完整步骤（wasm 引擎、命令行参数、平台配置拆分）见 [`docs/AGENT.md`](docs/AGENT.md#桌面端)。

## 许可与反馈

- 以 [GNU GPL-3.0](LICENSE) 发布；逐项出处、版权与致谢见 [`NOTICE`](NOTICE.md)，第三方许可证见 [`LICENSES/`](LICENSES/)。
- Android 端的移动界面与触控适配参考了 **[XylosK14/DPRecorder-Android](https://github.com/XylosK14/DPRecorder-Android)** 的移植实现，感谢其工作。
- 「网上渲染」的 LocalSend 协议实现（`DPR/src-tauri/src/netrender.rs`、Android `net/NetRenderClient.kt`）按 **Apache-2.0** 授权（协议来自 [localsend/localsend](https://github.com/localsend/localsend)，原文见 [`LICENSES/Apache-2.0.txt`](LICENSES/Apache-2.0.txt)），并入本仓库后整体按 GPL-3.0 分发。
- **非官方**：与 Pigeon Games（Phigros）、TeamFlos（Phira）、Mojang AB / Microsoft 均无任何隶属、授权或赞助关系；相关游戏名与商标归各自权利人。请勿用它伪造游玩成绩或官方内容。
- 问题与建议请在本仓库开 [Issue](https://github.com/RainSapce/DPRecorder-Next/issues)；桌面端上游问题请找 [DaogeMM/DPRecorder](https://github.com/DaogeMM/DPRecorder)。

界面与配置项仍在变动，细节一律以代码与实测为准。
