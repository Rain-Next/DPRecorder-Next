package app.DPRecorder.Next.engine

import app.DPRecorder.Next.i18n.tr

import android.content.Context
import android.media.MediaFormat
import android.os.Build
import android.util.Log
import java.io.File
import java.io.RandomAccessFile
import java.nio.channels.FileLock
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

/**
 * APK 里那份 ffmpeg 可执行文件。
 *
 * 用途有两个：
 *  1. 噪域播放器要把视频逐帧缩到网格取色（`fps=..,scale=..:flags=area` 出 rgb24 裸帧）；
 *  2. 导出收尾时把谱面音乐混进已经编好的无声视频（`-c:v copy -c:a aac`）。
 *
 * 用子进程的两个前提：
 *  1. 二进制在磁盘上且可执行 —— assets 里的东西不能直接 exec，所以首启解到 `filesDir`；
 *  2. `targetSdk <= 28` —— 29 起系统禁止应用执行自己私有目录里的文件（W^X）。
 *     见 `app/build.gradle.kts` 里 `targetSdk` 那段注释。
 *
 * **必须是 full 构建，不能换回 lite**：lite 那份关掉了 muxers/encoders（只留 image2/mjpeg/png），
 * 既吐不出 `rawvideo`（噪域抽帧要用），也没有 aac。以前踩过：抽帧直接报
 * `Requested output format 'rawvideo' is not a suitable output format`。
 *
 * 二进制按 ABI 分开放：`assets/ffmpeg/arm64-v8a/ffmpeg`、`assets/ffmpeg/armeabi-v7a/ffmpeg`。
 * 是 2018 年的静态构建（NDK r15c，Android 21+）。
 */
object Ffmpeg {

    private const val TAG = "Ffmpeg"

    /**
     * 二进制版本标记。**换 ffmpeg 时一定要改它。**
     *
     * 早先想按 asset 字节数命名，于是去问 `AssetManager.openFd().length` —— 但 aapt2 默认
     * 会把这俩没扩展名的 17 MB 文件 deflate 压掉（APK 里是 `Defl:N 50%`），而 `openFd`
     * 对压缩资产**直接抛异常**（"This file can not be opened as a file descriptor"），
     * 于是 `ensure()` 一路 null，导出收尾报「ffmpeg 解不出来」。现在只用普通流式
     * `assets.open()` 拷（压缩不压缩都能读），版本靠这个常量区分旧的残留文件。
     */
    private const val VERSION = "full-20180731"

    /** 已确认可用的 ffmpeg 路径（进程级缓存；每条 ABI 的 nativeLibraryDir 在进程内不会变）。 */
    @Volatile
    private var cachedPath: String? = null

    /** `ffmpeg -encoders` 结果缓存：按可执行文件路径分组，只探测一次。 */
    private val encoderCache = ConcurrentHashMap<String, Set<String>>()

    /**
     * 解出来的路径；解不出来返回 null（原因打到 logcat，tag [TAG]）。
     *
     * 文件名里带 [VERSION]：换了 ffmpeg 版本时旧文件还在 `filesDir` 里，只比对
     * 「文件够大且可执行」会把旧的那份一直用下去，于是新版本静默失效。
     */
    @Synchronized
    fun ensure(context: Context): String? {
        cachedPath?.let { path ->
            val f = File(path)
            if (f.isFile && f.length() > 1_000_000 && f.canExecute()) return f.absolutePath
            cachedPath = null
        }
        // 1. 随包 native 库：把 ffmpeg 可执行文件命名为 libffmpeg.so 放进 jniLibs/<abi>/，
        //    useLegacyPackaging=true 会把它解压到 nativeLibraryDir 并保留可执行位。
        //    这条路不依赖 targetSdk<=28 的私有目录 exec 宽松限制，也能覆盖 x86。
        val native = File(context.applicationInfo.nativeLibraryDir, "libffmpeg.so")
        if (native.isFile && native.length() > 1_000_000) {
            if (!native.canExecute()) runCatching { native.setExecutable(true) }
            if (native.canExecute()) {
                cachedPath = native.absolutePath
                Log.i(TAG, "ffmpeg 就绪（jniLibs）：${native.absolutePath}（${native.length()} 字节）")
                return native.absolutePath
            }
            Log.w(TAG, "libffmpeg.so 存在但不可执行：${native.absolutePath}")
        }
        // 2. 旧版 assets/ffmpeg/<abi>/ffmpeg：历史本地构建曾把 ffmpeg 放这里，
        //    继续保留兼容；解到 filesDir 再 exec。
        val abi = Build.SUPPORTED_ABIS.firstOrNull { it == "arm64-v8a" || it == "armeabi-v7a" }
            ?: run {
                Log.e(TAG, "不支持的 ABI：${Build.SUPPORTED_ABIS.joinToString()}（且 APK 无 libffmpeg.so）")
                return null
            }
        val assetPath = "ffmpeg/$abi/ffmpeg"
        val dir = File(context.filesDir, "ffmpeg").apply { mkdirs() }
        val target = File(dir, "ffmpeg-$VERSION-$abi")
        // 1 MB 是个下限判断：真实文件 16~18 MB，只要没被截断就没问题。
        if (target.isFile && target.length() > 1_000_000 && target.canExecute()) {
            cachedPath = target.absolutePath
            return target.absolutePath
        }
        // 跨进程文件锁 + 临时文件原子替换：双进程同时 ensure 不会写到同一个正在执行的二进制（R23）。
        return runCatching {
            RandomAccessFile(File(dir, "ffmpeg.lock"), "rw").use { lockFile ->
                val lock: FileLock? = lockFile.channel.lock()
                try {
                    if (target.isFile && target.length() > 1_000_000 && target.canExecute()) {
                        cachedPath = target.absolutePath
                        return target.absolutePath
                    }
                    val tmp = File(dir, "${target.name}.tmp")
                    tmp.delete()
                    // 必须用 `open()`：assets 被 aapt2 deflate 过，`openFd` 会抛
                    // FileNotFoundException。`copyTo` 累计字节数，顺手校验没被截断。
                    val copied = context.assets.open(assetPath).use { input ->
                        tmp.outputStream().buffered().use { output -> input.copyTo(output) }
                    }
                    check(copied > 1_000_000) { tr("解出来只有 {0} 字节，资产不完整", copied) }
                    // assets 解出来的文件默认没有执行位
                    check(tmp.setExecutable(true)) { tr("ffmpeg 无法设为可执行") }
                    if (!tmp.renameTo(target)) {
                        target.delete()
                        check(tmp.renameTo(target)) { tr("ffmpeg 原子替换失败") }
                    }
                    // 旧版本（或上次没拷完的）那份删掉，别在私有目录里留几十 MB 垃圾。
                    dir.listFiles()?.forEach { if (it.name != target.name && it.name != "ffmpeg.lock") it.delete() }
                    cachedPath = target.absolutePath
                    Log.i(TAG, "ffmpeg 就绪：$assetPath -> ${target.absolutePath}（$copied 字节）")
                    target.absolutePath
                } finally {
                    runCatching { lock?.release() }
                }
            }
        }.getOrElse { err ->
            Log.e(TAG, "解不出 ffmpeg（$assetPath）", err)
            null
        }
    }

    /**
     * 解析并缓存 `ffmpeg -encoders` 的编码器名字集合。
     *
     * `ffmpeg -encoders` 每行形如 ` V..... libx264 ...`，第一列 6 个字符是能力标志、
     * 第二列是编码器名。解析失败返回空集合（调用方会退回 MediaCodec）。
     */
    fun encoders(program: String): Set<String> = encoderCache.getOrPut(program) {
        runCatching {
            val p = ProcessBuilder(program, "-hide_banner", "-encoders")
                .redirectErrorStream(true)
                .start()
            val text = p.inputStream.bufferedReader().readText()
            if (!p.waitFor(15, TimeUnit.SECONDS)) {
                p.destroyForcibly()
                return@runCatching emptySet<String>()
            }
            if (p.exitValue() != 0) return@runCatching emptySet<String>()
            text.lineSequence().mapNotNull { line ->
                val parts = line.trim().split(Regex("\\s+"))
                val flags = parts.firstOrNull() ?: return@mapNotNull null
                if (parts.size >= 2 && flags.length == 6 && flags[0] in "VAS") parts[1] else null
            }.toSet()
        }.getOrElse {
            Log.w(TAG, "读取 ffmpeg 编码器列表失败：${it.message}")
            emptySet<String>()
        }
    }

    fun hasEncoder(program: String, name: String): Boolean = name in encoders(program)

    /**
     * 为 Android 导出选择 FFmpeg 视频编码器，返回 `(encoder, 实际 mime)`；不可用时返回 null。
     *
     * 与桌面端一致优先软件编码：AVC→libx264，HEVC→libx265（没有则退回 libx264），
     * MPEG4→mpeg4。
     */
    fun videoEncoderFor(program: String, mime: String): Pair<String, String>? {
        val set = encoders(program)
        return when (mime) {
            MediaFormat.MIMETYPE_VIDEO_HEVC -> when {
                "libx265" in set -> "libx265" to mime
                "libx264" in set -> "libx264" to MediaFormat.MIMETYPE_VIDEO_AVC
                else -> null
            }
            MediaFormat.MIMETYPE_VIDEO_MPEG4 -> when {
                "mpeg4" in set -> "mpeg4" to mime
                "libx264" in set -> "libx264" to MediaFormat.MIMETYPE_VIDEO_AVC
                else -> null
            }
            else -> if ("libx264" in set) "libx264" to MediaFormat.MIMETYPE_VIDEO_AVC else null
        }
    }

    /** 收尾混音是否走随包 ffmpeg：有可执行文件且带原生 aac 编码器。 */
    fun audioMuxReady(context: Context): Boolean {
        val path = ensure(context) ?: return false
        return hasEncoder(path, "aac")
    }

    /** 调试用：跑一次 `-version`，确认二进制在这台机器上真能起来。 */
    fun version(context: Context): String? {
        val path = ensure(context) ?: return null
        var process: Process? = null
        return runCatching {
            process = ProcessBuilder(path, "-version").redirectErrorStream(true).start()
            val text = process!!.inputStream.bufferedReader().readText()
            if (process!!.waitFor(15, TimeUnit.SECONDS)) {
                text.lineSequence().firstOrNull { it.startsWith("ffmpeg version") }
            } else {
                process!!.destroyForcibly()
                process!!.waitFor()
                null
            }
        }.getOrElse { null }.also {
            runCatching { process?.destroyForcibly() }
        }
    }

    /**
     * 同步跑一次 ffmpeg，合并 stderr。返回 `null` 表示成功，否则是给用户看的错误文本。
     *
     * `-nostdin` 必须带：子进程的 stdin 没接管时 ffmpeg 会去读终端，读不到就卡住（导出收尾
     * 卡在「合并音频」不动就是这么来的）。
     */
    fun run(program: String, args: List<String>, timeoutSec: Long = 900): String? {
        return runCatching {
            val cmd = mutableListOf(program, "-hide_banner", "-nostdin", "-y")
            cmd += args
            val process = ProcessBuilder(cmd)
                .redirectErrorStream(true)
                .start()
            val output = StringBuilder()
            // 必须边跑边读：不读的话管道满了子进程会写阻塞，然后一起卡死。
            val reader = Thread {
                runCatching {
                    process.inputStream.bufferedReader().forEachLine { line ->
                        if (output.length < 16_000) output.appendLine(line)
                    }
                }
            }.apply { isDaemon = true; start() }
            val ok = process.waitFor(timeoutSec, TimeUnit.SECONDS)
            if (!ok) {
                process.destroyForcibly()
                runCatching { process.waitFor(5, TimeUnit.SECONDS) }
                return tr("ffmpeg 超时（{0}s）", timeoutSec)
            }
            reader.join(2_000)
            if (process.exitValue() != 0) {
                return output.toString().trim().lines().takeLast(4).joinToString("\n")
                    .ifBlank { tr("ffmpeg 退出码 {0}", process.exitValue()) }
            }
            null
        }.getOrElse { tr("ffmpeg 起不来：{0}", it.message ?: it.javaClass.simpleName) }
    }
}
