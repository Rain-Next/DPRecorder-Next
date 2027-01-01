package app.DPRecorder.Next

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Handler
import android.os.Looper
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import androidx.activity.result.ActivityResult
import org.json.JSONObject

/** 会做网络 / 磁盘 / 压缩包解包等耗时操作、必须派发到后台线程的桥接方法。 */
private val HEAVY_METHODS = setOf(
    "chart.byPath",
    "chart.takePath",
    "file.image",
    "file.bytes",
    "file.text",
    "files.tree",
    "files.list",
    "files.dirs",
    "files.missing",
    "config.replace",
    "config.engine",
    "config.reset",
    "config.applyPreset",
    "config.savePreset",
    "config.deletePreset",
    "config.exportPresets",
    "config.importPresets",
    "config.setExportFormat",
    "net.configure",
    "net.startServer",
    "net.stopServer",
    "net.connect",
    "net.search",
    "net.send",
    "net.refresh",
    "net.shareStart",
    "net.shareStop",
    "net.shareRegen",
)

/**
 * Tauri Android 移动插件：把 Vue 前端的 `invoke('plugin:dprbridge|call', {method, args})`
 * 转给 [DprBridge]，并把 SAF 文件选择 / 存储权限回调接回异步 Invoke。
 */
@TauriPlugin(
    permissions = [
        Permission(alias = "storage", strings = [Manifest.permission.WRITE_EXTERNAL_STORAGE])
    ]
)
class DprBridgePlugin(private val host: Activity) : Plugin(host) {
    private val main = Handler(Looper.getMainLooper())
    private var pendingPickKind: String? = null
    private var pendingPickArgs: String = "{}"

    @Command
    fun call(invoke: Invoke) {
        val raw = runCatching { JSONObject(invoke.getRawArgs()) }.getOrDefault(JSONObject())
        val method = raw.optString("method")
        val argsText = raw.optString("args", "{}").ifBlank { "{}" }
        val args = runCatching { JSONObject(argsText) }.getOrDefault(JSONObject())
        if (method.isBlank()) {
            resolveError(invoke, "缺少 method")
            return
        }
        if (method == "storage.request") {
            main.post { requestPermissionForAlias("storage", invoke, "onStoragePermission") }
            return
        }
        if (method.startsWith("pick.")) {
            startPicker(invoke, method, args)
            return
        }
        dispatch(invoke, method, args)
    }

    private fun dispatch(invoke: Invoke, method: String, args: JSONObject) {
        val heavy = method.startsWith("tools.") ||
            method.startsWith("editor.") ||
            method in HEAVY_METHODS
        val work = Runnable {
            val response = runCatching {
                val data = DprBridge.handle(host, method, args)
                JSObject().put("ok", true).put("data", data ?: JSONObject.NULL)
            }.getOrElse { err ->
                JSObject().put("ok", false).put("error", err.message ?: err.javaClass.simpleName)
            }
            main.post { invoke.resolve(response) }
        }
        if (heavy) Thread(work, "dpr-bridge-$method").start() else main.post(work)
    }

    private fun startPicker(invoke: Invoke, method: String, args: JSONObject) {
        if (method == "pick.files" && args.optBoolean("directory", false)) {
            resolveError(invoke, "安卓不支持选择文件夹，请选择其中的文件")
            return
        }
        val multi = method == "pick.charts" || method == "pick.respack" || method == "pick.editorMedia" ||
            (method == "pick.files" && args.optBoolean("multiple", false))
        val mime = when (method) {
            "pick.video" -> "video/*"
            "pick.files" -> args.optString("mime", "*/*").ifBlank { "*/*" }
            else -> "*/*"
        }
        pendingPickKind = method
        pendingPickArgs = args.toString()
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = mime
            putExtra(Intent.EXTRA_ALLOW_MULTIPLE, multi)
        }
        main.post {
            runCatching { startActivityForResult(invoke, intent, "onPickResult") }
                .onFailure { err ->
                    pendingPickKind = null
                    resolveError(invoke, err.message ?: "无法打开文件选择器")
                }
        }
    }

    @ActivityCallback
    fun onPickResult(invoke: Invoke, result: ActivityResult) {
        val kind = pendingPickKind
        val argsJson = pendingPickArgs
        pendingPickKind = null
        if (kind == null) {
            resolveError(invoke, "没有待处理的文件选择请求")
            return
        }
        val uris = mutableListOf<Uri>()
        if (result.resultCode == Activity.RESULT_OK) {
            val data = result.data
            val clip = data?.clipData
            if (clip != null) {
                for (i in 0 until clip.itemCount) {
                    clip.getItemAt(i)?.uri?.let { uris.add(it) }
                }
            } else {
                data?.data?.let { uris.add(it) }
            }
        }
        val multiKind = kind == "pick.charts" || kind == "pick.respack" || kind == "pick.editorMedia" || kind == "pick.files"
        if (uris.isEmpty()) {
            val empty: Any = when (kind) {
                "pick.charts" -> JSONObject().put("entries", org.json.JSONArray()).put("rejected", org.json.JSONArray())
                "pick.respack" -> JSONObject().put("count", 0).put("packs", org.json.JSONArray())
                "pick.files" -> org.json.JSONArray()
                else -> JSONObject.NULL
            }
            main.post {
                invoke.resolve(JSObject().put("ok", true).put("data", if (multiKind) empty else JSONObject.NULL))
            }
            return
        }
        Thread({
            val response = runCatching {
                val data = DprBridge.handlePick(host, kind, argsJson, uris)
                JSObject().put("ok", true).put("data", data ?: JSONObject.NULL)
            }.getOrElse { err ->
                JSObject().put("ok", false).put("error", err.message ?: err.javaClass.simpleName)
            }
            main.post { invoke.resolve(response) }
        }, "dpr-bridge-pick").start()
    }

    @PermissionCallback
    fun onStoragePermission(invoke: Invoke) {
        val response = runCatching {
            val data = DprBridge.handle(host, "storage.status", JSONObject())
            JSObject().put("ok", true).put("data", data)
        }.getOrElse { err ->
            JSObject().put("ok", false).put("error", err.message ?: err.javaClass.simpleName)
        }
        invoke.resolve(response)
    }

    private fun resolveError(invoke: Invoke, message: String) {
        main.post {
            invoke.resolve(JSObject().put("ok", false).put("error", message))
        }
    }
}
