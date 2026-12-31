package app.DPRecorder.Next.engine

import app.DPRecorder.Next.i18n.tr

import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.util.Range
import kotlin.math.floor

/**
 * 导出启动前按设备真实视频编码器能力校验分辨率与帧率。
 *
 * 4K@240fps 之类的组合会在几秒内把输入缓冲堆满、触发整机低内存杀进程；
 * 与其让用户等到渲染中途崩溃，不如在入队前就明确告知这台机器的上限，
 * 并给出可一键采用的降级帧率。
 *
 * 只挡「编码器理论上就做不到」或「远超实际可达帧率」的组合；
 * 恰好压线的组合仍允许尝试，由导出管线的超限丢帧兜底。
 */
object ExportCapability {
    data class Limits(
        /** 该分辨率下理论支持的最高帧率。 */
        val maxFps: Double,
        /** 该分辨率下实际可达的最高帧率（设备不报时为 null）。 */
        val achievableFps: Double?,
        val codecName: String,
    )

    /** 优先挑硬件编码器；找不到支持该尺寸的编码器时返回 null。 */
    fun limits(width: Int, height: Int, mime: String, codecName: String = ""): Limits? {
        val list = MediaCodecList(MediaCodecList.ALL_CODECS)
        val infos = if (codecName.isNotBlank()) {
            list.codecInfos.filter { it.name == codecName }
        } else {
            list.codecInfos.filter { it.isEncoder && mime in it.supportedTypes }
        }
        for (info in infos.sortedBy { it.isSoftwareOnly }) {
            val cap = runCatching { info.getCapabilitiesForType(mime).videoCapabilities }.getOrNull()
                ?: continue
            if (!runCatching { cap.isSizeSupported(width, height) }.getOrDefault(false)) continue
            val rates: Range<Double> = runCatching { cap.getSupportedFrameRatesFor(width, height) }.getOrNull()
                ?: continue
            val achievable = runCatching { cap.getAchievableFrameRatesFor(width, height)?.upper }.getOrNull()
            return Limits(rates.upper, achievable, info.name)
        }
        return null
    }

    /** 超限返回给用户的中文提示（含建议帧率），通过返回 null。 */
    fun check(width: Int, height: Int, fps: Int, mime: String, codecName: String = ""): String? {
        val lim = limits(width, height, mime, codecName)
            ?: return tr("设备编码器不支持 {0}x{1}（{2}）", width, height, mime.substringAfterLast('/'))
        // 以理论上限与实际可达上限中较小者为准；实际可达通常是更真实的持续编码能力。
        val ceiling = minOf(lim.maxFps, lim.achievableFps ?: Double.MAX_VALUE)
        if (fps.toDouble() > ceiling + 0.5) {
            val suggest = minOf(floor(ceiling).toInt().coerceIn(1, 240), fps)
            return tr("设备编码器在 {0}x{1} 下最高约 {2} FPS，", width, height, floor(ceiling).toInt()) +
                tr("当前 {0} FPS 会持续丢帧并占用大量内存；建议降到 {1} FPS 或更低分辨率", fps, suggest)
        }
        return null
    }

    /** 给出不超过设备能力的建议帧率（用于「一键降级」）。 */
    fun suggestFps(width: Int, height: Int, fps: Int, mime: String, codecName: String = ""): Int {
        val lim = limits(width, height, mime, codecName) ?: return 60
        val ceiling = minOf(lim.maxFps, lim.achievableFps ?: Double.MAX_VALUE)
        return floor(ceiling).toInt().coerceIn(1, fps)
    }
}
