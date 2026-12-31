package app.DPRecorder.Next

import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.net.Uri
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import android.util.Log
import android.view.WindowManager
import androidx.activity.enableEdgeToEdge
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import app.DPRecorder.Next.engine.EngineHost
import app.DPRecorder.Next.i18n.I18n
import app.DPRecorder.Next.settings.GameSettings
import quad_native.QuadNative

/**
 * Android 宿主 Activity（Tauri 2 mobile）。
 *
 * 界面已交给 Vue 3 + Vuetify 的 WebView；这里保留原 Android 版的进程级能力：
 * 引擎宿主与导出队列、传感器、沉浸式全屏、分享/打开文件（转给桥接层让前端路由），
 * 以及引擎 JNI 回调必须按名字命中的那几个方法。
 */
class MainActivity : TauriActivity(), SensorEventListener {

    private var sensorManager: SensorManager? = null
    private var gyroSensor: Sensor? = null
    private var accelSensor: Sensor? = null

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        I18n.init(this)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        I18n.init(this)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        enableEdgeToEdge()
        applyPreviewFullscreen()

        // TauriActivity.onCreate → WryActivity 建 WebView，PluginManager.onCreate 注册插件；
        // EngineHost 必须在 WebView 加载完成前就绪，桥接命令才能随时访问引擎与导出队列。
        super.onCreate(savedInstanceState)
        instance = this
        DprBridge.bind(this)
        EngineHost.attach(this)

        sensorManager = getSystemService(SENSOR_SERVICE) as? SensorManager
        gyroSensor = sensorManager?.getDefaultSensor(Sensor.TYPE_GYROSCOPE)
        accelSensor = sensorManager?.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)

        DprBridge.setIncoming(intentUri(intent))
        requestBatteryOptimizationOnce()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        DprBridge.setIncoming(intentUri(intent))
    }

    private fun intentUri(intent: Intent?): Uri? {
        if (intent == null) return null
        return when (intent.action) {
            Intent.ACTION_VIEW -> intent.data
            Intent.ACTION_SEND -> {
                @Suppress("DEPRECATION")
                if (android.os.Build.VERSION.SDK_INT >= 33) {
                    intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    intent.getParcelableExtra(Intent.EXTRA_STREAM)
                }
            }
            else -> null
        }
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
        // 导出是离屏渲染：切到后台要继续跑（前台服务保活、通知栏显示进度），
        // 所以这时候不能让引擎进暂停。普通游玩 / 预览走 :play 独立进程，不受影响。
        if (!app.DPRecorder.Next.engine.ExportQueue.isExporting) {
            QuadNative.libActivityOnPause()
        }
        QuadNative.activityOnPause()
        super.onPause()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) applyPreviewFullscreen()
        QuadNative.libActivityOnWindowFocusChanged(hasFocus)
    }

    override fun onDestroy() {
        if (instance === this) instance = null
        EngineHost.detach(this)
        super.onDestroy()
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

    /** 设置页「预览全屏」：关掉后显示系统栏，开着则隐藏。 */
    fun applyPreviewFullscreen() {
        if (GameSettings.load(this).previewFullscreen) hideSystemBars() else showSystemBars()
    }

    private fun requestBatteryOptimizationOnce() {
        val prefs = getSharedPreferences("dpr_runtime", Context.MODE_PRIVATE)
        if (prefs.getBoolean("battery_optimization_asked", false)) return
        prefs.edit().putBoolean("battery_optimization_asked", true).apply()
        val pm = getSystemService(Context.POWER_SERVICE) as? PowerManager
        if (pm?.isIgnoringBatteryOptimizations(packageName) == true) return
        runCatching {
            startActivity(
                Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS).apply {
                    data = Uri.parse("package:$packageName")
                },
            )
        }.onFailure { Log.w(TAG, "申请忽略电池优化失败：${it.message}") }
    }

    // ------------------------------------------------------------------
    // 引擎 → Kotlin 的回调（方法名/签名是 JNI 硬约定，不能改）
    // ------------------------------------------------------------------

    fun onEngineMessage(json: String) = EngineHost.onEngineMessage(json)

    fun onExportFrame(yuv: java.nio.ByteBuffer, frame: Int, total: Int) =
        EngineHost.onExportFrame(yuv, frame, total)

    fun onExportDone(reason: String) = EngineHost.onExportDone(reason)

    fun beginExport(
        width: Int, height: Int, fps: Int, durationSec: Float,
        output: java.io.File, mime: String, quality: Int,
        codecName: String = "", sfxWav: String = "",
        outputFd: java.io.FileDescriptor? = null,
    ) = EngineHost.beginExport(width, height, fps, durationSec, output, mime, quality, codecName, sfxWav, outputFd)

    fun abortExport() = EngineHost.abortExport()

    /** miniquad 的 native_display.set_fullscreen 按 `setFullScreen(Z)V` 查找。 */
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
        const val TAG = "DPRecorder"

        @Volatile
        var instance: MainActivity? = null
    }
}
