# DPRecorder-Next 命令行说明

两套命令行入口，参数语义与退出码保持一致（`0` 成功，`1` 失败，`2` 参数错误，`3` 因 `--skip-existing` 跳过）：

- **桌面端 command（命令模式）**：Windows / macOS（Apple Silicon）/ Linux 的 `DPRecorder-Next` 可执行文件（与图形界面同一个二进制）自带 `--render` / `--batch` / `--watch` 等命令；
- **Android CLI**：`command/dpr`（独立的 POSIX sh 脚本，不是应用本体），通过 `am broadcast` 把谱面交给已安装的 Android 应用导出队列。

---

## 桌面端 command 模式（Windows / macOS / Linux）

桌面端不是独立的命令行程序：`DPRecorder-Next` 是图形界面应用本体，`DPRecorder-Next --render -i <谱面> -o <输出目录>` 是同一个可执行文件自带的 command 模式，与界面共用同一套渲染引擎（命令模式下不开窗口）。

### 可执行文件位置

| 平台 | 路径 |
| --- | --- |
| Windows | 安装目录下 `DPRecorder-Next.exe`，或构建产物 `target\release\DPRecorder-Next.exe` |
| macOS | `DPRecorder-Next.app/Contents/MacOS/DPRecorder-Next`（构建产物 `target/aarch64-apple-darwin/release/DPRecorder-Next`） |
| Linux | 安装后 `/usr/bin/DPRecorder-Next`（构建产物 `target/x86_64-unknown-linux-gnu/release/DPRecorder-Next`） |

### 模式与参数

```sh
DPRecorder-Next --render -i chart.pez -o out/            # 单张渲染
DPRecorder-Next --batch charts/ -o out/ --skip-existing  # 批量渲染目录（每张起一个 --render 子进程）
DPRecorder-Next --watch charts/ -o out/ --json           # 常驻监听新增/改动谱面
```

| 参数 | 说明 |
| --- | --- |
| `--render` / `-r` | 渲染视频（默认模式） |
| `--preview` / `-p` | 预览窗口 |
| `--play` | 交互游玩 |
| `--tweakoffset` | 偏移校准 |
| `--batch <目录>` | 渲染目录下所有谱面（扩展名 `pez` / `zip` / `json` / `pec` / `pgr` / `mc` / `malody` / `chart`） |
| `--watch <目录>` | 监视目录，只渲染新增或修改过的谱面 |
| `--input` / `-i <路径>` | 谱面文件 |
| `--output` / `-o <路径>` | 输出目录 / 文件 |
| `--config` / `-c <JSON\|toml>` | 引擎配置覆盖 |
| `--preset <名字>` | 渲染预设 |
| `--info <JSON>` | 谱面信息覆盖 |
| `--json` | 结果以一行 JSON 输出到 stdout（日志走 stderr） |
| `--skip-existing` | 产物已存在时跳过（退出码 `3`） |
| `--frames <目录>` | 导出 PNG 帧序列 |
| `--time <秒>` | 导出单帧（配合 `--frames` / `--alpha`） |
| `--alpha` | 单帧 / 帧序列保留透明通道 |

### macOS / Linux 注意事项

- **运行时 FFmpeg**：渲染成片需要系统里有 `ffmpeg`（`brew install ffmpeg` / `apt install ffmpeg`），或放到程序目录旁；设置页的「自动下载 FFmpeg」目前仅 Windows 可用。
- **macOS**：只发布 Apple Silicon（arm64）版本；在 `.app` 内直接执行时，配置文件读取会回退到 `Contents/Resources/config.toml`，用户配置目录为 `~/Library/Application Support/app.DPRecorder.Next`。
- **Linux**：deb / AppImage 安装后资源位于 `/usr/lib/DPRecorder-Next/`，配置文件同样兼容程序目录旁与 `/usr/lib/DPRecorder-Next/config.toml`。
- **Linux 纯命令行不需要 X11 / 桌面**：`--render` / `--batch` / `--watch` / `--frames` / `--time` / `--snapshot`（以及界面派生的渲染子进程）走 EGL 无窗口上下文（`EGL_PLATFORM_SURFACELESS_MESA` + 1×1 pbuffer + GLES2），不读 `DISPLAY`、不加载 libX11，无头服务器 / 容器里可直接运行；只需系统装有 `libEGL.so.1` 与 GLES2 驱动（Ubuntu 上 `apt install libegl1 libgles2`，Mesa 的 llvmpipe 软件渲染也可用）。没有 libEGL 或驱动不支持 surfaceless 时会自动回退到原来的 X11 / Wayland 路径（那时才需要 `DISPLAY` / `WAYLAND_DISPLAY`）。
- **`--preview` / `--play` / `--tweakoffset`** 是交互式预览，需要开窗口，仍要求桌面会话（Linux 需 X11/Wayland，macOS 需登录的图形会话）。
- `--batch` / `--watch` 起的子进程就是当前可执行文件本身，无需额外设置 PATH。

---

## Android CLI（无需 root / Magisk）

对齐桌面端命令行渲染入口：**不需要 Magisk，也不改系统分区**。`dpr` 只是一个 POSIX sh 脚本，
通过 `am broadcast` 把谱面交给已安装的 DPRecorder-Next 应用，复用应用内的导出队列
（验谱面 → 离屏渲染 → 编码 → 混音 → 落盘到 `/sdcard/Android/data/app.DPRecorder.Next/files/video`）。

> **权限前提**：`am broadcast` 需要 `adb shell` 或 root 权限；普通 Termux 应用 UID 无此权限，
> 直接运行会报权限错误。另外 Android 10+ 限制后台 Activity 启动，进程被杀后请先手动打开一次
> DPRecorder-Next，再执行命令。首次使用请在应用内授予「所有文件访问权限」。
> CLI 会从 `/sdcard/Android/data/app.DPRecorder.Next/files/token/token` 读取应用生成的随机 token 做鉴权。

### 安装（任选一种）

1. **adb shell / 已 root 但没装 Magisk（无需改系统分区）**

   ```sh
   unzip DPRecorder-Next-cli.zip -d /data/local/tmp/dpr-cli
   sh /data/local/tmp/dpr-cli/install.sh --local
   export PATH=/data/local/bin:$PATH
   dpr --help
   ```

   也可以不安装，直接 `sh /data/local/tmp/dpr-cli/dpr --render --input ...` 运行。
   `install.sh` 支持 `--local`（`/data/local/bin`）、`--termux`（`$PREFIX/bin`）、
   `--system`（`/system/bin`，仅 root 可写系统分区时）或直接给目标目录；不带参数时自动选择。

2. **Magisk / KernelSU / APatch（可选）**

   刷入 `DPRecorder-Next-cli-magisk.zip`（由本目录 `command/build.sh` 打包，元数据在 `command/magisk/`），
   模块会把同一个 `command/dpr` 挂载到 `/system/bin/dpr`，全局可直接调用 `dpr`，重启后依然生效。

### 用法

```sh
dpr --render --input /sdcard/charts/xxx.pez --output /sdcard/Android/data/app.DPRecorder.Next/files/video --fps 120
dpr --batch /sdcard/charts --resolution 1920x1080 --skip-existing
dpr --watch /sdcard/charts --json
```

| 模式 | 说明 |
| --- | --- |
| `--render` / `-r` | 渲染单张谱面（`--input` / `-i` 指定 zip、目录或单文件） |
| `--batch <目录>` | 渲染目录下所有谱面文件，按文件名排序依次入队 |
| `--watch <目录>` | 每 2 秒扫描目录，按「路径 + mtime」只渲染新增或修改过的谱面（记录在 `dpr-watch-seen`） |

识别扩展名：`.pez` `.zip` `.json` `.pec` `.mc` `.malody` `.chart`。批量 / 监听模式某个失败不会中断其余文件。

| 选项 | 说明 |
| --- | --- |
| `--input` / `-i <路径>` | 谱面文件 / 目录 |
| `--output` / `-o <路径>` | 输出文件或目录（默认 `/sdcard/Android/data/app.DPRecorder.Next/files/video`，完成后扫入媒体库） |
| `--config` / `-c <文件\|JSON>` | 引擎配置覆盖（桌面端同款 JSON；文件会读成 JSON 字符串），与当前配置合并后下发 |
| `--preset <名字>` | 应用内保存的渲染预设（可与 `--config` 叠加） |
| `--resolution <WxH>` | 导出分辨率（默认取应用设置 1920x1080；支持 `x` / `X` / `×`；宽高自动向下取偶） |
| `--width` / `--height <整数>` | 单独指定宽 / 高 |
| `--fps <整数>` | 导出帧率（默认取应用设置 60） |
| `--quality <整数>` | 编码器质量参数 |
| `--codec <avc\|hevc\|mpeg4>` | 视频编码器（也接受 `h264` / `h265`） |
| `--skip-existing` | 最终产物已存在时跳过，退出码 `3` |
| `--json` | 结果以一行 JSON 写到 stdout（日志改走 stderr） |
| `--timeout <秒>` | 等待单张导出完成的上限（默认 7200） |
| `--version` / `-V` | 版本号 |
| `--help` / `-h` | 帮助 |

### 进度与结果

- 非 `--json` 时，进度行打到 stdout：`[状态|谱面名|百分比%|渲染FPS|目标FPS]`，状态为 `rendering` 或 `Waiting`（队列里排着别的任务），完成时补一行 `100%`；日志走 stderr。
- `--json` 时 stdout 只输出应用回写的结果 JSON（`status` / `output` / `chart` / `error` 等），进度与日志全部走 stderr。
- 退出码：`0` 成功，`1` 失败，`2` 参数错误，`3` 因 `--skip-existing` 跳过。

### 与桌面端 command 模式的差异

- 复用 Android 应用的导出队列（同一时刻只渲一份谱面），不启动第二个引擎进程。
- Android 导出暂不支持「谱面倒放」与变速（`speed != 1.0`），遇到会直接失败并给出提示；
  音频页的声道增益、打击音限幅、立体按键等已接入，响度均衡 / 分离音轨 / 无损音频尚未实现。
- 奇数分辨率会向下对齐到偶数（与引擎 NV12 / 编码器一致）。

### 打包

```sh
bash command/build.sh      # 需要 python3；产物在 command/dist/
#   DPRecorder-Next-cli.zip         通用 CLI（无需 root / Magisk）
#   DPRecorder-Next-cli-magisk.zip  可选 Magisk / KernelSU / APatch 模块
```

`build.sh` 只调用 `zip.py` 打 zip；`release` 工作流会自动打包并随 Release 上传这两个 zip。

卸载：`sh install.sh` 同目录的 `sh uninstall.sh`（参数与 `install.sh` 相同）；Magisk 模块在 Magisk 里直接移除。

## 目录结构

```
command/
  README.md            # 本文件（桌面端 + Android CLI 说明）
  dpr                  # Android CLI 脚本（通用 zip 与 Magisk 模块共用）
  install.sh / uninstall.sh  # Android 安装 / 卸载脚本
  build.sh / zip.py    # 打包通用 zip 与 Magisk 模块 zip
  magisk/              # 仅 Magisk 模块元数据（module.prop、post-fs-data.sh、uninstall.sh）
  dist/                # 构建产物（git 忽略）
```
