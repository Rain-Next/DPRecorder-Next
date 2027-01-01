package app.DPRecorder.Next.engine

import app.DPRecorder.Next.i18n.tr

import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMuxer
import android.os.SystemClock
import android.util.Log
import java.io.Closeable
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Arrays
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * 用 Android 原生 MediaCodec / MediaMuxer 给无声视频配回声音，替代缺失的 ffmpeg 子进程。
 *
 * 视频轨是 MediaCodec 已经编好的 H.264，这里 [MediaExtractor] 读出来直接 [MediaMuxer.writeSampleData]
 * 流拷贝（不解码、不重编）；音频轨边解码、边线性插值重采样到 48 kHz / 立体声、边混入
 * 固定 1024 帧的小块并立刻送 AAC 编码器，**不保留整段 PCM**（R05）。
 *
 * 性能要点（22.5s 音频从 10.8s → ~1s）：
 *  * `MediaCodec.dequeue*` 的超时参数是**微秒**，不是毫秒。旧代码传 20_000（=20ms）并在
 *    每块里串行等输入/输出，1056 个 AAC 块光等待就吃掉十秒。现在输入/输出都用 0 微秒
 *    非阻塞轮询，只有真正空闲时才短等 2ms。
 *  * 解码块在 [AudioStream.pump] 里一次性重采样 + 施加增益并转成 48k 立体声 float，
 *    混音时只剩纯数组加法（按连续区间批量拷贝），不再逐帧做 `floor`/除法/跨块检查。
 *  * 16bit PCM 用批量 `ShortBuffer.put` 替代逐样本 `ByteBuffer.putShort`；
 *    不启用 float PCM 输入（部分编码器虽接受 float 配置，实际分配的 input buffer
 *    仍按 16bit 尺寸，会在第 1 块就 `BufferOverflowException`）。
 *
 * 峰值内存约为「两条音轨各一个解码/重采样块 + 8 KiB 混音块 + 编码器缓冲」，与谱面时长无关。
 */
object AudioMuxMedia {
    private const val TAG = "AudioMuxMedia"
    private const val RATE = 48000
    private const val CHANNELS = 2
    private const val AAC_FRAME = 1024
    /** 非阻塞轮询（微秒）。 */
    private const val POLL_US = 0L
    /** 编解码器暂时没活干时的短等待（微秒），避免忙等占满 CPU。 */
    private const val IDLE_WAIT_US = 2_000L
    /** 解码 / 编码连续无进展超过这个时长就判故障，避免损坏音频永久卡住混音（R06）。 */
    private const val STALL_TIMEOUT_MS = 15_000L

    /**
     * 把音乐与打击音混进 [video]，写到 [out]。返回 null 表示成功。
     *
     * @param startSec 视频第 0 秒对应音乐里的第几秒；正数从音乐中间裁，负数前面补静音。
     * @param durationSec 视频时长；音频按它裁齐，短了补静音。
     * @param volume 音乐音量；打击音已经按音效音量处理过，不再乘。
     */
    fun mux(
        video: File,
        music: File?,
        sfx: File?,
        startSec: Double,
        durationSec: Double,
        volume: Float,
        out: File,
        videoFd: java.io.FileDescriptor? = null,
        outFd: java.io.FileDescriptor? = null,
        musicLeft: Float = 1f,
        musicRight: Float = 1f,
        sfxLeft: Float = 1f,
        sfxRight: Float = 1f,
        limitThreshold: Float = 0.5f,
        forceLimit: Boolean = true,
    ): String? = runCatching {
        val t0 = SystemClock.elapsedRealtime()
        val totalFrames = max(1, (durationSec * RATE).roundToInt())
        val seekUs = if (startSec > 0) (startSec * 1_000_000).toLong() else 0L
        val leadFrames = if (startSec < 0) (-startSec * RATE).roundToInt() else 0
        val limitUs = (totalFrames * 1_000_000L) / RATE
        val vol = volume.coerceIn(0f, 1f)

        val musicStream = music?.takeIf { it.isFile }?.let {
            AudioStream(
                it, seekUs, leadFrames, limitUs,
                vol * musicLeft.coerceAtLeast(0f), vol * musicRight.coerceAtLeast(0f),
            )
        }
        val sfxStream = sfx?.takeIf { it.isFile && it.length() > 44 }?.let {
            AudioStream(
                it, 0L, 0, limitUs,
                1f * sfxLeft.coerceAtLeast(0f), 1f * sfxRight.coerceAtLeast(0f),
            )
        }
        try {
            // 音效限幅（对应桌面 `alimiter`，只作用于打击音轨；阈值 0.0625~1）。
            val sfxLimit = if (forceLimit) limitThreshold.coerceIn(0.0625f, 1f) else 0f
            muxVideoAndAudio(video, musicStream, sfxStream, totalFrames, out, videoFd, outFd, sfxLimit)
        } finally {
            runCatching { musicStream?.close() }
            runCatching { sfxStream?.close() }
        }
        Log.i(
            TAG,
            "mux ok: music=${music?.name ?: "-"} sfx=${sfx?.name ?: "-"} " +
                "frames=$totalFrames elapsed=${SystemClock.elapsedRealtime() - t0}ms",
        )
        null
    }.getOrElse {
        Log.e(TAG, "mux failed: ${it.stackTraceToString()}")
        out.delete()
        tr("混音失败（MediaCodec）：{0}", it.message ?: it.javaClass.simpleName)
    }

    /**
     * 单条音轨的流式解码 + 重采样器。
     *
     * 每个解码块在 [pump] 内一次性线性插值到 48 kHz 立体声并乘好 [gain]，
     * 之后 [buf] 就是可直接累加的目标时间轴 PCM（帧号 = 相对 seek 点的 48k 帧号）。
     * * 目标帧 `g` 对应源流第 `g - leadFrames` 帧；
     * * 音乐正偏移时通过 extractor.seekTo 定位，并以 seekUs 为原点去掉更早样本（R14）；
     * * 负偏移由 `leadFrames` 在目标时间轴前置静音实现；
     * * 音频短于视频或出现解码空洞时补静音。
     */
    private class AudioStream(
        private val file: File,
        private val seekUs: Long,
        private val leadFrames: Int,
        private val limitUs: Long,
        private val gainL: Float,
        private val gainR: Float,
    ) : Closeable {
        private val extractor = MediaExtractor()
        private var codec: MediaCodec? = null
        private var srcRate = 48000
        private var srcCh = CHANNELS
        private var encoding = MediaCodec.INFO_TRY_AGAIN_LATER // 默认 16bit PCM
        private var sawOutputFormat = false
        private var inputEof = false
        private var eos = false

        /** 已重采样到 48 kHz / 立体声并乘好增益的解码块。 */
        private var buf = FloatArray(0)
        /** [buf] 首帧在「相对 seek 点的 48 kHz 时间轴」上的帧号。 */
        private var bufStartFrame = -1L
        private var bufEndFrame = -1L
        /** 目标时间轴上 `tUs >= limitUs` 的第一帧（源流帧号）。 */
        private val limitFrames: Long = (limitUs * RATE + 999_999L) / 1_000_000L

        private val info = MediaCodec.BufferInfo()

        init {
            val (track, format) = findAudioTrack(extractor, file)
                ?: throw IllegalStateException(tr("音频里没有音轨：{0}", file.name))
            val mime = format.getString(MediaFormat.KEY_MIME)
                ?: throw IllegalStateException(tr("音频轨没有 mime：{0}", file.name))
            srcRate = format.getInteger(MediaFormat.KEY_SAMPLE_RATE)
            srcCh = format.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
            try {
                extractor.selectTrack(track)
                if (seekUs > 0) extractor.seekTo(seekUs, MediaExtractor.SEEK_TO_CLOSEST_SYNC)
                val dec = MediaCodec.createDecoderByType(mime)
                codec = dec
                dec.configure(format, null, null, 0)
                dec.start()
            } catch (err: Exception) {
                close()
                throw err
            }
        }

        /** 把 [frames] 帧混入 [out] 的 [outOffset] 起（累加，不覆盖已有轨道）。 */
        fun fill(targetFrame: Int, out: FloatArray, outOffset: Int, frames: Int) {
            var written = 0
            while (written < frames) {
                val g = targetFrame + written
                // 负 offset 的前导静音整段跳过，不逐帧循环。
                if (g < leadFrames) {
                    written += min(frames - written, leadFrames - g)
                    continue
                }
                val srcFrame = (g - leadFrames).toLong()
                if (srcFrame >= limitFrames) break
                if (bufStartFrame < 0 || srcFrame < bufStartFrame || srcFrame >= bufEndFrame) {
                    if (!pumpUntil(srcFrame)) {
                        written++
                        continue
                    }
                }
                val avail = min(
                    min((frames - written).toLong(), bufEndFrame - srcFrame),
                    limitFrames - srcFrame,
                ).toInt()
                val dstBase = outOffset + written * CHANNELS
                val srcBase = (srcFrame - bufStartFrame).toInt() * CHANNELS
                var i = 0
                val n = avail * CHANNELS
                while (i < n) {
                    out[dstBase + i] += buf[srcBase + i]
                    i++
                }
                written += avail
            }
        }

        /** 拉解码块直到覆盖源帧 [from]；追不上或已到末尾返回 false（该帧补静音）。 */
        private fun pumpUntil(from: Long): Boolean {
            if (bufStartFrame >= 0 && from >= bufStartFrame && from < bufEndFrame) return true
            if (eos) return false
            // 当前块整体还在 [from] 之后（起始 / 中途空洞）：不能再 pump 下一块，
            // 否则这一块会被下一次 pump 覆盖丢掉，空洞之后整段音乐被逐帧吞掉。
            // 保留现有块，让 fill 补静音直到 srcFrame 追上来。
            if (bufStartFrame >= 0 && from < bufStartFrame) return false
            while (!eos) {
                if (!pump()) break
                if (from >= bufStartFrame && from < bufEndFrame) return true
                if (bufStartFrame > from) return false
            }
            return false
        }

        /** 拉出下一个有效解码块并重采样到 48k 立体声；返回 false 表示流结束。 */
        private fun pump(): Boolean {
            val dec = codec ?: return false
            var lastProgress = SystemClock.elapsedRealtime()
            while (true) {
                var progressed = false
                if (!inputEof) {
                    // 非阻塞喂输入：解码器通常要 2~4 个包才吐一块 PCM，
                    // 旧写法每次泵只喂一个包再阻塞 20ms 等输出，是混音慢的主因。
                    val idx = dec.dequeueInputBuffer(POLL_US)
                    if (idx >= 0) {
                        val input = dec.getInputBuffer(idx) ?: return false
                        val size = extractor.readSampleData(input, 0)
                        if (size < 0) {
                            dec.queueInputBuffer(idx, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                            inputEof = true
                        } else {
                            dec.queueInputBuffer(idx, 0, size, extractor.sampleTime, 0)
                            extractor.advance()
                        }
                        progressed = true
                    }
                }
                when (val o = dec.dequeueOutputBuffer(info, IDLE_WAIT_US)) {
                    MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                        val f = dec.outputFormat
                        srcRate = f.getInteger(MediaFormat.KEY_SAMPLE_RATE, srcRate)
                        srcCh = f.getInteger(MediaFormat.KEY_CHANNEL_COUNT, srcCh)
                        encoding = f.getInteger(MediaFormat.KEY_PCM_ENCODING, encoding)
                        sawOutputFormat = true
                        progressed = true
                    }
                    MediaCodec.INFO_TRY_AGAIN_LATER -> {}
                    else -> if (o >= 0) {
                        val output = dec.getOutputBuffer(o)
                        var gotChunk = false
                        val eof = info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0
                        // seek 到关键帧后，解码器仍可能吐出早于 seekUs 的样本，直接丢掉（R14）。
                        if (output != null && info.size > 0 && sawOutputFormat &&
                            info.presentationTimeUs >= seekUs
                        ) {
                            output.position(info.offset)
                            output.limit(info.offset + info.size)
                            val pcm = toFloat(output, encoding)
                            if (pcm.isNotEmpty() && srcCh > 0 && srcRate > 0) {
                                // 以 seekUs 为原点：seek 后 presentationTimeUs 仍是文件绝对时间，
                                // 旧代码直接拿它当相对帧号，会导致正 offset 的音乐被整体错位。
                                val startUs = (info.presentationTimeUs - seekUs).coerceAtLeast(0L)
                                val startFrame = floor(startUs * RATE / 1_000_000.0).toLong()
                                val srcFrames = pcm.size / srcCh
                                val step = srcRate.toDouble() / RATE
                                val outFrames = max(1, ceil(srcFrames / step).toInt() + 1)
                                val resampled = FloatArray(outFrames * CHANNELS)
                                var srcPos = 0.0
                                var i = 0
                                while (i < outFrames) {
                                    val f0 = min(floor(srcPos).toInt(), srcFrames - 1)
                                    val frac = (srcPos - f0).toFloat()
                                    val base = f0 * srcCh
                                    val nextBase = min(f0 + 1, srcFrames - 1) * srcCh
                                    val dst = i * CHANNELS
                                    for (c in 0 until CHANNELS) {
                                        val sc = min(c, srcCh - 1)
                                        val a = pcm[base + sc]
                                        val b = pcm[nextBase + sc]
                                        resampled[dst + c] = (a + (b - a) * frac) * (if (c == 0) gainL else gainR)
                                    }
                                    srcPos += step
                                    i++
                                }
                                buf = resampled
                                bufStartFrame = startFrame
                                bufEndFrame = startFrame + outFrames
                                gotChunk = true
                            }
                        }
                        dec.releaseOutputBuffer(o, false)
                        progressed = true
                        if (eof) eos = true
                        if (gotChunk) return true
                        if (eof) return false
                    }
                }
                if (!progressed && SystemClock.elapsedRealtime() - lastProgress > STALL_TIMEOUT_MS) {
                    throw IllegalStateException(tr("音频解码无进展超时：{0}", file.name))
                }
                if (progressed) lastProgress = SystemClock.elapsedRealtime()
            }
        }

        override fun close() {
            runCatching { codec?.stop() }
            runCatching { codec?.release() }
            codec = null
            runCatching { extractor.release() }
        }
    }

    /** 找第一个音频轨，返回 (轨号, 格式)。 */
    private fun findAudioTrack(extractor: MediaExtractor, file: File): Pair<Int, MediaFormat>? {
        extractor.setDataSource(file.absolutePath)
        for (i in 0 until extractor.trackCount) {
            val f = extractor.getTrackFormat(i)
            if (f.getString(MediaFormat.KEY_MIME)?.startsWith("audio/") == true) return i to f
        }
        return null
    }

    /** 把解码缓冲区里的 PCM（16bit / float / 8bit）转成交错 float。 */
    private fun toFloat(buf: ByteBuffer, encoding: Int): FloatArray {
        buf.order(ByteOrder.LITTLE_ENDIAN)
        val n = buf.remaining()
        return when (encoding) {
            AudioFormat.ENCODING_PCM_FLOAT -> FloatArray(n / 4).apply { buf.asFloatBuffer().get(this) }
            AudioFormat.ENCODING_PCM_8BIT -> FloatArray(n) { (buf.get().toInt() - 128) / 128f }
            else -> {
                // 批量拿到 short[]，再做一次紧循环转换，避免每样本一次 ByteBuffer.getShort。
                val shorts = ShortArray(n / 2)
                buf.asShortBuffer().get(shorts)
                FloatArray(shorts.size) { shorts[it] / 32768f }
            }
        }
    }

    /** 创建 16bit PCM 输入的 AAC 编码器。 */
    private fun createEncoder(): MediaCodec {
        val af = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, RATE, CHANNELS)
        af.setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC)
        // 与桌面 ffmpeg 导出（-c:a aac -b:a 320k）保持一致。
        af.setInteger(MediaFormat.KEY_BIT_RATE, 320_000)
        val enc = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC)
        try {
            enc.configure(af, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            enc.start()
        } catch (err: Exception) {
            runCatching { enc.release() }
            throw err
        }
        return enc
    }

    /** 视频流拷贝 + 把流式混出的 PCM 编成 AAC，一起写进 MP4。 */
    private fun muxVideoAndAudio(
        video: File,
        music: AudioStream?,
        sfx: AudioStream?,
        totalFrames: Int,
        out: File,
        videoFd: java.io.FileDescriptor? = null,
        outFd: java.io.FileDescriptor? = null,
        sfxLimit: Float = 0f,
    ) {
        val muxer = if (outFd != null) {
            MediaMuxer(outFd, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        } else {
            MediaMuxer(out.absolutePath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        }
        val vExtractor = MediaExtractor()
        var enc: MediaCodec? = null
        var muxerStarted = false
        try {
            if (videoFd != null) vExtractor.setDataSource(videoFd)
            else vExtractor.setDataSource(video.absolutePath)
            var vTrack = -1
            var vSrcTrack = -1
            var vMaxBuf = 2_000_000
            for (i in 0 until vExtractor.trackCount) {
                val f = vExtractor.getTrackFormat(i)
                if (f.getString(MediaFormat.KEY_MIME)?.startsWith("video/") == true) {
                    vSrcTrack = i
                    vMaxBuf = f.getInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 2_000_000)
                    vTrack = muxer.addTrack(f)
                    break
                }
            }
            if (vTrack < 0) throw IllegalStateException(tr("视频里没有视频轨"))

            val encoder = createEncoder()
            enc = encoder
            val info = MediaCodec.BufferInfo()
            val chunk = FloatArray(AAC_FRAME * CHANNELS)
            val sfxChunk = FloatArray(AAC_FRAME * CHANNELS)
            val pcmShort = ShortArray(AAC_FRAME * CHANNELS)

            var pos = 0
            var inputDone = false
            var gotEos = false
            var aTrack = -1
            var lastProgress = SystemClock.elapsedRealtime()

            /** 送一帧 AAC 输入（混音就在这一步逐块完成）。 */
            fun feedNext(timeoutUs: Long): Boolean {
                if (inputDone) return false
                val idx = encoder.dequeueInputBuffer(timeoutUs)
                if (idx < 0) return false
                val buf = encoder.getInputBuffer(idx) ?: return false
                buf.clear()
                if (pos < totalFrames) {
                    val frames = min(AAC_FRAME, totalFrames - pos)
                    val samples = frames * CHANNELS
                    Arrays.fill(chunk, 0, samples, 0f)
                    music?.fill(pos, chunk, 0, frames)
                    if (sfx != null) {
                        Arrays.fill(sfxChunk, 0, samples, 0f)
                        sfx.fill(pos, sfxChunk, 0, frames)
                        if (sfxLimit > 0f) {
                            // 音效限幅：把打击音轨峰值压到阈值内，再与音乐相加。
                            var j = 0
                            while (j < samples) {
                                val v = sfxChunk[j]
                                chunk[j] += if (v > sfxLimit) sfxLimit else if (v < -sfxLimit) -sfxLimit else v
                                j++
                            }
                        } else {
                            var j = 0
                            while (j < samples) {
                                chunk[j] += sfxChunk[j]
                                j++
                            }
                        }
                    }
                    val byteCount = samples * 2
                    if (buf.capacity() < byteCount) {
                        throw IllegalStateException(tr("AAC 输入缓冲过小：{0} < {1}", buf.capacity(), byteCount))
                    }
                    buf.order(ByteOrder.LITTLE_ENDIAN)
                    var i = 0
                    while (i < samples) {
                        val v = chunk[i]
                        pcmShort[i] = (if (v > 1f) 1f else if (v < -1f) -1f else v)
                            .times(32767f).toInt().toShort()
                        i++
                    }
                    buf.asShortBuffer().put(pcmShort, 0, samples)
                    encoder.queueInputBuffer(idx, 0, byteCount, pos * 1_000_000L / RATE, 0)
                    pos += frames
                } else {
                    encoder.queueInputBuffer(idx, 0, 0, pos * 1_000_000L / RATE, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                    inputDone = true
                }
                return true
            }

            /** 取一个 AAC 输出块写进 muxer；返回是否有进展。 */
            fun drainOnce(timeoutUs: Long): Boolean {
                when (val o = encoder.dequeueOutputBuffer(info, timeoutUs)) {
                    MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                        // 先协商设备实际输出格式（含 csd-0）再 addTrack / start（R15）。
                        if (!muxerStarted) {
                            aTrack = muxer.addTrack(encoder.outputFormat)
                            muxer.start()
                            muxerStarted = true
                        }
                        return true
                    }
                    MediaCodec.INFO_TRY_AGAIN_LATER -> return false
                    else -> if (o >= 0) {
                        val buf = encoder.getOutputBuffer(o)
                        if (buf != null && info.size > 0 && muxerStarted) {
                            buf.position(info.offset)
                            buf.limit(info.offset + info.size)
                            muxer.writeSampleData(aTrack, buf, info)
                        }
                        val eof = info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0
                        encoder.releaseOutputBuffer(o, false)
                        if (eof) gotEos = true
                        return true
                    }
                }
                return false
            }

            // 先让编码器吐出输出格式，muxer 启动后才能写视频样本。
            var primed = false
            while (!primed) {
                var progressed = feedNext(POLL_US)
                if (drainOnce(IDLE_WAIT_US)) {
                    progressed = true
                    primed = muxerStarted
                }
                if (!primed) {
                    if (!progressed && SystemClock.elapsedRealtime() - lastProgress > STALL_TIMEOUT_MS) {
                        throw IllegalStateException(tr("AAC 编码器初始化超时"))
                    }
                    if (progressed) lastProgress = SystemClock.elapsedRealtime()
                }
            }

            // 视频：直接流拷贝；按输入实际帧大小动态扩容，避免高码率大帧被截断（R16）。
            val vCopyStart = SystemClock.elapsedRealtime()
            val vInfo = MediaCodec.BufferInfo()
            vExtractor.selectTrack(vSrcTrack)
            var maxBuf = vMaxBuf.coerceAtLeast(262_144)
            var vBuf = ByteBuffer.allocateDirect(maxBuf)
            while (true) {
                val size = vExtractor.readSampleData(vBuf, 0)
                if (size < 0) break
                if (size >= vBuf.capacity()) {
                    maxBuf = maxOf(maxBuf * 2, size * 2)
                    vBuf = ByteBuffer.allocateDirect(maxBuf)
                    continue
                }
                vInfo.offset = 0
                vInfo.size = size
                vInfo.presentationTimeUs = vExtractor.sampleTime
                vInfo.flags = vExtractor.sampleFlags
                muxer.writeSampleData(vTrack, vBuf, vInfo)
                vExtractor.advance()
            }
            val vCopyMs = SystemClock.elapsedRealtime() - vCopyStart

            // 音频：先排空已就绪的输出，再非阻塞喂一块输入；只有空闲时才短等 2ms。
            // 旧代码每块都阻塞 20ms 等 encoder/decoder，10 秒音频要花 10 秒。
            val aStart = SystemClock.elapsedRealtime()
            lastProgress = SystemClock.elapsedRealtime()
            while (!gotEos) {
                var progressed = false
                while (!gotEos && drainOnce(POLL_US)) progressed = true
                if (gotEos) break
                if (feedNext(POLL_US)) progressed = true
                if (!progressed && drainOnce(IDLE_WAIT_US)) progressed = true
                if (!progressed && SystemClock.elapsedRealtime() - lastProgress > STALL_TIMEOUT_MS) {
                    throw IllegalStateException(tr("AAC 编码无进展超时"))
                }
                if (progressed) lastProgress = SystemClock.elapsedRealtime()
            }
            Log.i(TAG, "mux phases: video_copy=${vCopyMs}ms audio_mix=${SystemClock.elapsedRealtime() - aStart}ms")
            encoder.stop()
            enc = null
        } finally {
            runCatching { enc?.stop() }
            runCatching { enc?.release() }
            vExtractor.release()
            if (muxerStarted) muxer.stop()
            muxer.release()
        }
    }
}
