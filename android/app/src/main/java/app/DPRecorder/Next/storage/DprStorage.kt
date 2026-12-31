package app.DPRecorder.Next.storage

import app.DPRecorder.Next.i18n.tr

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * DPR 所有产物的统一落点：`/sdcard/Android/data/app.DPRecorder.Next/files/`，按用途分三栏：
 *  - `token/`：CLI 鉴权 token、状态与结果 JSON；
 *  - `video/`：导出成片与网上渲染回传的 mp4；
 *  - `chart/`：转谱 / 分数计算器 / 噪域播放器 / 谱面修改 / 编辑器导出等谱面产物。
 *
 * 用应用专属外部目录后，卸载应用会一并清掉这些产物，且不再需要「所有文件访问权限」。
 * 目录通过 `Environment.getExternalStorageDirectory()` 拼接（与 [displayPath] 的展示形式一致）。
 */
object DprPaths {
    const val PKG = "app.DPRecorder.Next"
    const val FILES_RELATIVE = "Android/data/$PKG/files"
    const val TOKEN_DIR = "token"
    const val VIDEO_DIR = "video"
    const val CHART_DIR = "chart"

    const val DISPLAY_ROOT = "/sdcard/$FILES_RELATIVE"
    const val DISPLAY_TOKEN = "$DISPLAY_ROOT/$TOKEN_DIR"
    const val DISPLAY_VIDEO = "$DISPLAY_ROOT/$VIDEO_DIR"
    const val DISPLAY_CHART = "$DISPLAY_ROOT/$CHART_DIR"
    /** 兼容旧引用：默认产物目录 = video。 */
    const val DISPLAY_OUT = DISPLAY_VIDEO

    /** `/sdcard/Android/data/app.DPRecorder.Next/files`。 */
    val rootDir: File
        get() = File(Environment.getExternalStorageDirectory(), FILES_RELATIVE)

    val tokenDir: File get() = File(rootDir, TOKEN_DIR)
    val videoDir: File get() = File(rootDir, VIDEO_DIR)
    val chartDir: File get() = File(rootDir, CHART_DIR)
    val outDir: File get() = videoDir

    /** 确保目录存在且可写；失败时抛出带明确原因的异常，交给界面显示。 */
    fun ensureDir(dir: File): File {
        val shown = displayPath(dir)
        if (!dir.exists() && !dir.mkdirs()) {
            throw IllegalStateException(tr("无法创建输出目录 {0}，请授予所有文件访问权限", shown))
        }
        if (!dir.isDirectory || !dir.canWrite()) {
            throw IllegalStateException(tr("输出目录 {0} 不可写，请授予所有文件访问权限", shown))
        }
        return dir
    }

    fun ensureTokenDir(): File = ensureDir(tokenDir)
    fun ensureVideoDir(): File = ensureDir(videoDir)
    fun ensureChartDir(): File = ensureDir(chartDir)
    fun ensureOutDir(): File = ensureVideoDir()

    /** 给界面展示的友好路径（`/storage/emulated/0/...` → `/sdcard/...`）。 */
    fun displayPath(file: File): String =
        file.absolutePath.replace(Regex("^/storage/emulated/\\d+"), "/sdcard")

    fun safeName(name: String): String =
        name.replace(Regex("""[\\/:*?"<>|\r\n]"""), "_").trim('.', ' ').ifBlank { "DPRecorder-Next" }

    /** 同名产物不覆盖：追加 `_1`、`_2`…… */
    fun uniqueFile(name: String, ext: String, dir: File = videoDir): File {
        val target = ensureDir(dir)
        val stem = safeName(name.substringBeforeLast('.'))
        val suffix = if (ext.startsWith(".")) ext else ".$ext"
        var candidate = File(target, stem + suffix)
        var i = 1
        while (candidate.exists()) {
            candidate = File(target, "${stem}_${i++}$suffix")
        }
        return candidate
    }

    /** 通知媒体库，返回可直接用于 ACTION_VIEW / contentResolver.delete 的 content Uri。 */
    fun scan(context: Context, file: File, mime: String? = null): Uri? {
        val latch = CountDownLatch(1)
        var result: Uri? = null
        runCatching {
            MediaScannerConnection.scanFile(
                context, arrayOf(file.absolutePath), mime?.let { arrayOf(it) },
            ) { _, uri ->
                result = uri
                latch.countDown()
            }
            latch.await(3, TimeUnit.SECONDS)
        }
        return result
    }
}

/**
 * 全应用共用的存储权限闸门。
 *
 * [run] 会先检查权限：已授予就直接把 [DprPaths.chartDir] 交给回调；没有就申请一次，
 * 通过后自动续跑回调，拒绝则通过 [onDenied] 给出明确提示。所有写公共目录的功能都走它。
 */
class StorageGate(
    private val context: Context,
    private val requester: (String, (Boolean) -> Unit) -> Unit,
) {
    private var pending: ((File) -> Unit)? = null
    var onDenied: ((String) -> Unit)? = null

    fun hasAccess(): Boolean {
        val legacy = ContextCompat.checkSelfPermission(
            context, Manifest.permission.WRITE_EXTERNAL_STORAGE,
        ) == PackageManager.PERMISSION_GRANTED
        val manager = Build.VERSION.SDK_INT >= 30 && Environment.isExternalStorageManager()
        return legacy || manager
    }

    fun run(action: (File) -> Unit) {
        if (hasAccess()) {
            execute(action)
            return
        }
        pending = action
        requester(Manifest.permission.WRITE_EXTERNAL_STORAGE) { granted ->
            val cb = pending
            pending = null
            if (granted && hasAccess()) execute(cb)
            else onDenied?.invoke(tr("需要授予「所有文件访问权限」，才能把结果写到 {0}", DprPaths.DISPLAY_ROOT))
        }
    }

    private fun execute(action: ((File) -> Unit)?) {
        if (action == null) return
        runCatching { action(DprPaths.ensureChartDir()) }.onFailure { err ->
            onDenied?.invoke(err.message ?: tr("写入 {0} 失败", DprPaths.DISPLAY_ROOT))
        }
    }

    /** 系统设置里的「所有文件访问权限」开关（targetSdk 28 下通常已由 WRITE_EXTERNAL_STORAGE 覆盖）。 */
    fun openAllFilesSettings() {
        if (Build.VERSION.SDK_INT < 30) return
        runCatching {
            context.startActivity(
                Intent(android.provider.Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION)
                    .setData(Uri.parse("package:${context.packageName}"))
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
        }
    }
}

/** 在 Composable 里拿到 [StorageGate]；权限对话框由各页面共享的 launcher 拉起。 */
@Composable
fun rememberStorageGate(): StorageGate {
    val context = LocalContext.current
    val callback = remember { mutableStateOf<((Boolean) -> Unit)?>(null) }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok ->
        callback.value?.invoke(ok)
        callback.value = null
    }
    return remember(context, launcher) {
        StorageGate(context) { _, cb ->
            callback.value = cb
            launcher.launch(Manifest.permission.WRITE_EXTERNAL_STORAGE)
        }
    }
}
