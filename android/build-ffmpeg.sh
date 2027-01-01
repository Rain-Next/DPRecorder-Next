#!/usr/bin/env bash
# 为 Android 构建随包 FFmpeg CLI。除了导出（rawvideo 视频编码 + 音频混音 + mp4 封装），
# 还覆盖噪域播放器的全部调用：任意视频 probe/抽帧（lavfi/fps/scale → rawvideo rgb24）、
# 截取原声（wav/mp3 管道）与纯白封面（lavfi color → image2pipe png）。
#
# 产物是 <out>/libffmpeg.so —— 文件内容其实是真实的可执行 ELF（不是动态库），
# 以 lib*.so 名字放在 jniLibs/<abi>/ 是为了通过 Android Gradle 的打包规则，
# 配合 useLegacyPackaging=true 解压到 nativeLibraryDir 后由 Kotlin Ffmpeg.kt exec。
#
# 用法：android/build-ffmpeg.sh <abi> <output_file>
#   abi: armeabi-v7a | arm64-v8a | x86
# 依赖：已安装 NDK（ANDROID_NDK_HOME / ANDROID_NDK_ROOT / NDK_HOME 任意一个），
#       Linux 主机 + make + tar + curl/wget；x86 需要 nasm 与 pkg-config。
#
# 固定版本：FFmpeg 6.1.2（与 Android 侧滤镜写法验证版本一致，兼容 loudnorm LRA=20）
#          x264 master（libx264，GPL；DPR 本身已按 GPL 发布）。
set -euo pipefail

ABI="${1:?用法: $0 <armeabi-v7a|arm64-v8a|x86> <output_file>}"
OUT_ARG="${2:?缺少输出文件路径}"
# 必须在 cd 进源码目录前把输出路径转成绝对路径，否则 cp 会落到构建目录里。
OUT_DIR="$(dirname "$OUT_ARG")"
mkdir -p "$OUT_DIR"
OUT="$(cd "$OUT_DIR" && pwd)/$(basename "$OUT_ARG")"
FFMPEG_VERSION="${FFMPEG_VERSION:-6.1.2}"
X264_URL="${X264_URL:-https://github.com/mirror/x264/archive/refs/heads/master.tar.gz}"
FFMPEG_URL="${FFMPEG_URL:-https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz}"
API="${FFMPEG_ANDROID_API:-26}"
JOBS="${JOBS:-$(nproc 2>/dev/null || echo 4)}"

ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-${NDK_HOME:-}}}"
if [ -z "$ANDROID_NDK_HOME" ] || [ ! -d "$ANDROID_NDK_HOME" ]; then
  echo "找不到 Android NDK（ANDROID_NDK_HOME / ANDROID_NDK_ROOT / NDK_HOME 均未指向有效目录）" >&2
  exit 1
fi

X264_EXTRA_ARGS=()
FF_EXTRA_ARGS=()
case "$ABI" in
  arm64-v8a)
    TRIPLE="aarch64-linux-android"
    FF_ARCH="aarch64"; FF_CPU="armv8-a"; X264_HOST="aarch64-linux-android"
    EXTRA_CFLAGS="-march=armv8-a -fPIC"
    EXTRA_LDFLAGS="-Wl,-z,max-page-size=16384"
    ;;
  armeabi-v7a)
    # 注意 NDK clang 前缀是 armv7a-linux-androideabi，而 configure 的 host 用 arm-linux-androideabi。
    TRIPLE="armv7a-linux-androideabi"
    FF_ARCH="arm"; FF_CPU="armv7-a"; X264_HOST="arm-linux-androideabi"
    EXTRA_CFLAGS="-march=armv7-a -mfloat-abi=softfp -mfpu=neon -fPIC"
    EXTRA_LDFLAGS="-march=armv7-a -Wl,--fix-cortex-a8 -Wl,-z,max-page-size=16384"
    ;;
  x86)
    TRIPLE="i686-linux-android"
    FF_ARCH="x86"; FF_CPU="i686"; X264_HOST="i686-linux-android"
    EXTRA_CFLAGS="-fPIC"
    EXTRA_LDFLAGS="-Wl,-z,max-page-size=16384"
    # x264 的 32 位 x86 汇编里存在 R_386_32 绝对重定位（sad16-a.asm 引用
    # const-a.asm 的 pw_1），Android 的 PIE 链接器会拒绝链接；x86 关闭 x264 汇编。
    X264_EXTRA_ARGS=(--disable-asm)
    FF_EXTRA_ARGS=(--disable-asm)
    ;;
  *)
    echo "不支持的 ABI: $ABI（支持 armeabi-v7a / arm64-v8a / x86）" >&2
    exit 1
    ;;
esac

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) HOST_TAG="linux-x86_64" ;;
  Darwin-arm64) HOST_TAG="darwin-x86_64" ;;
  Darwin-x86_64) HOST_TAG="darwin-x86_64" ;;
  *) echo "不支持的宿主平台: $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac

TOOLCHAIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$HOST_TAG"
SYSROOT="$TOOLCHAIN/sysroot"
CC="$TOOLCHAIN/bin/${TRIPLE}${API}-clang"
CXX="$TOOLCHAIN/bin/${TRIPLE}${API}-clang++"
AR="$TOOLCHAIN/bin/llvm-ar"
RANLIB="$TOOLCHAIN/bin/llvm-ranlib"
STRIP="$TOOLCHAIN/bin/llvm-strip"
NM="$TOOLCHAIN/bin/llvm-nm"
if [ ! -x "$CC" ]; then
  echo "找不到 NDK 编译器: $CC" >&2
  exit 1
fi
export CC CXX AR RANLIB STRIP NM
export SYSROOT
export PATH="$TOOLCHAIN/bin:$PATH"

if [ "$ABI" = "x86" ]; then
  command -v nasm >/dev/null 2>&1 || { echo "x86 构建需要 nasm（apt-get install -y nasm）" >&2; exit 1; }
fi

WORK="${FFMPEG_BUILD_DIR:-$(pwd)/.ffmpeg-build/$ABI}"
SRC="$WORK/src"
PREFIX="$WORK/prefix"
mkdir -p "$SRC" "$PREFIX"
cd "$SRC"

if [ ! -d "$SRC/x264" ]; then
  echo "[$ABI] 下载 x264 ..."
  curl -fsSL "$X264_URL" -o x264.tar.gz
  mkdir -p x264
  tar -xzf x264.tar.gz -C x264 --strip-components=1
fi
if [ ! -d "$SRC/ffmpeg" ]; then
  echo "[$ABI] 下载 FFmpeg $FFMPEG_VERSION ..."
  curl -fsSL "$FFMPEG_URL" -o ffmpeg.tar.xz
  mkdir -p ffmpeg
  tar -xJf ffmpeg.tar.xz -C ffmpeg --strip-components=1
fi

echo "[$ABI] 编译 x264（静态、PIC）..."
cd "$SRC/x264"
./configure \
  --prefix="$PREFIX" \
  --host="$X264_HOST" \
  --enable-static --disable-shared --disable-cli --enable-pic \
  --extra-cflags="$EXTRA_CFLAGS" \
  --extra-ldflags="$EXTRA_LDFLAGS" \
  "${X264_EXTRA_ARGS[@]}"
make -j"$JOBS"
make install

echo "[$ABI] 配置 FFmpeg $FFMPEG_VERSION ..."
cd "$SRC/ffmpeg"
export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig:$PREFIX/lib64/pkgconfig:${PKG_CONFIG_PATH:-}"
CONFIGURE_ARGS=(
  --prefix="$PREFIX"
  --arch="$FF_ARCH" --cpu="$FF_CPU" --target-os=android --enable-cross-compile
  --cc="$CC" --cxx="$CXX" --ar="$AR" --ranlib="$RANLIB" --strip="$STRIP" --nm="$NM"
  --sysroot="$SYSROOT"
  --enable-static --disable-shared --enable-pic --enable-small --enable-zlib
  --enable-gpl --enable-libx264
  --disable-debug --disable-doc --disable-network --disable-autodetect
  --disable-ffplay --disable-ffprobe --disable-symver
  --disable-everything
  --extra-cflags="-O2 $EXTRA_CFLAGS"
  --extra-ldflags="$EXTRA_LDFLAGS -L$PREFIX/lib"
  "${FF_EXTRA_ARGS[@]}"
)
for p in file pipe data; do CONFIGURE_ARGS+=(--enable-protocol="$p"); done
# lavfi 输入设备 + 两个源滤镜：噪域播放器的静音轨（anullsrc）和纯白封面（color）都要用。
CONFIGURE_ARGS+=(--enable-indev=lavfi)
CONFIGURE_ARGS+=(--enable-filter=anullsrc --enable-filter=color)
for d in rawvideo mov matroska avi flv mpegts ogg mp3 flac wav aac image2; do CONFIGURE_ARGS+=(--enable-demuxer="$d"); done
for d in h264 hevc mpeg4 mpeg2video mjpeg png gif vp8 vp9 av1 msmpeg4v3 wmv3 \
         aac alac flac mp3 mp3float opus vorbis ac3 mp2 pcm_s16le pcm_s16be pcm_f32le pcm_f64le pcm_u8 pcm_s24le pcm_s32le; do
  CONFIGURE_ARGS+=(--enable-decoder="$d")
done
for p in h264 hevc mpeg4video mjpeg png vp8 vp9 av1 aac flac mpegaudio opus vorbis; do
  CONFIGURE_ARGS+=(--enable-parser="$p")
done
for e in libx264 aac mpeg4 pcm_s16le pcm_f32le png; do CONFIGURE_ARGS+=(--enable-encoder="$e"); done
for m in mp4 mov ipod matroska wav mp3 null rawvideo image2pipe; do CONFIGURE_ARGS+=(--enable-muxer="$m"); done
for f in aresample amix volume alimiter loudnorm ebur128 apad atrim adelay anull pan aformat anullsrc asplit format scale fps color; do
  CONFIGURE_ARGS+=(--enable-filter="$f")
done
./configure "${CONFIGURE_ARGS[@]}"

echo "[$ABI] 编译 FFmpeg（-j$JOBS）..."
make -j"$JOBS" ffmpeg
BUILT="$SRC/ffmpeg/ffmpeg"
[ -x "$BUILT" ] || { echo "FFmpeg 构建完成但没有找到可执行文件 $BUILT" >&2; exit 1; }
"$STRIP" --strip-unneeded "$BUILT" || true
cp -f "$BUILT" "$OUT"
chmod +x "$OUT"
echo "[$ABI] 完成：$OUT"
file "$OUT" || true
ls -lh "$OUT"
