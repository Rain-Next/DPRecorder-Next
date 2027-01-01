package app.DPRecorder.Next.engine

import java.nio.ByteBuffer

/**
 * Android 导出视频编码器的统一接口。
 *
 * 现在有两条实现：
 *  - [FfmpegVideoEncoder]：随包 FFmpeg（libx264 / libx265 / mpeg4），与桌面端保持同一套编码管线；
 *  - [VideoEncoder]：旧 MediaCodec 硬编，仅在 APK 里没有可用 ffmpeg / 编码器时兜底。
 */
interface ExportVideoEncoder {
    val failure: String?
    val dropped: Long
    val usedMime: String

    fun start()
    fun feedFrame(yuv: ByteBuffer, frameIndex: Int): Boolean
    fun finish()
    fun release()
}
