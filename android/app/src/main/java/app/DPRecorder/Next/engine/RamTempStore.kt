package app.DPRecorder.Next.engine

import android.app.ActivityManager
import android.content.Context
import android.media.MediaMuxer
import android.os.MemoryFile
import android.util.Log
import java.io.File
import java.io.FileDescriptor

/**
 * 导出中间文件的 RAM 后端。
 *
 * 普通 app 在 Android 上写不了 `/tmp`（SELinux 拒绝），所以用 `MemoryFile`（ashmem，
 * 实际落在内存里）承载无声临时视频与混音结果：绕开 `/sdcard` 的 FUSE 与媒体扫描，
 * 写盘更快、后台限制更少、也不会在公共目录留下半截垃圾。
 *
 * ashmem 大小固定、不能自动增长，因此按预估码率 + 余量分配；单文件超过安全预算
 * 或设备空闲内存不足时回退到内部 `cacheDir`（同样不走 /sdcard FUSE，但不吃 RAM）。
 * 每个句柄都必须显式 [Handle.close]，否则 ashmem fd 会一直占着内存。
 */
object RamTempStore {
    private const val TAG = "RamTempStore"

    /** 单个 RAM 文件的硬上限：4K 长片可能上 GB，全塞进 RAM 反而会把整机逼进低内存。 */
    private const val MAX_RAM_FILE = 512L * 1024 * 1024

    /** 预留给容器封装与码率波动的余量。 */
    private const val SLACK_BYTES = 48L * 1024 * 1024

    class Handle(
        /** 仅供日志/判空用的占位路径；真正读写走 [fd]。 */
        val file: File,
        val fd: FileDescriptor,
        private val memory: MemoryFile,
    ) {
        val isRam: Boolean = true
        fun close() {
            runCatching { memory.close() }
        }
    }

    /**
     * 按预估字节数申请一个内存文件；不适合时返回 null，调用方回退内部 cacheDir。
     */
    @Volatile
    private var muxerFdSupported: Boolean? = null

    /** 一次性探测本机 MediaMuxer 能否直接吃 MemoryFile 的 ashmem fd。 */
    private fun probeMuxerFd(): Boolean {
        muxerFdSupported?.let { return it }
        val probe = runCatching { MemoryFile("dpr_muxer_probe", 64 * 1024) }.getOrElse {
            muxerFdSupported = false
            return false
        }
        val fd = fileDescriptorOf(probe)
        val ok = fd != null && runCatching {
            // 只构造 + release 测不出来：nativeStart() 在 ashmem fd 上会抛
            // IllegalStateException("Failed to start the muxer")（ashmem 不支持 MediaMuxer
            // 需要的随机写/裁剪），而构造本身不会失败。必须 addTrack + start + stop 才算通过。
            val fmt = android.media.MediaFormat.createVideoFormat(
                android.media.MediaFormat.MIMETYPE_VIDEO_AVC, 16, 16,
            ).apply {
                setInteger(
                    android.media.MediaFormat.KEY_COLOR_FORMAT,
                    android.media.MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible,
                )
            }
            val mux = MediaMuxer(fd, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
            try {
                mux.addTrack(fmt)
                mux.start()
                mux.stop()
            } finally {
                runCatching { mux.release() }
            }
            true
        }.getOrElse {
            Log.w(TAG, "MediaMuxer 不支持 ashmem fd（start 失败），回退内部缓存", it)
            false
        }
        runCatching { probe.close() }
        muxerFdSupported = ok
        return ok
    }

    fun allocate(name: String, expectedBytes: Long, context: Context): Handle? {
        if (!probeMuxerFd()) return null
        if (expectedBytes < 0 || expectedBytes > MAX_RAM_FILE - SLACK_BYTES) return null
        val availMem = runCatching {
            val am = context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
            val info = ActivityManager.MemoryInfo()
            am?.getMemoryInfo(info)
            info.availMem
        }.getOrDefault(0L)
        // 至多占当前可用内存的 1/4，宁可回退内部缓存也不能挤爆系统。
        val budget = minOf(MAX_RAM_FILE, availMem / 4)
        val size = expectedBytes + SLACK_BYTES
        if (budget <= 0 || size > budget) return null

        val memory = runCatching { MemoryFile("dpr_$name", size.toInt()) }.getOrElse {
            Log.w(TAG, "MemoryFile($name, $size) 失败，回退内部缓存", it)
            return null
        }
        val fd = fileDescriptorOf(memory)
        if (fd == null) {
            memory.close()
            return null
        }
        Log.i(TAG, "RAM 临时文件 $name: ${size / (1024 * 1024)}MB (avail=${availMem / (1024 * 1024)}MB)")
        return Handle(File("/dev/ashmem/dpr_$name"), fd, memory)
    }

    /**
     * `MemoryFile.getFileDescriptor()` 从 Android 10 起标为 @hide（@UnsupportedAppUsage），
     * compileSdk 36 里不再暴露给 Kotlin；这里反射取得同一个 fd（不 dup，生命周期随 MemoryFile）。
     * 目标 sdk 28 + 带 @UnsupportedAppUsage 的 greylist 接口可调用；若设备仍限制，
     * 返回 null 由调用方回退内部 cacheDir，不影响导出功能。
     */
    private fun fileDescriptorOf(memory: MemoryFile): FileDescriptor? = runCatching {
        val m = MemoryFile::class.java.getDeclaredMethod("getFileDescriptor")
        m.isAccessible = true
        m.invoke(memory) as FileDescriptor
    }.getOrElse {
        Log.w(TAG, "取 MemoryFile fd 失败（隐藏 API 受限），回退内部缓存", it)
        null
    }

    /** 内部高速缓存目录（非 /sdcard FUSE，不触发媒体扫描）。 */
    fun cacheDir(context: Context): File =
        File(context.cacheDir, "export").apply { mkdirs() }
}
