package app.DPRecorder.Next.engine

import app.DPRecorder.Next.i18n.tr

import android.util.Log
import java.io.File
import java.io.OutputStream
import java.nio.ByteBuffer
import java.util.concurrent.TimeUnit

/**
 * FFmpeg 子进程视频编码器：接收 Rust 侧送来的 NV12 帧 → 写入 ffmpeg stdin 的 rawvideo 管道 →
 * libx264（或 libx265 / mpeg4）编码成无声 MP4。
 *
 * 与桌面端导出保持同一套“FFmpeg 软件编码 + 收尾混音”管线；旧 MediaCodec 实现保留在
 * [VideoEncoder] 里，只在没有随包 ffmpeg 或 ffmpeg 缺编码器时兜底。
 *
 * 输入帧由 Rust `export.rs` 生成：尺寸向下取偶、行序自上而下、BT.601 全范围 NV12
 * （Y 平面 + 交错 UV）。ffmpeg 输入侧按 `nv12` rawvideo 读取，输出侧标记
 * `-color_range pc` 与 MediaCodec 路径原先的 KEY_COLOR_RANGE_FULL 一致，避免播放器
 * 按 limited 解释把黑位抬灰。
 *
 * 线程约定与 [VideoEncoder] 相同：[feedFrame] 在 Rust 编码线程经 JNI 同步回调，
 * 其他生命周期方法在导出线程（主线程）串行调用。
 */
class FfmpegVideoEncoder(
    private val ffmpeg: String,
    private val encoder: String,
    rawWidth: Int,
    rawHeight: Int,
    private val fps: Int,
    private val output: File,
    override val usedMime: String,
    private val quality: Int,
) : ExportVideoEncoder {

    companion object {
        private const val TAG = "FfmpegVideoEncoder"

        /** 喂完最后一帧后等 ffmpeg 冲刷编码器 / 写 moov 的上限。 */
        private const val FINISH_TIMEOUT_SEC = 600L
    }

    // 与 Rust `ExportState` / 旧 MediaCodec 路径一致向下取偶。
    private val width = rawWidth and -2
    private val height = rawHeight and -2
    private val frameBytes = width * height * 3 / 2

    private var process: Process? = null
    private var stdin: OutputStream? = null
    private var reader: Thread? = null
    private val frameBuf = ByteArray(frameBytes)
    private val logLock = Any()
    private val logTail = ArrayDeque<String>()
    private var frameCount = 0L

    @Volatile
    override var failure: String? = null
        private set

    override val dropped: Long get() = 0L

    private fun recordFailure(stage: String, t: Throwable) {
        if (failure == null) {
            failure = "$stage: ${t.message ?: t.javaClass.simpleName}"
            Log.e(TAG, "FFmpeg 编码失败（$stage）：$encoder -> ${output.absolutePath}\n${tailLog()}", t)
        }
    }

    private fun appendLog(line: String) {
        synchronized(logLock) {
            if (logTail.size >= 24) logTail.removeFirst()
            logTail.addLast(line)
        }
        if (line.contains("Error", ignoreCase = true) ||
            line.contains("Invalid", ignoreCase = true) ||
            line.contains("No such", ignoreCase = true) ||
            line.contains("not found", ignoreCase = true)
        ) {
            Log.w(TAG, line)
        }
    }

    private fun tailLog(): String = synchronized(logLock) { logTail.joinToString("\n") }

    override fun start() {
        val args = buildArgs()
        output.parentFile?.mkdirs()
        val cmd = mutableListOf(ffmpeg)
        cmd += args
        Log.i(TAG, "ffmpeg encoder started: ${width}x$height @${fps}fps encoder=$encoder mime=$usedMime quality=$quality -> ${output.absolutePath}")
        Log.i(TAG, "ffmpeg cmd: ${cmd.joinToString(" ")}")
        val p = ProcessBuilder(cmd)
            .redirectErrorStream(true)
            .start()
        process = p
        stdin = p.outputStream
        reader = Thread({
            runCatching {
                p.inputStream.bufferedReader().useLines { lines ->
                    lines.forEach { line ->
                        appendLog(line)
                    }
                }
            }
        }, "dpr-ffmpeg-enc-log").apply {
            isDaemon = true
            start()
        }
    }

    private fun buildArgs(): List<String> {
        val args = mutableListOf(
            "-hide_banner",
            "-y",
            "-loglevel", "warning",
            "-f", "rawvideo",
            "-pix_fmt", "nv12",
            "-video_size", "${width}x$height",
            "-framerate", "$fps",
            "-i", "pipe:0",
            "-an",
            "-c:v", encoder,
            "-pix_fmt", "yuv420p",
            // 输入帧是 BT.601 全范围，与旧 MediaCodec 路径的全范围声明保持一致。
            "-color_range", "pc",
            "-colorspace", "smpte170m",
            "-color_primaries", "smpte170m",
            "-color_trc", "smpte170m",
        )
        when (encoder) {
            "libx264", "libx265" -> {
                args += listOf(
                    "-crf", quality.coerceIn(0, 51).toString(),
                    // 桌面端不指定 preset（默认 medium）；手机上 1080p60 用 medium 会明显慢于渲染，
                    // 这里用 veryfast 保持可用吞吐，码率/质量仍由同一 CRF 控制。
                    "-preset", "veryfast",
                )
            }
            "mpeg4" -> {
                args += listOf("-q:v", quality.coerceIn(1, 31).toString())
            }
            else -> Unit
        }
        args += listOf(
            "-movflags", "+faststart",
            "-f", "mp4",
            output.absolutePath,
        )
        return args
    }

    override fun feedFrame(yuv: ByteBuffer, frameIndex: Int): Boolean {
        if (failure != null) return false
        val out = stdin ?: run {
            recordFailure("feedFrame", IllegalStateException("ffmpeg stdin 尚未就绪"))
            return false
        }
        return try {
            val src = yuv.duplicate()
            src.position(0)
            if (src.remaining() < frameBytes) {
                recordFailure(
                    "feedFrame",
                    IllegalStateException("帧数据不足：第 $frameIndex 帧只有 ${src.remaining()} 字节，需要 $frameBytes"),
                )
                return false
            }
            src.limit(frameBytes)
            src.get(frameBuf, 0, frameBytes)
            // 同步写管道：ffmpeg 编码慢时这里自然阻塞，Rust 侧已改成阻塞背压，不再丢帧。
            out.write(frameBuf, 0, frameBytes)
            frameCount++
            true
        } catch (t: Throwable) {
            recordFailure("feedFrame", t)
            false
        }
    }

    override fun finish() {
        try {
            val p = process
            if (failure == null && p != null) {
                runCatching { stdin?.close() }
                stdin = null
                val done = p.waitFor(FINISH_TIMEOUT_SEC, TimeUnit.SECONDS)
                if (!done) {
                    p.destroyForcibly()
                    runCatching { p.waitFor(5, TimeUnit.SECONDS) }
                    recordFailure("finish", IllegalStateException("ffmpeg 收尾超时 ${FINISH_TIMEOUT_SEC}s"))
                } else {
                    // 先等日志线程把尾部错误读完，再按退出码判断，避免报错信息为空。
                    runCatching { reader?.join(2_000) }
                    if (p.exitValue() != 0) {
                        val detail = tailLog().trim().ifBlank { "退出码 ${p.exitValue()}" }
                        recordFailure("finish", IllegalStateException("ffmpeg 退出码 ${p.exitValue()}：$detail"))
                    }
                }
            } else {
                runCatching { stdin?.close() }
                stdin = null
                p?.let {
                    runCatching { it.destroyForcibly() }
                    runCatching { it.waitFor(5, TimeUnit.SECONDS) }
                }
            }
            runCatching { reader?.join(2_000) }
        } catch (t: Throwable) {
            recordFailure("finish", t)
        } finally {
            process = null
            stdin = null
            reader = null
            Log.i(TAG, "ffmpeg encoder finished: input=$frameCount failure=$failure")
        }
    }

    override fun release() {
        runCatching { stdin?.close() }
        stdin = null
        process?.let {
            runCatching { it.destroyForcibly() }
            runCatching { it.waitFor(5, TimeUnit.SECONDS) }
        }
        process = null
        runCatching { reader?.join(1_000) }
        reader = null
        Log.i(TAG, "ffmpeg encoder released: input=$frameCount")
    }
}
