package app.DPRecorder.Next

import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Color
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.os.Bundle
import android.util.Log
import android.util.TypedValue
import android.view.Gravity
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.TextView
import androidx.activity.ComponentActivity
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.lifecycleScope
import app.DPRecorder.Next.chart.ChartEntry
import app.DPRecorder.Next.engine.EngineEvent
import app.DPRecorder.Next.engine.EngineEvents
import app.DPRecorder.Next.engine.NativeEngine
import app.DPRecorder.Next.i18n.I18n
import app.DPRecorder.Next.i18n.tr
import app.DPRecorder.Next.settings.GameSettings
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.launch
import quad_native.QuadNative
import java.io.File
import java.util.Locale

/**
 * 游玩 / 预览页，跑在独立进程 `:play`。
 *
 * 画面与谱面内 HUD / 暂停 / 结算全部由引擎绘制（和以前一样），这里只保留 QuadSurface
 * 和最薄的原生加载遮罩 / 返回键处理 —— 不再依赖 Compose 运行时。
 */
class PlayActivity : ComponentActivity(), SensorEventListener {

    private var sensorManager: SensorManager? = null
    private var gyroSensor: Sensor? = null
    private var accelSensor: Sensor? = null

    private lateinit var overlay: TextView
    private lateinit var stats: TextView

    private var loading = true
    private var shell = false
    private var started = false
    private var finished = false
    private var failed: String? = null
    private var preview = false
    private var entryName = ""

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        I18n.init(this)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        I18n.init(this)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        applyPreviewFullscreen()

        val entry = entryFromIntent(intent)
        entryName = entry.name
        val configJson = intent?.getStringExtra(EXTRA_CONFIG_JSON)
        preview = intent?.getBooleanExtra(EXTRA_PREVIEW, false) ?: false

        // 0) JNI 上下文：本进程的 ndk-context 与 rustls 校验器。
        NativeEngine.ensureLoaded()
        NativeEngine.warmUp()
        QuadNative.initializeContext(this)

        // 1) 运行环境：数据根与主进程一致，临时目录单独一份。
        val dataRoot = getExternalFilesDir(null) ?: filesDir
        QuadNative.setDataPath(dataRoot.absolutePath)
        val playTemp = File(cacheDir, "play").apply { mkdirs() }
        QuadNative.setTempDir(playTemp.absolutePath)
        QuadNative.setDpi(resources.displayMetrics.densityDpi)

        sensorManager = getSystemService(SENSOR_SERVICE) as? SensorManager
        gyroSensor = sensorManager?.getDefaultSensor(Sensor.TYPE_GYROSCOPE)
        accelSensor = sensorManager?.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)

        // 2) QuadSurface 常驻最底层 + 加载遮罩 / 统计文字。
        val root = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        root.addView(QuadSurface(this), FrameLayout.LayoutParams(-1, -1))

        overlay = TextView(this).apply {
            setTextColor(Color.WHITE)
            setBackgroundColor(Color.parseColor("#FF151517"))
            gravity = Gravity.CENTER
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            text = tr("正在加载谱面…")
            isClickable = false
        }
        root.addView(overlay, FrameLayout.LayoutParams(-1, -1))

        stats = TextView(this).apply {
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
            setPadding(24, 48, 0, 0)
            visibility = android.view.View.GONE
            isClickable = false
        }
        root.addView(stats, FrameLayout.LayoutParams(-1, -1))
        setContentView(root)

        // 3) 先订阅再装载（SharedFlow 无 replay，晚一步会永远停在加载中）。
        lifecycleScope.launch {
            launch(start = CoroutineStart.UNDISPATCHED) {
                EngineEvents.events.collect { event ->
                    when (event) {
                        is EngineEvent.Loading -> {
                            loading = true
                            renderOverlay()
                        }
                        is EngineEvent.LoadingPage -> {
                            shell = true
                            loading = false
                            renderOverlay()
                        }
                        is EngineEvent.Started -> {
                            started = true
                            loading = false
                            renderOverlay()
                        }
                        is EngineEvent.Tick -> {
                            started = true
                            loading = false
                            renderOverlay(event.time, event.state.combo, event.state.score)
                        }
                        is EngineEvent.Finished -> {
                            finished = true
                            renderOverlay()
                        }
                        is EngineEvent.Exited -> finishPlay()
                        is EngineEvent.Failed -> {
                            failed = event.message
                            loading = false
                            renderOverlay()
                            if (shell || started) {
                                android.widget.Toast.makeText(
                                    this@PlayActivity,
                                    tr("加载失败：{0}", event.message.take(120)),
                                    android.widget.Toast.LENGTH_LONG,
                                ).show()
                                finishPlay()
                            }
                        }
                        else -> Unit
                    }
                }
            }
            NativeEngine.loadChart(
                entry.path,
                NativeEngine.GameMode.NORMAL,
                configJson,
                Float.NaN,
                Float.NaN,
                nativeUi = true,
            )
        }

        // 4) 引擎：本进程内 spawn 渲染线程，等 QuadSurface 的 surface 建好。
        // 交互游玩有 QuadSurface 提供窗口，Surface 销毁（切后台）时必须停帧。
        QuadNative.setHeadless(false)
        QuadNative.activityOnCreate(this)
        NativeEngine.startReporting()
    }

    private fun renderOverlay(time: Float = 0f, combo: Int = 0, score: Int = 0) {
        if (failed != null || (loading && !shell && !started)) {
            overlay.visibility = android.view.View.VISIBLE
            overlay.text = if (failed != null) {
                "${tr("加载失败")}\n${failed}\n\n${tr("按返回键退出")}"
            } else {
                "${entryName}\n\n${tr("正在加载谱面…")}"
            }
        } else {
            overlay.visibility = android.view.View.GONE
            val s = GameSettings.load(this)
            if (s.printPreviewStats && preview) {
                stats.visibility = android.view.View.VISIBLE
                stats.text = String.format(Locale.US, tr("时间 %.1fs · 连击 %d · 分数 %d"), time, combo, score)
            } else {
                stats.visibility = android.view.View.GONE
            }
        }
    }

    private fun finishPlay() {
        runCatching { NativeEngine.unload() }
        finish()
    }

    private fun entryFromIntent(intent: Intent?): ChartEntry {
        val path = intent?.getStringExtra(EXTRA_PATH).orEmpty()
        return ChartEntry(
            path = path,
            name = intent?.getStringExtra(EXTRA_NAME).orEmpty(),
            charter = "",
            difficulty = "",
            level = "",
            illustrationPath = null,
            isZip = path.endsWith(".zip", ignoreCase = true),
        )
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        if (finished || !started || failed != null) finishPlay() else NativeEngine.pause()
    }

    override fun onResume() {
        super.onResume()
        applyPreviewFullscreen()
        QuadNative.activityOnResume()
        QuadNative.libActivityOnResume()
        sensorManager?.let { sm ->
            gyroSensor?.let { sm.registerListener(this, it, SensorManager.SENSOR_DELAY_GAME) }
            accelSensor?.let { sm.registerListener(this, it, SensorManager.SENSOR_DELAY_GAME) }
        }
    }

    override fun onPause() {
        sensorManager?.unregisterListener(this)
        QuadNative.libActivityOnPause()
        QuadNative.activityOnPause()
        super.onPause()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) applyPreviewFullscreen()
        QuadNative.libActivityOnWindowFocusChanged(hasFocus)
    }

    override fun onDestroy() {
        QuadNative.libActivityOnDestroy()
        QuadNative.activityOnDestroy()
        QuadNative.releaseContext()
        super.onDestroy()
        android.os.Process.killProcess(android.os.Process.myPid())
    }

    private fun hideSystemBars() {
        WindowCompat.getInsetsController(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
    }

    private fun showSystemBars() {
        WindowCompat.getInsetsController(window, window.decorView).show(WindowInsetsCompat.Type.systemBars())
    }

    private fun applyPreviewFullscreen() {
        if (GameSettings.load(this).previewFullscreen) hideSystemBars() else showSystemBars()
    }

    /** JNI 回调硬约定：名称与签名不能改。 */
    fun onEngineMessage(json: String) {
        if (GameSettings.load(this).printStderr) {
            Log.i(TAG, "engine: ${json.take(400)}")
        }
        EngineEvents.emit(json)
    }

    @Suppress("unused")
    fun setFullScreen(fullscreen: Boolean) {
        if (fullscreen) hideSystemBars() else showSystemBars()
    }

    override fun onSensorChanged(event: SensorEvent) {
        when (event.sensor.type) {
            Sensor.TYPE_GYROSCOPE -> QuadNative.updateGyroScope(
                event.values[0], event.values[1], event.values[2], event.timestamp,
            )
            Sensor.TYPE_ACCELEROMETER -> {
                val x = event.values[0]
                val y = event.values[1]
                val z = event.values[2]
                val roll = Math.atan2((-x).toDouble(), Math.sqrt((y * y + z * z).toDouble())).toFloat()
                val pitch = Math.atan2(y.toDouble(), Math.sqrt((x * x + z * z).toDouble())).toFloat()
                QuadNative.updateGravity(roll, pitch, 0f)
            }
            else -> Log.d(TAG, "unhandled sensor ${event.sensor.name}")
        }
    }

    override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) = Unit

    companion object {
        private const val TAG = "DPRecorder-Play"
        private const val EXTRA_PATH = "dpr.play.path"
        private const val EXTRA_NAME = "dpr.play.name"
        private const val EXTRA_CONFIG_JSON = "dpr.play.config"
        private const val EXTRA_PREVIEW = "dpr.play.preview"

        fun intent(context: Context, entry: ChartEntry, configJson: String, preview: Boolean): Intent =
            Intent(context, PlayActivity::class.java)
                .putExtra(EXTRA_PATH, entry.path)
                .putExtra(EXTRA_NAME, entry.name)
                .putExtra(EXTRA_CONFIG_JSON, configJson)
                .putExtra(EXTRA_PREVIEW, preview)
    }
}
