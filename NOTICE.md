# NOTICE —— AI 生成警告、出处、许可与致谢

本文件说明 DPRecorder-Next（本仓库，`Rain-Next/DPRecorder-Next`，[DaogeMM/DPRecorder](https://github.com/DaogeMM/DPRecorder) 的 fork）的**开发方式（AI 生成）**、**代码谱系**、**第三方素材归属**与**致谢**。**GitHub 上的上游仓库才是权威来源**，本文件只是索引；继承自上游的声明仍然有效。

## 1. 开发方式 —— AI 生成警告（先读这一节）

**本项目大量使用 AI 生成代码。** 源码、文档、重构与整合有相当一部分由 **DeepSeek 大模型**辅助制作，具体模型为 **DeepSeek V4.1 Flash**（DeepSeek 官方 API，模型 id `deepseek-flash`）：人类作者负责提出需求、做决定与验收，模型负责输出实现与文字。

- 模型输出**可能包含错误、过时或不安全的内容**，任何结论请以**仓库里的代码**与**你在本机的实测结果**为准；
- 构建、提交与再分发之前请自行审查和测试，不要因为「看起来能跑」就假定它正确；
- 若你在此基础上继续二次开发，建议一并保留这份声明。

## 2. 代码出处

| 本仓库部件 | 直接上游 | 许可证 |
| --- | --- | --- |
| `DPR/`、`DPS/` 及仓库原有文件（本仓库继承自） | [DaogeMM/DPRecorder](https://github.com/DaogeMM/DPRecorder) —— 本仓库是它的 fork，桌面端跟随它同步 | GPL-3.0 |
| `android/`、`DPS/dps-android/`（Android 后端：JNI 宿主、导出队列、MediaCodec、CLI、网络、编辑器导出） | 本仓库新增，基于上方 GPL-3.0 的 `DPS/` 引擎与 `assets/` 素材 | GPL-3.0 |
| `DPR/src/android/`、`DPR/src-tauri/gen/android/`（Tauri 2 Android 工程：移动界面、触控适配、`DprBridge` 桥接、开发者选项与性能覆盖层） | 本仓库新增；移动端界面适配思路与部分实现参考 [XylosK14/DPRecorder-Android](https://github.com/XylosK14/DPRecorder-Android)（同为 GPL-3.0） | GPL-3.0 |
| `DPR/`（渲染器，crate `dpr`，exe `DPRecorder-Next`） | [2278535805/Phi-Recorder](https://github.com/2278535805/Phi-Recorder)（旧名 `phigros-recorder`、`Not-Phira-render`，旧地址会重定向） | GPL-3.0 |
| ↑ DPR 谱系的源头 | [TeamFlos/phira-render](https://github.com/TeamFlos/phira-render) —— Phira 谱面渲染器，Phi-Recorder 是它的 fork | Apache-2.0（与 GPL-3.0 单向兼容，并入本仓库后按 GPL-3.0 分发） |
| `DPS/`（引擎，crate `dps` / `dps-ui` / `dps-main` / `prpr-avc` / `prpr-pbc`） | [2278535805/phire](https://github.com/2278535805/phire) —— 上游 crate 原名 `phire` / `phire-ui` | GPL-3.0 |
| ↑ DPS 引擎的源头 | [TeamFlos/phira](https://github.com/TeamFlos/phira) 的 `prpr` 引擎实现 | GPL-3.0 |
| `DPS/dps/src/core/block_area/`（噪域 / blockArea） | 逐字移植自 [Phira-Pro/Phira-Pro](https://github.com/Phira-Pro/Phira-Pro)（自述「基于 [Phira](https://github.com/TeamFlos/phira) v0.8.2 的改版」） | GPL-3.0 |
| `DPRecorder.xcodeproj`、`DPRecorder.app/Info.plist`、`xcode/`（iOS / iPadOS 工程与生命周期） | 参考 [Phira-Pro/Phira-Pro](https://github.com/Phira-Pro/Phira-Pro) 的 Xcode 工程配置与 `prpr-miniquad` 的 iOS 实现改写 | GPL-3.0 |
| `DPS/dps/src/rizline/`（Rizline 谱面渲染：`chart` / `ease` / `time_conv` / `render`） | 移植自 [CHCAT1320/re-ch-rzl-rust](https://github.com/CHCAT1320/re-ch-rzl-rust)（RE:CH-RZL-RUST，Rizline 播放器与离线渲染器）—— 只去掉音频播放、按本仓库的 macroquad fork 调了文字接口，绘制逻辑保持原样 | MIT（原文见 `LICENSES/MIT-ch-rzl-rust.txt`；MIT 与 GPL-3.0 兼容，并入本仓库后整体按 GPL-3.0 分发） |
| `DPS/dps/src/scene/game.rs` 的 Milthm UI、`appendant.milthm.zip` 的素材整理 | 参考 [Maturing-Etern/Mil-Recorder](https://github.com/Maturing-Etern/Mil-Recorder)（基于 easy-phi 的 Milthm 自制谱渲染器）—— HUD 布局、判定线与判定圈、打击特效（命中圈 + 散射粒子）、背景压暗与糊化、按键音与长条都按它的实现改写，代码为 Rust 重写、未逐行拷贝 | GPL-3.0 |
| `DPR/src-tauri/src/netrender.rs`、`DPR/src/NetRenderView.vue`、`DPR/src/ExtendView.vue`、`DPR/share/`、Android `net/NetRenderClient.kt` / `net/ShareServer.kt`（「网上渲染」：链接分享 + LocalSend 协议局域网收谱面并回传成片） | 协议参照 [LocalSend](https://github.com/localsend/localsend)（LocalSend v2 团队传输协议，按其公开协议独立实现，未拷贝其源码）；链接分享为自研 HTTP 令牌方案 | Apache-2.0（原文见 `LICENSES/Apache-2.0.txt`；原项目版权行 Copyright 2022-2026 Tien Nam Do；与 GPL-3.0 兼容，并入本仓库后按 GPL-3.0 整体分发） |
| `DPR/src-tauri/src/cluster.rs`、`DPR/src/ClusterView.vue`、Android `net/ClusterWorker.kt`（「集群渲染」：主节点 1017 分发任务、工作节点拉取渲染并回传） | 本仓库新增，自研 HTTP 调度协议 | GPL-3.0 |
| `DPS/dps/src/core/shaders/` 的 10 个基础着色器（`chromatic` / `circle_blur` / `fisheye` / `glitch` / `grayscale` / `noise` / `pixel` / `radial_blur` / `shockwave` / `vignette`） | 取自 [PhiZone/player](https://github.com/PhiZone/player) 的 `static/game/shaders/`（commit `5b19054`），仅调整换行与文件名；谱面自带的 `.glsl` 按 [PhiZone/player](https://github.com/PhiZone/player) 的片段着色器约定加载 | MPL-2.0（原文见 `LICENSES/MPL-2.0.txt`；与 GPL-3.0 兼容，并入本仓库后整体按 GPL-3.0 分发，源文件保持可获取） |

命名：引擎 **DPS**、桌面渲染器 **DPR**，整个项目叫 **DPRecorder-Next**；上游的早期工作名 `DP-Simulator` / `DP-Recorder` / `DP-Renderer` 从未发布、也从未正式使用过。

上游依赖里还有几个自定义 fork（都在 `github.com/2278535805/` 下）：[`prpr-macroquad`](https://github.com/2278535805/prpr-macroquad)、[`prpr-miniquad`](https://github.com/2278535805/prpr-miniquad)、[`sasa`](https://github.com/2278535805/sasa)、[`oboe-rs`](https://github.com/2278535805/oboe-rs) —— 它们对应的上游项目版权归各自作者。本仓库在 `DPS/vendor/` 内置了前三个 fork 的源码并用根 `Cargo.toml` 的 `[patch]` 引入。其余 Rust 依赖见 [`Cargo.lock`](Cargo.lock)，前端依赖见 [`DPR/pnpm-lock.yaml`](DPR/pnpm-lock.yaml)，各依其自身许可证。

- Windows、Linux、Android 平台的渲染后端使用 **Vulkan**，**macOS、iOS** 使用 **Metal**（统一由 `DPS/vendor/prpr-miniquad/src/graphics_vk/` 内的 `wgpu 0.20` 后端实现；iOS 原生层为 `native/ios.rs` 的 `CAMetalLayer` + `CADisplayLink`；Web(WASM)、OHOS 仍使用 OpenGL）。相关 `wgpu`、`rglsl 0.1.5`、`pollster`、`raw-window-handle`、`regex` 等 crate 均以 MIT 或 Apache-2.0 许可发布，与 GPL-3.0 兼容，具体版本与校验和见 `Cargo.lock`。

## 3. 许可证

- 本仓库整体以 **GNU General Public License v3.0** 发布，全文见 [`LICENSE`](LICENSE)。
- 其中 `DPR/` 谱系含按 **Apache-2.0** 提供的上游代码（`phira-render`），原文见 `LICENSES/`。Apache-2.0 与 GPL-3.0 **单向兼容**：这部分代码并入本仓库后，整体按 GPL-3.0 分发。
- `DPS/dps/src/rizline/` 来自 **MIT** 许可的 RE:CH-RZL-RUST，原文见 `LICENSES/MIT-ch-rzl-rust.txt`。MIT 与 GPL-3.0 兼容，这部分代码并入本仓库后同样整体按 GPL-3.0 分发；再分发时请保留那份 MIT 声明与版权行。
- `DPS/dps/src/core/shaders/` 的 10 个基础着色器来自 **MPL-2.0** 许可的 [PhiZone/player](https://github.com/PhiZone/player)，原文见 `LICENSES/MPL-2.0.txt`。MPL-2.0 与 GPL-3.0 兼容，这些着色器并入本仓库后按 GPL-3.0 整体分发；再分发时请保留 MPL-2.0 声明与对应源文件。
- 「网上渲染」（`DPR/src-tauri/src/netrender.rs`、`DPR/share/`、`DPR/src/NetRenderView.vue` 与 Android `net/NetRenderClient.kt` / `ShareServer.kt`）按 **Apache-2.0** 实现 LocalSend 文件传输协议，许可原文见 `LICENSES/Apache-2.0.txt`，原项目版权行 Copyright 2022-2026 Tien Nam Do 记在上方出处表，随本文件一并保留；Apache-2.0 与 GPL-3.0 单向兼容，这部分并入本仓库后按 GPL-3.0 整体分发，对应源文件保留 SPDX 标识 `Apache-2.0`。
- Android 端（`android/`、`DPR/src-tauri/gen/android/`）以 Kotlin 编写，依赖 AndroidX、Kotlin 标准库、kotlinx.coroutines 等组件（Apache-2.0 等宽松许可，具体以各构件与 Gradle 依赖元数据为准）；这些库随 APK 打包，与 GPL-3.0 兼容。桌面与移动界面依赖 Tauri 2、Vue 3、Vuetify（MIT 等宽松许可），具体版本见 `DPR/package.json` 与 `Cargo.lock`。
- 再分发本程序或其源码时，请一并满足 GPL-3.0 的**源码提供**与**许可证保留**要求；打包的 APK 或安装包若含第三方二进制（如随包的 FFmpeg 可执行文件、`prpr-avc` 链接的 FFmpeg 静态库），还须一并遵守该二进制的许可证与源码提供义务。

## 4. 第三方素材（不在 GPL-3.0 覆盖范围内）

### 4.1 随本仓库分发的

`assets/rank/` 与 `assets/ui-font.ttf` 等来自 Phira 及其社区资源包，字体（Exo / halva / bold 等）归各自字体作者，`assets/respack/` 里的内置默认皮肤归其作者。这些素材**不属于本项目的版权范围**，随程序分发只是为了让程序开箱可用；权利人如要求，会立即移除。

### 4.2 不随本仓库、也不随安装包分发的

皮肤包（官方 / 旧版 / 「报应SP」）与材质包（岩浆 / 水面）**都不在本仓库里**：作者把它们放在网盘 <https://daogemm.lanzouc.com/b0018qnkxi>（密码 `dgmm`），由用户自己下载后放进程序目录的 `appendant/`，程序启动时按需读取。版权归各自作者（Minecraft 材质 © Mojang AB），同样不属于本项目的版权范围，本项目的任何产物都不包含它们。

## 5. 致谢

**DaogeMM**（[DaogeMM/DPRecorder](https://github.com/DaogeMM/DPRecorder)，本仓库的 fork 来源与桌面端基础）；

Phi-Recorder 的作者 **HLMC**、**Mivik**；

Phira 与 phira-render 的 **TeamFlos** 及其贡献者；

Phira-Pro 的维护者（噪域移植与 iOS 工程 / 生命周期参考）；

RE:CH-RZL-RUST 的作者 **CHCAT1320**（Rizline 谱面渲染器，`DPS/dps/src/rizline/` 由它移植而来）；

**Maturing-Etern** 的 [Mil-Recorder](https://github.com/Maturing-Etern/Mil-Recorder)（Milthm UI 的参考实现，HUD、判定线、命中特效与背景处理照它改写）；

[PhiZone/player](https://github.com/PhiZone/player) 的作者与贡献者（内置片段着色器与谱面着色器约定）；

**LocalSend** 的作者 **Tien Nam Do** 与贡献者（[localsend/localsend](https://github.com/localsend/localsend)，其 Apache-2.0 协议的 LocalSend v2 文件传输协议是「网上渲染」的协议依据）；

**XylosK14**（[XylosK14/DPRecorder-Android](https://github.com/XylosK14/DPRecorder-Android)，Android 端移动界面适配的参考实现，其点击导入、全屏 / 返回键处理、开发者选项与性能覆盖层等适配思路为本仓库 Android 界面提供了参考）；

**Rain-Next**（[Rain-Next/DPRecorder-Next](https://github.com/Rain-Next/DPRecorder-Next)，本仓库移植与维护者）；

以及所有被直接或间接引用的开源项目作者。

## 6. 非官方声明

DPRecorder-Next 是第三方非官方工具，与 **Pigeon Games**（Phigros）、**TeamFlos**（Phira）、**Mojang AB / Microsoft** 均无任何隶属、授权或赞助关系；相关游戏名与商标归各自权利人。
