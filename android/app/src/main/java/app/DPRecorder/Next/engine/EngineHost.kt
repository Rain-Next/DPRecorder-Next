package app.DPRecorder.Next.engine

import app.DPRecorder.Next.i18n.I18n

import app.DPRecorder.Next.i18n.tr

import android.content.Context
import android.util.Log
import app.DPRecorder.Next.CliRenderService
import app.DPRecorder.Next.MainActivity
import app.DPRecorder.Next.settings.GameSettings
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.json.JSONObject
import quad_native.QuadNative
import java.io.File
import java.nio.ByteBuffer

/** 引擎导出宿主：MainActivity 与 CliRenderService 共用同一套实现。 */
interface ExportHost {
    fun beginExport(
        width: Int, height: Int, fps: Int, durationSec: Float,
        output: File, mime: String, quality: Int,
        codecName: String = "", sfxWav: String = "",
        outputFd: java.io.FileDescriptor? = null,
    )

    fun abortExport()
}

/**
 * 引擎与导出队列的进程级宿主（R01）。
 *
 * 之前只有 [MainActivity] 持有引擎上下文与 [ExportQueue]，CLI 广播冷启动时只能尝试
 * `startActivity`，会被 Android 10+ 的后台 Activity 启动限制（BAL）拦掉。现在把宿主
 * 提到对象作用域，由 [CliRenderService] 前台服务或 Activity 附着：
 *  * CLI 冷启动 → `startForegroundService` 拉起服务，服务 attach 引擎，不弹界面；
 *  * 用户打开 App → Activity attach 同一个宿主，复用同一条导出队列；
 *  * 引擎事件由这里唯一收件并驱动队列，UI 打开与否都不影响导出推进。
 *
 * Rust 侧所有回调（`onEngineMessage` / `onExportFrame` / `onExportDone`）都通过
 * `ndk_context` 里保存的那个 Context 按方法名查找，所以 Activity 和服务都把回调
 * 原样转给这里。
 */
object EngineHost : ExportHost {
    private const val TAG = "DPR-EngineHost"

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    @Volatile
    private var host: Context? = null
    /** Application context：detach 后仍可用来查找随包 ffmpeg / 做导出编码器选择。 */
    @Volatile
    private var appContext: Context? = null
    @Volatile
    private var initialized = false
    @Volatile
    private var collectorStarted = false
    /** 事件收集协程；release() 时必须取消，否则重开 App 会再起一个，事件被重复分发。 */
    private var collectorJob: Job? = null
    private var encoder: ExportVideoEncoder? = null
    private var _queue: ExportQueue? = null

    /** 供 UI 与服务访问的唯一导出队列；必须先 [attach]。 */
    val queue: ExportQueue
        get() = _queue ?: error(tr("引擎宿主尚未 attach"))

    fun queueIfReady(): ExportQueue? = _queue

    /** 还有导出任务或编码器未收尾时为 true；服务据此决定何时退出前台。 */
    fun isBusy(): Boolean = _queue?.running == true || encoder != null

    /** 当前宿主是否就是 [who]。 */
    fun isHost(who: Context): Boolean = host === who

    /**
     * 附着引擎宿主。重复调用是幂等的：已经初始化时只更新 Kotlin 侧 host 引用，
     * 不会重建 ndk_context / GL 引擎，避免打断正在跑的导出。
     */
    @Synchronized
    fun attach(context: Context): ExportQueue {
        val app = context.applicationContext
        I18n.init(app)
        if (!initialized) {
            NativeEngine.ensureLoaded()
            NativeEngine.warmUp()
            CliBridge.ensureToken(app)

            // 顺序与 MainActivity 原版一致：initializeContext → setDataPath/...
            // → activityOnCreate（后者会立刻 spawn 渲染线程）。
            QuadNative.initializeContext(context)
            val dataRoot = app.getExternalFilesDir(null) ?: app.filesDir
            QuadNative.setDataPath(dataRoot.absolutePath)
            QuadNative.setTempDir(app.cacheDir.absolutePath)
            QuadNative.setDpi(app.resources.displayMetrics.densityDpi)
            // 主进程界面是 Tauri WebView，没有承载引擎的 SurfaceView：告诉 miniquad
            // 无窗口时也驱动 draw()，否则 engine::run 永不启动、装载/导出一直卡队列。
            QuadNative.setHeadless(true)
            QuadNative.activityOnCreate(context)
            NativeEngine.startReporting()
            initialized = true
            Log.i(TAG, "引擎宿主就绪：${context.javaClass.simpleName}")
        }
        // 桥接层（DprBridge.handle）传入的是 applicationContext；不能用它覆盖已登记的
        // Activity，否则 Activity.onDestroy 的 detach(host !== context) 会直接 return，
        // 引擎与 ndk_context 绑在已销毁的 Activity 上，重开 App 后事件/装载都可能卡住。
        if (host == null || context is android.app.Activity) {
            host = context
        }
        appContext = app
        if (_queue == null) _queue = ExportQueue(this, app)
        if (!collectorStarted) {
            collectorStarted = true
            collectorJob = scope.launch {
                EngineEvents.events.collect { event ->
                    val q = _queue ?: return@collect
                    when (event) {
                        is EngineEvent.Started -> q.onStarted(event.duration, event.offset)
                        is EngineEvent.Failed -> q.onLoadFailed(event.message)
                        is EngineEvent.ExportProgress -> q.onProgress(event.frame, event.total)
                        EngineEvent.ExportDone -> q.onDone("")
                        is EngineEvent.ExportError -> q.onDone(event.message)
                        else -> Unit
                    }
                }
            }
        }
        return _queue!!
    }

    /** 宿主（Activity / 服务）销毁时调用；仍有导出在跑就交给 [CliRenderService] 接管。 */
    @Synchronized
    fun detach(context: Context) {
        if (host !== context) return
        host = null
        if (isBusy()) {
            // Activity 被关时仍有导出在跑：交给前台服务保活；服务自身退出则不重启自己。
            if (context is MainActivity) CliRenderService.start(context.applicationContext)
            return
        }
        release()
    }

    @Synchronized
    private fun release() {
        if (!initialized) return
        QuadNative.libActivityOnDestroy()
        QuadNative.activityOnDestroy()
        QuadNative.releaseContext()
        initialized = false
        // 先取消旧收集协程再清标志：只清标志的话，下次 attach 会再 launch 一个，
        // 而 scope 是对象级常驻的，旧协程永远不会结束 —— 重开 App 后每个引擎事件
        // 会被 N 个收集器各处理一遍（onDone 并发两次混流、onLoadFailed 连坐下一条任务）。
        collectorJob?.cancel()
        collectorJob = null
        collectorStarted = false
        encoder = null
    }

    override fun beginExport(
        width: Int, height: Int, fps: Int, durationSec: Float,
        output: File, mime: String, quality: Int,
        codecName: String, sfxWav: String,
        outputFd: java.io.FileDescriptor?,
    ) {
        val ctx = appContext ?: host
        val ffmpeg = ctx?.let { Ffmpeg.ensure(it) }
        val choice = ffmpeg?.let { Ffmpeg.videoEncoderFor(it, mime) }
        val enc: ExportVideoEncoder = if (ffmpeg != null && choice != null && outputFd == null) {
            Log.i(TAG, "导出编码器：FFmpeg ${choice.first}（$mime -> ${choice.second}）")
            FfmpegVideoEncoder(
                ffmpeg = ffmpeg,
                encoder = choice.first,
                rawWidth = width,
                rawHeight = height,
                fps = fps,
                output = output,
                usedMime = choice.second,
                quality = quality,
            )
        } else {
            when {
                ffmpeg == null -> Log.w(TAG, "未找到随包 ffmpeg，回退 MediaCodec 编码")
                outputFd != null -> Log.w(TAG, "RAM fd 导出，回退 MediaCodec 编码")
                else -> Log.w(TAG, "ffmpeg 缺少可用视频编码器，回退 MediaCodec 编码")
            }
            VideoEncoder(width, height, fps, output, mime, quality, codecName, outputFd)
        }
        enc.start()
        encoder = enc
        NativeEngine.startExport(width, height, fps.toFloat(), durationSec, sfxWav)
    }

    override fun abortExport() {
        NativeEngine.cancelExport()
    }

    /** 由宿主对象的 `onEngineMessage(String)` 转发（方法名是 JNI 硬约定）。 */
    fun onEngineMessage(json: String) {
        try {
            val ctx = host
            if (ctx != null && GameSettings.load(ctx).printStderr) {
                Log.i(MainActivity.TAG, "engine: ${json.take(400)}")
            }
            EngineEvents.emit(json)
        } catch (t: Throwable) {
            Log.e(MainActivity.TAG, "onEngineMessage 异常", t)
        }
    }

    /**
     * 由宿主对象的 `onExportFrame(Ljava/nio/ByteBuffer;II)V` 转发。
     * 从 Rust 经 JNI 回调进来：异常穿出 JNI 边界会被 ART CheckJNI 直接 SIGABRT，整进程闪退。
     */
    fun onExportFrame(yuv: ByteBuffer, frame: Int, total: Int) {
        try {
            encoder?.feedFrame(yuv, frame)
        } catch (t: Throwable) {
            Log.e(MainActivity.TAG, "onExportFrame 异常", t)
        }
    }

    /** 由宿主对象的 `onExportDone(Ljava/lang/String;)V` 转发。同样绝不能把异常抛回 JNI。 */
    fun onExportDone(reason: String) {
        Log.i(MainActivity.TAG, "export done: '$reason'")
        var finalReason = reason
        try {
            // 不能因 encoder 为空就 return：那会让 ExportQueue 永远停在 RUNNING。
            val enc = encoder
            encoder = null
            if (enc != null) {
                if (reason.isEmpty()) {
                    enc.finish()
                    enc.failure?.let { finalReason = it }
                } else {
                    enc.release()
                }
            }
        } catch (t: Throwable) {
            Log.e(MainActivity.TAG, "封装收尾异常", t)
            finalReason = t.message ?: t.javaClass.simpleName
        }
        try {
            EngineEvents.emit(
                if (finalReason.isEmpty()) {
                    JSONObject().put("type", "export_done").toString()
                } else {
                    JSONObject().put("type", "export_error").put("message", finalReason).toString()
                },
            )
        } catch (t: Throwable) {
            Log.e(MainActivity.TAG, "发送导出结果事件异常", t)
        }
    }
}
