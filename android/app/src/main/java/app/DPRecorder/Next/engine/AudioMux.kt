package app.DPRecorder.Next.engine

import app.DPRecorder.Next.i18n.tr

import android.content.Context
import android.util.Log
import java.io.File

/**
 * 给导出的**无声视频**配回声音。
 *
 * 导出视频由 [FfmpegVideoEncoder] 用随包 ffmpeg 编码；这里同样优先用 ffmpeg 完成混音
 * （`-c:v copy` 只重编音频），与桌面端共用一套 FFmpeg 管线。只有 APK 里没有可用 ffmpeg
 * （或 RAM fd 路径不支持文件路径）时才退回 [AudioMuxMedia]（MediaCodec/MediaMuxer）。
 *
 * 两条音轨都要混：
 * * **音乐** —— 谱面里的 `music.ogg/mp3`，按 `startSec` 裁（视频第 0 秒对应文件第几秒）；
 * * **打击音** —— 引擎在开渲前按谱面音头离线合成的一条 wav（`Cmd::Export` 的 `sfx_wav`）。
 *   导出是静音渲染，引擎自己不出声，所以这条轨只能事后混进去；少了它成片就没有「点击音」。
 *
 * 兼容性：仓库历史版本里随包的 ffmpeg 是 3.3.2（见 [Ffmpeg]），所以滤镜写法避免依赖
 * 新版才有的选项（例如不用 `amix normalize=0`，改用 `volume=N` 还原旧版 amix 的 1/N 缩放）。
 */
object AudioMux {

    private const val TAG = "AudioMux"
    private const val SAMPLE_RATE = 48_000

    /**
     * 把音乐与打击音混进 [video]，写到 [out]。
     *
     * @param sfx 引擎合成的打击音轨（wav，时间轴与画面完全对齐）。null / 空文件表示只要音乐。
     * @param startSec 视频第 0 秒对应音乐里的第几秒（引擎的谱面 offset）。
     *                 正数 = 从头裁掉这么多；负数（谱面 offset 为负）= 先用静音垫住。
     * @param durationSec 视频时长；音频按它裁齐，短了补静音（不能反过来把视频截断）。
     * @param volume 音乐音量（设置页「音乐音量」，和播放时听到的一致）。打击音的音量引擎
     *               已经按「音效音量」压过了，这里不再乘一次。
     * @param onWarning 音轨降级时回调可读的中文警告，界面必须告知用户，不能静默报成功（R17）。
     * @return `null` 表示成功，否则是能显示给用户的错误文本。
     */
    fun mux(
        context: Context,
        video: File,
        music: File?,
        startSec: Double,
        durationSec: Double,
        volume: Float,
        out: File,
        sfx: File? = null,
        onWarning: ((String) -> Unit)? = null,
        videoFd: java.io.FileDescriptor? = null,
        outFd: java.io.FileDescriptor? = null,
        musicLeft: Float = 1f,
        musicRight: Float = 1f,
        sfxLeft: Float = 1f,
        sfxRight: Float = 1f,
        limitThreshold: Float = 0.5f,
        forceLimit: Boolean = true,
        loudnessEqualization: Boolean = false,
    ): String? {
        if (videoFd == null && (!video.isFile || video.length() == 0L)) return tr("视频文件是空的")
        val musicFile = music?.takeIf { it.isFile }
        val sfxFile = sfx?.takeIf { it.isFile && it.length() > 44 }

        val order = mutableListOf<Pair<File?, File?>>()
        if (musicFile != null && sfxFile != null) order += musicFile to sfxFile
        if (musicFile != null) order += musicFile to null
        if (sfxFile != null) order += null to sfxFile

        // 两样都没有：直接把无声视频搬过去，不要因为「没声音」让整条导出白跑。
        // RAM 后端（videoFd/outFd 非空）不能用路径读写，交给 MediaMuxer 走 fd 纯视频复制。
        if (order.isEmpty()) {
            if (videoFd == null && outFd == null) {
                val msg = tr("谱面没有可用音轨，输出为无声视频")
                Log.w(TAG, "$msg（music=${music?.absolutePath}, sfx=${sfx?.absolutePath}）")
                onWarning?.invoke(msg)
                return copy(video, out)
            }
            val err = AudioMuxMedia.mux(
                video, null, null, startSec, durationSec, volume, out, videoFd, outFd,
                musicLeft, musicRight, sfxLeft, sfxRight, limitThreshold, forceLimit,
            )
            if (err == null) return null
            onWarning?.invoke(tr("谱面没有可用音轨，且无声视频封装失败：{0}", err))
            return err
        }

        // 统一 FFmpeg 路径：只在有随包 ffmpeg + aac 编码器、且输入输出都是真实文件时使用。
        val ffmpeg = Ffmpeg.ensure(context)?.takeIf { Ffmpeg.hasEncoder(it, "aac") }
        if (ffmpeg != null && videoFd == null && outFd == null) {
            var last = ""
            for ((index, pair) in order.withIndex()) {
                val (m, s) = pair
                val err = muxOnce(
                    ffmpeg, video, m, s, startSec, durationSec, volume, out,
                    musicLeft, musicRight, sfxLeft, sfxRight,
                    limitThreshold, forceLimit, loudnessEqualization,
                )
                if (err == null) {
                    Log.i(TAG, "ffmpeg mux ok: music=${m?.name ?: "-"} sfx=${s?.name ?: "-"}")
                    if (index > 0) {
                        val missing = if (s == null) tr("打击音") else tr("背景音乐")
                        onWarning?.invoke(tr("混音降级：{0} 混入失败，成片缺少该音轨（{1}）", missing, last))
                    }
                    return null
                }
                last = err
                Log.e(TAG, "ffmpeg mux(music=${m?.name ?: "-"}, sfx=${s?.name ?: "-"}) failed: $err")
                out.delete()
            }
            Log.e(TAG, "ffmpeg 所有混音组合都失败（$last），退回无声视频")
            onWarning?.invoke(tr("所有音轨混入失败，成片为无声视频：{0}", last))
            return copy(video, out)
        }

        // 兜底：没有可用 ffmpeg（或 RAM fd 后端）时继续用 MediaCodec / MediaMuxer 混音。
        var last = ""
        for ((index, pair) in order.withIndex()) {
            val (m, s) = pair
            val err = AudioMuxMedia.mux(
                video, m, s, startSec, durationSec, volume, out, videoFd, outFd,
                musicLeft, musicRight, sfxLeft, sfxRight, limitThreshold, forceLimit,
            )
            if (err == null) {
                Log.i(TAG, "MediaCodec mux ok: music=${m?.name ?: "-"} sfx=${s?.name ?: "-"}")
                if (index > 0) {
                    val missing = if (s == null) tr("打击音") else tr("背景音乐")
                    onWarning?.invoke(tr("混音降级：{0} 混入失败，成片缺少该音轨（{1}）", missing, last))
                }
                return null
            }
            last = err
            Log.e(TAG, "MediaCodec mux(music=${m?.name ?: "-"}, sfx=${s?.name ?: "-"}) failed: $err")
            out.delete()
        }
        // 音频出了问题不该让整条导出失败：退回无声视频，但必须明确警告（R17）。
        Log.e(TAG, "所有混音组合都失败（$last），退回无声视频")
        onWarning?.invoke(tr("所有音轨混入失败，成片为无声视频：{0}", last))
        return copy(video, out)
    }

    /** 跑一次 ffmpeg 混音。`music` / `sfx` 传 null 表示这一轨不参与。 */
    private fun muxOnce(
        ffmpeg: String,
        video: File,
        music: File?,
        sfx: File?,
        startSec: Double,
        durationSec: Double,
        volume: Float,
        out: File,
        musicLeft: Float,
        musicRight: Float,
        sfxLeft: Float,
        sfxRight: Float,
        limitThreshold: Float,
        forceLimit: Boolean,
        loudnessEqualization: Boolean,
    ): String? {
        val args = mutableListOf<String>()
        args += listOf("-i", video.absolutePath)

        var next = 1
        var musicIdx = -1
        var sfxIdx = -1
        if (music != null) {
            // 正偏移是「从音乐中间开始」，负偏移是「音乐比画面晚」—— 后者交给 adelay 垫静音。
            if (startSec > 0.001) args += listOf("-ss", fmt(startSec))
            args += listOf("-i", music.absolutePath)
            musicIdx = next++
        }
        if (sfx != null) {
            // 打击音的时间轴已经和画面完全对齐，不能 seek。
            args += listOf("-i", sfx.absolutePath)
            sfxIdx = next++
        }

        val chains = mutableListOf<String>()
        val labels = mutableListOf<String>()

        if (musicIdx >= 0) {
            val parts = mutableListOf<String>()
            // 先统一成立体声：后面 adelay/pan 的双声道参数才能在单声道音乐上成立。
            parts += "aformat=channel_layouts=stereo"
            if (startSec < -0.001) {
                val leadMs = (-startSec * 1000).toLong().coerceAtLeast(0L)
                parts += "adelay=$leadMs|$leadMs"
            }
            if (loudnessEqualization) {
                // LRA 上限 20（ffmpeg 的 loudnorm 合法区间 1..20；写 24 会直接报
                // "Value 24.000000 for parameter 'LRA' out of range"，整条混音失败）。
                parts += "loudnorm=I=-16:LRA=20:TP=-1"
            }
            parts += "aresample=$SAMPLE_RATE:resampler=swr"
            parts += "volume=${fmt(volume.toDouble().coerceAtLeast(0.0))}"
            val left = musicLeft.coerceAtLeast(0f)
            val right = musicRight.coerceAtLeast(0f)
            if (left != 1f || right != 1f) {
                parts += "pan=stereo|c0=${fmt(left.toDouble())}*c0|c1=${fmt(right.toDouble())}*c1"
            }
            parts += "apad" // 音乐比画面短时补静音，配合 -t 裁齐
            chains += "[$musicIdx:a]${parts.joinToString(",")}[am]"
            labels += "[am]"
        }
        if (sfxIdx >= 0) {
            val parts = mutableListOf<String>()
            // 打击音音量已经由引擎合成时按音效音量处理过，这里不再乘一次。
            parts += "volume=1"
            parts += "aformat=channel_layouts=stereo"
            val left = sfxLeft.coerceAtLeast(0f)
            val right = sfxRight.coerceAtLeast(0f)
            if (left != 1f || right != 1f) {
                parts += "pan=stereo|c0=${fmt(left.toDouble())}*c0|c1=${fmt(right.toDouble())}*c1"
            }
            if (forceLimit) {
                // alimiter 的 limit 只收 0.0625 ~ 1，老预设/谱面配置越界时先收一下。
                val lim = limitThreshold.coerceIn(0.0625f, 1f)
                parts += "alimiter=limit=${fmt(lim.toDouble())}:level=false:attack=0.1:release=1"
            }
            parts += "apad"
            chains += "[$sfxIdx:a]${parts.joinToString(",")}[as]"
            labels += "[as]"
        }

        // 3.3.2 的 amix 没有 normalize 选项（4.1 才加），固定把每路乘 1/输入数；
        // 后面补 volume=N 还原（新版 ffmpeg 默认 normalize=1 同样是 1/N，行为一致）。
        if (labels.size == 2) {
            chains += "[am][as]amix=inputs=2:duration=longest,volume=2[a_mix]"
        } else {
            chains += "${labels[0]}anull[a_mix]"
        }
        chains += "[a_mix]alimiter=limit=1.0:level=false:attack=0.1:release=1[a]"
        val filter = chains.joinToString(";")

        args += listOf("-map", "0:v:0", "-map", "[a]")
        args += listOf("-c:v", "copy")
        args += listOf("-c:a", "aac", "-b:a", "320k")
        args += listOf("-filter_complex", filter)
        if (durationSec > 0.05) {
            // apad 是无限长的，不截会一直写下去。音频按视频长度裁齐。
            args += listOf("-t", fmt(durationSec))
        } else {
            // 引擎没把时长报上来（老版本 / 解析失败）：至少别写成无限长，
            // 让输出跟着视频流自然结束。
            args += listOf("-shortest")
        }
        args += listOf("-movflags", "+faststart")
        args += listOf("-f", "mp4", out.absolutePath)

        Log.i(TAG, "ffmpeg mux: ${args.joinToString(" ")}")
        return Ffmpeg.run(ffmpeg, args)
    }

    private fun copy(from: File, to: File): String? = runCatching {
        from.inputStream().use { input ->
            to.outputStream().buffered().use { output -> input.copyTo(output) }
        }
        null
    }.getOrElse { tr("写不出成品：{0}", it.message ?: it.javaClass.simpleName) }

    /** 固定 3 位小数：ffmpeg 认小数点，别让本地化格式插个逗号进来。 */
    private fun fmt(v: Double): String = String.format(java.util.Locale.US, "%.3f", v)
}
