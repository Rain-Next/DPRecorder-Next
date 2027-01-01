package app.DPRecorder.Next

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.MediaCodecList
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.util.Log
import androidx.core.content.ContextCompat
import app.DPRecorder.Next.chart.ChartConfig
import app.DPRecorder.Next.chart.ChartEntry
import app.DPRecorder.Next.chart.ChartRepository
import app.DPRecorder.Next.chart.IncomingFile
import app.DPRecorder.Next.editor.DraftInfo
import app.DPRecorder.Next.editor.DraftMedia
import app.DPRecorder.Next.editor.DraftRepository
import app.DPRecorder.Next.editor.EditorDraft
import app.DPRecorder.Next.editor.EditorExport
import app.DPRecorder.Next.editor.EditorImport
import app.DPRecorder.Next.editor.MediaImport
import app.DPRecorder.Next.engine.AppendantStore
import app.DPRecorder.Next.engine.EngineHost
import app.DPRecorder.Next.engine.ExportQueue
import app.DPRecorder.Next.engine.ExportSpec
import app.DPRecorder.Next.engine.ExportStatus
import app.DPRecorder.Next.engine.ExportTask
import app.DPRecorder.Next.engine.Ffmpeg
import app.DPRecorder.Next.engine.NativeEngine
import app.DPRecorder.Next.net.ClusterWorker
import app.DPRecorder.Next.net.NetDevice
import app.DPRecorder.Next.net.NetRenderClient
import app.DPRecorder.Next.net.ShareServer
import app.DPRecorder.Next.settings.GameSettings
import app.DPRecorder.Next.settings.RenderConfigData
import app.DPRecorder.Next.settings.RenderPresets
import app.DPRecorder.Next.storage.DprPaths
import app.DPRecorder.Next.i18n.tr
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.Locale
import java.util.UUID
import java.util.zip.ZipFile
import java.util.concurrent.ConcurrentHashMap

/**
 * Vue/Vuetify 前端（Tauri Android WebView）和现有 Kotlin 后端之间唯一的 JSON-RPC 实现。
 *
 * 所有方法都返回 JSON 友好对象（JSONObject / JSONArray / 基本类型 / JSONObject.NULL），
 * 由 `DprBridgePlugin` 包成 `{ok, data}` / `{ok:false, error}` 交给 JS。
 */
object DprBridge {
    private const val TAG = "DPR-Bridge"

    @Volatile
    private var appContext: Context? = null

    @Volatile
    var pendingIncoming: Uri? = null

    /** MainActivity 收到 VIEW / SEND intent 时写入，前端轮询 `app.consumeIncoming` 取走。 */
    fun setIncoming(uri: Uri?) {
        pendingIncoming = uri
    }

    /** 网络回调服务状态（跨多次调用保存；页面退出时 stop） */
    private var netServer: NetRenderClient.CallbackServer? = null
    private var shareServer: ShareServer? = null
    private val netDevices = mutableListOf<NetDevice>()
    private var netMessage: String = ""
    private var netPort: Int = 0
    private var netReceived: List<File> = emptyList()

    fun bind(context: Context) {
        appContext = context.applicationContext
    }

    private fun ctx(activity: Activity): Context = activity.applicationContext ?: activity

    private fun fail(message: String): Nothing = throw IllegalStateException(message)

    // ───────────────────────────── 入口 ─────────────────────────────

    fun handle(activity: Activity, method: String, args: JSONObject): Any? {
        bind(activity)
        val c = ctx(activity)
        return when (method) {
            "bootstrap" -> bootstrap(activity, c)
            "app.exit" -> {
                activity.finish()
                true
            }
            "config.meta" -> configMeta()
            "config.engine" -> {
                if (args.has("config")) configReplace(c, args)
                RenderConfigData.engineJsonFor(args.optString("chartPath"), args.optBoolean("forExport", false))
            }
            "config.state" -> configState(c)
            "config.set" -> configSet(activity, c, args)
            "config.replace" -> configReplace(c, args)
            "config.presets" -> configPresets(c)
            "config.applyChart" -> configApplyChart(c, args.optJSONObject("chart") ?: fail("缺少谱面信息"))
            "config.reset" -> {
                RenderConfigData.reset()
                RenderConfigData.save(c)
                RenderConfigData.touch()
                configState(c)
            }
            "config.applyPreset" -> {
                val name = args.optString("name")
                RenderPresets.apply(c, name)
                RenderConfigData.touch()
                configState(c)
            }
            "config.savePreset" -> {
                val ok = RenderPresets.save(c, args.optString("name"))
                JSONObject().put("ok", ok).put("state", configState(c))
            }
            "config.deletePreset" -> {
                val ok = RenderPresets.delete(c, args.optString("name"))
                JSONObject().put("ok", ok).put("state", configState(c))
            }
            "config.exportPresets" -> JSONObject().put("json", RenderPresets.exportJson(c))
            "config.importPresets" -> {
                val count = RenderPresets.importJson(c, args.optString("text"))
                JSONObject().put("count", count).put("state", configState(c))
            }
            "config.setExportFormat" -> {
                val w = args.optInt("width")
                val h = args.optInt("height")
                val fps = args.optInt("fps")
                RenderConfigData.setExportFormat(c, RenderConfigData.ExportFormat(w, h, fps))
                configState(c)
            }
            "chart.byPath" -> {
                val path = args.optString("path")
                val entry = ChartRepository(c).probe(File(path))
                chartJson(entry)
            }
            "chart.takePath" -> {
                val path = args.optString("path")
                val file = File(path)
                // 解包后的谱面目录可能仍带 .pez / .zip 后缀（例如 "xxx.pez.zip" 解成 charts/xxx.pez），
                // 前端按后缀把它当压缩包送到这里：目录直接按已解包谱面探测，不再当文件处理。
                if (file.isDirectory) {
                    chartJson(ChartRepository(c).probe(file))
                } else {
                    if (!file.isFile) fail("文件不存在：$path")
                    chartJson(ChartRepository(c).take(Uri.fromFile(file)))
                }
            }
            "chart.asset" -> chartAsset(args)
            "play.start" -> playStart(activity, c, args)
            "export.enqueue" -> exportEnqueue(c, args)
            "export.batch" -> exportBatch(c, args)
            "tasks.state" -> tasksState(c)
            "tasks.cancel" -> { queue(c).cancel(args.optString("id")); tasksState(c) }
            "tasks.cancelAll" -> { queue(c).cancelAll(); tasksState(c) }
            "tasks.retry" -> { queue(c).retry(args.optString("id")); tasksState(c) }
            "tasks.remove" -> {
                queue(c).remove(args.optString("id"), deleteOutput = args.optBoolean("deleteOutput", false))
                tasksState(c)
            }
            "tasks.deleteOutput" -> { queue(c).deleteOutput(args.optString("id")); tasksState(c) }
            "tasks.clearFinished" -> { queue(c).clearFinished(); tasksState(c) }
            "tasks.openOutput" -> { openOutput(activity, args.optString("uri")); true }
            "settings.get" -> settingsJson(GameSettings.load(c))
            "settings.save" -> settingsSave(activity, c, args.optJSONObject("settings") ?: JSONObject())
            "settings.reset" -> {
                GameSettings.reset(c)
                (activity as? MainActivity)?.applyPreviewFullscreen()
                settingsJson(GameSettings.load(c))
            }
            "packs.list" -> packsJson(c)
            "packs.remove" -> JSONObject().put("ok", AppendantStore.remove(c, packFromPath(c, args.optString("path"))))
            "storage.status" -> storageStatus(c)
            "packs.importResult" -> packsJson(c)
            "outputs.list" -> outputsList(c, args.optString("kind", "all"))
            "outputs.delete" -> JSONObject().put("ok", deleteOutputPath(c, args.optString("path")))
            "file.image" -> fileImage(args.optString("path"))
            "file.exists" -> JSONObject().put("exists", File(args.optString("path")).exists())
            "clipboard.set" -> {
                val cm = activity.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                cm?.setPrimaryClip(ClipData.newPlainText("DPRecorder", args.optString("text")))
                true
            }
            "clipboard.get" -> {
                val cm = activity.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                val clip = cm?.primaryClip
                val text = if (clip != null && clip.itemCount > 0) clip.getItemAt(0).coerceToText(activity)?.toString().orEmpty() else ""
                JSONObject().put("text", text)
            }
            "app.openUrl" -> { openUrl(activity, args.optString("url")); true }
            "app.openOutputDir" -> { openOutputDir(activity, c); true }
            "app.consumeIncoming" -> consumeIncoming(activity, c)
            "app.setFullscreen" -> {
                (activity as? MainActivity)?.applyPreviewFullscreen()
                true
            }
            "tools.score.probe" -> jsonFromNative(NativeEngine.scoreCalcProbe(args.optString("path")))
            "tools.score.plan" -> jsonFromNative(
                NativeEngine.scoreCalcPlan(
                    args.optString("path"),
                    args.optInt("total"),
                    args.optInt("target"),
                    args.optInt("limit", 8),
                )
            )
            "tools.score.write" -> scoreWrite(c, args)
            "tools.malody.probe" -> jsonFromNative(NativeEngine.probeMalody(args.optString("path")))
            "tools.malody.convert" -> malodyConvert(c, args)
            "tools.package.probe" -> {
                val path = args.optString("path")
                jsonFromNative(
                    if (args.optString("kind") == "berry") NativeEngine.probeBerry(path)
                    else NativeEngine.probePjsk(path)
                )
            }
            "tools.package.convert" -> packageConvert(c, args)
            "tools.noise.probe" -> noiseProbe(c, args.optString("path"))
            "tools.noise.convert" -> noiseConvert(c, args)
            "tools.noise.progress" -> jsonFromNative(NativeEngine.noiseProgress())
            "tools.riztime.probe" -> jsonFromNative(NativeEngine.riztimeProbe(args.optString("path")))
            "tools.riztime.merge" -> riztimeMerge(c, args)
            "chartmod.generate" -> chartModGenerate(c, args)
            "editor.list" -> editorList(c)
            "editor.create" -> draftJson(DraftRepository(baseDir(c)).create())
            "editor.load" -> editorLoad(c, args.optString("id"))
            "editor.save" -> editorSave(c, args.optJSONObject("draft") ?: fail("缺少草稿"))
            "editor.delete" -> JSONObject().put("ok", DraftRepository(baseDir(c)).delete(args.optString("id")))
            "editor.export" -> editorExport(c, args.optString("id"))
            "editor.duration" -> JSONObject().put("duration", MediaImport.audioDuration(args.optString("path")))
            "editor.importPaths" -> editorImportPaths(c, args)
            "file.bytes" -> fileBytes(c, args)
            "file.text" -> fileText(c, args)
            "files.tree" -> filesTree(c, args)
            "files.list" -> filesList(c, args, dirs = false)
            "files.dirs" -> filesList(c, args, dirs = true)
            "files.missing" -> filesMissing(args)
            "net.state" -> netState(c)
            "net.configure" -> netConfigure(c, args)
            "net.startServer" -> netStartServer(c)
            "net.stopServer" -> { netServer?.stop(); netServer = null; netPort = 0; netState(c) }
            "net.connect" -> netConnect(c, args)
            "net.search" -> netSearch(c)
            "net.send" -> netSend(c, args)
            "net.refresh" -> { netRefreshReceived(c); netState(c) }
            "net.shareStart" -> netShareStart(c, args)
            "net.shareStop" -> { shareServer?.stop(); shareServer = null; netMessage = "链接分享服务已停止"; netState(c) }
            "net.shareRegen" -> { shareServer?.regenToken(); netState(c) }
            "cluster.start" -> { ClusterWorker.start(c, args.optString("url"), args.optString("name")); clusterState() }
            "cluster.stop" -> { ClusterWorker.stop(); clusterState() }
            "cluster.state" -> clusterState()
            else -> fail("未知的桥接方法：$method")
        }
    }

    // ───────────────────────────── 基础数据 ─────────────────────────────

    private fun queue(c: Context): ExportQueue = EngineHost.attach(c)

    private fun baseDir(c: Context): File = c.getExternalFilesDir(null) ?: c.filesDir

    private fun configMeta(): JSONObject = JSONObject()
        .put("renderSections", sectionsJson(RenderConfigData.renderSections))
        .put("chartSections", sectionsJson(RenderConfigData.chartSections))
        .put("chartInfoFields", fieldsJson(RenderConfigData.chartInfoFields))

    private fun configState(c: Context): JSONObject {
        val values = JSONObject()
        RenderConfigData.values.forEach { (k, v) -> if (v != null) values.put(k, v) }
        val packs = AppendantStore.list(c)
        val packMap = JSONObject()
        packs.forEach { packMap.put(it.name, it.complete) }
        val skins = JSONArray()
        packs.filter { it.kind == AppendantStore.Kind.Skin }.forEach { skins.put(packJson(it)) }
        val fmt = RenderConfigData.exportFormat()
        return JSONObject()
            .put("values", values)
            .put("revision", RenderConfigData.revision)
            .put("packs", packMap)
            .put("skins", skins)
            .put("presets", JSONArray(RenderPresets.names(c)))
            .put("exportFormat", JSONObject().put("width", fmt.width).put("height", fmt.height).put("fps", fmt.fps))
            .put("exportResolution", fmt.resolution)
            .put("storageGranted", hasStorage(c))
            .put("outDir", DprPaths.DISPLAY_OUT)
            .put("chartOutDir", DprPaths.DISPLAY_CHART)
            .put("videoOutDir", DprPaths.DISPLAY_VIDEO)
    }

    private fun bootstrap(activity: Activity, c: Context): JSONObject {
        val packs = packsJson(c)
        val codecs = JSONObject()
        val list = MediaCodecList(MediaCodecList.ALL_CODECS).codecInfos.filter { it.isEncoder }
        fun has(mime: String) = list.any { info -> info.supportedTypes.any { it.equals(mime, ignoreCase = true) } }
        codecs.put("avc", has("video/avc"))
        codecs.put("hevc", has("video/hevc"))
        codecs.put("mpeg4", has("video/mp4v-es"))
        val version = runCatching {
            c.packageManager.getPackageInfo(c.packageName, 0).versionName
        }.getOrNull() ?: "1.4.7-android"
        return JSONObject()
            .put("settings", settingsJson(GameSettings.load(c)))
            .put("configMeta", configMeta())
            .put("configState", configState(c))
            .put("packs", packs)
            .put("codecs", codecs)
            .put("storage", storageStatus(c))
            .put("dataRoot", baseDir(c).absolutePath)
            .put("outDir", DprPaths.DISPLAY_VIDEO)
            .put("chartOutDir", DprPaths.DISPLAY_CHART)
            .put("videoOutDir", DprPaths.DISPLAY_VIDEO)
            .put("version", version)
    }

    private fun fieldTypeName(type: Any): String = when (type) {
        app.DPRecorder.Next.settings.FieldType.Switch -> "Switch"
        app.DPRecorder.Next.settings.FieldType.Number -> "Number"
        app.DPRecorder.Next.settings.FieldType.Text -> "Text"
        app.DPRecorder.Next.settings.FieldType.Color -> "Color"
        app.DPRecorder.Next.settings.FieldType.Time -> "Time"
        is app.DPRecorder.Next.settings.FieldType.Options -> "Options"
        else -> "Text"
    }

    private fun fieldJson(f: app.DPRecorder.Next.settings.FieldDef): JSONObject {
        val o = JSONObject()
            .put("key", f.key)
            .put("label", f.label)
            .put("type", fieldTypeName(f.type))
            .put("default", f.default)
            .put("gearAlways", f.gearAlways)
            .put("children", fieldsJson(f.children))
        val t = f.type
        if (t is app.DPRecorder.Next.settings.FieldType.Options) {
            o.put("options", JSONArray(t.items))
        }
        return o
    }

    private fun fieldsJson(list: List<app.DPRecorder.Next.settings.FieldDef>): JSONArray {
        val arr = JSONArray()
        list.forEach { arr.put(fieldJson(it)) }
        return arr
    }

    private fun sectionsJson(list: List<app.DPRecorder.Next.settings.SectionDef>): JSONArray {
        val arr = JSONArray()
        list.forEach { s ->
            arr.put(
                JSONObject()
                    .put("id", s.id)
                    .put("title", s.title)
                    .put("fields", fieldsJson(s.fields))
            )
        }
        return arr
    }

    private fun settingsJson(s: GameSettings): JSONObject = JSONObject()
        .put("musicVolume", s.musicVolume.toDouble())
        .put("sfxVolume", s.sfxVolume.toDouble())
        .put("offsetMs", s.offsetMs.toDouble())
        .put("speed", s.speed.toDouble())
        .put("showJudgeRange", s.showJudgeRange)
        .put("autoplay", s.autoplay)
        .put("judgePreset", s.judgePreset)
        .put("judgeMode", s.judgeMode)
        .put("judgeWindows", s.judgeWindows)
        .put("lowResolution", s.lowResolution)
        .put("autoTweakOffset", s.autoTweakOffset)
        .put("doubleClickToPause", s.doubleClickToPause)
        .put("printStderr", s.printStderr)
        .put("printPreviewStats", s.printPreviewStats)
        .put("listExpand", s.listExpand)
        .put("previewFullscreen", s.previewFullscreen)
        .put("showFps", s.showFps)
        .put("stripWidth", s.stripWidth)
        .put("enablePlayButton", s.enablePlayButton)
        .put("debugEnabled", s.debugEnabled)
        .put("encoderAvc", s.encoderAvc)
        .put("encoderHevc", s.encoderHevc)

    /** optString 的兜底版：Android 的 JSONObject.optString 遇到 JSON null 会返回字面量 "null" 而不是 fallback。 */
    private fun JSONObject.textOr(key: String, fallback: String): String {
        val v = optString(key, fallback)
        return if (v == "null") fallback else v
    }

    private fun settingsFromJson(cur: GameSettings, o: JSONObject): GameSettings = cur.copy(
        musicVolume = o.optDouble("musicVolume", cur.musicVolume.toDouble()).toFloat(),
        sfxVolume = o.optDouble("sfxVolume", cur.sfxVolume.toDouble()).toFloat(),
        offsetMs = o.optDouble("offsetMs", cur.offsetMs.toDouble()).toFloat(),
        speed = o.optDouble("speed", cur.speed.toDouble()).toFloat(),
        showJudgeRange = o.optBoolean("showJudgeRange", cur.showJudgeRange),
        autoplay = o.optBoolean("autoplay", cur.autoplay),
        judgePreset = o.optInt("judgePreset", cur.judgePreset),
        judgeMode = o.optInt("judgeMode", cur.judgeMode),
        judgeWindows = o.textOr("judgeWindows", cur.judgeWindows),
        lowResolution = o.optBoolean("lowResolution", cur.lowResolution),
        autoTweakOffset = o.optBoolean("autoTweakOffset", cur.autoTweakOffset),
        doubleClickToPause = o.optBoolean("doubleClickToPause", cur.doubleClickToPause),
        printStderr = o.optBoolean("printStderr", cur.printStderr),
        printPreviewStats = o.optBoolean("printPreviewStats", cur.printPreviewStats),
        listExpand = o.optBoolean("listExpand", cur.listExpand),
        previewFullscreen = o.optBoolean("previewFullscreen", cur.previewFullscreen),
        showFps = o.optBoolean("showFps", cur.showFps),
        stripWidth = o.optInt("stripWidth", cur.stripWidth),
        enablePlayButton = o.optBoolean("enablePlayButton", cur.enablePlayButton),
        debugEnabled = o.optBoolean("debugEnabled", cur.debugEnabled),
        encoderAvc = o.textOr("encoderAvc", cur.encoderAvc),
        encoderHevc = o.textOr("encoderHevc", cur.encoderHevc),
    )

    private fun settingsSave(activity: Activity, c: Context, args: JSONObject): JSONObject {
        val cur = GameSettings.load(c)
        val next = settingsFromJson(cur, args)
        GameSettings.save(c, next)
        (activity as? MainActivity)?.applyPreviewFullscreen()
        return settingsJson(GameSettings.load(c))
    }

    private fun packJson(p: AppendantStore.Pack): JSONObject = JSONObject()
        .put("name", p.name)
        .put("path", p.path)
        .put("isZip", p.isZip)
        .put("sizeBytes", p.sizeBytes)
        .put("fileCount", p.fileCount)
        .put("kind", p.kind.name.lowercase())
        .put("kindLabel", p.kind.label)
        .put("title", p.title)
        .put("complete", p.complete)
        .put("display", p.display)
        .put("missing", JSONArray(p.missing))

    private fun packsJson(c: Context): JSONArray {
        val arr = JSONArray()
        AppendantStore.list(c).forEach { arr.put(packJson(it)) }
        return arr
    }

    private fun packFromPath(c: Context, path: String): AppendantStore.Pack {
        val list = AppendantStore.list(c)
        return list.firstOrNull { it.path == path } ?: fail("找不到资源包：$path")
    }

    /**
     * 新版产物目录迁到应用专属外部目录 `Android/data/app.DPRecorder.Next/files`，
     * 不再需要「所有文件访问权限」；这里只探测目录能否创建/写入。
     */
    private fun hasStorage(c: Context): Boolean = runCatching {
        DprPaths.ensureChartDir(); DprPaths.ensureVideoDir(); true
    }.getOrDefault(false)

    private fun storageStatus(c: Context): JSONObject = JSONObject()
        .put("granted", hasStorage(c))
        .put("outDir", DprPaths.DISPLAY_VIDEO)
        .put("chartOutDir", DprPaths.DISPLAY_CHART)

    /** 工具 / 编辑器产物统一写 `files/chart`。 */
    private fun requireStorage(c: Context): File = runCatching { DprPaths.ensureChartDir() }.getOrElse {
        fail(it.message ?: "无法创建输出目录 ${DprPaths.DISPLAY_CHART}")
    }

    // ───────────────────────────── 谱面 / 配置 ─────────────────────────────

    private fun chartJson(e: ChartEntry): JSONObject = JSONObject()
        .put("path", e.path)
        .put("name", e.name)
        .put("charter", e.charter)
        .put("difficulty", e.difficulty)
        .put("level", e.level)
        .put("illustrationPath", e.illustrationPath ?: JSONObject.NULL)
        .put("isZip", e.isZip)
        .put("format", e.format)
        .put("composer", e.composer)
        .put("illustrator", e.illustrator)
        .put("musicPath", e.musicPath ?: JSONObject.NULL)
        .put("offsetSec", e.offsetSec)
        .put("previewStart", e.previewStart)
        .put("previewEnd", e.previewEnd ?: JSONObject.NULL)
        .put("chartFile", e.chartFile)
        .put("musicFile", e.musicFile)
        .put("illustrationFile", e.illustrationFile)
        .put("diff", e.diff)
        .put("lvl", e.lvl.toDouble())
        .put("formatVersion", e.formatVersion ?: JSONObject.NULL)
        .put("lines", e.lines)
        .put("notes", e.notes)
        .put("duration", e.duration)
        .put("infoFile", e.infoFile)
        .put("warnings", JSONArray(e.warnings))

    private fun chartFromJson(o: JSONObject): ChartEntry = ChartEntry(
        path = o.optString("path"),
        name = o.optString("name"),
        charter = o.optString("charter"),
        difficulty = o.optString("difficulty"),
        level = o.optString("level"),
        illustrationPath = o.optString("illustrationPath").takeIf { it.isNotBlank() && it != "null" },
        isZip = o.optBoolean("isZip"),
        format = o.optString("format"),
        composer = o.optString("composer"),
        illustrator = o.optString("illustrator"),
        musicPath = o.optString("musicPath").takeIf { it.isNotBlank() && it != "null" },
        offsetSec = o.optDouble("offsetSec", 0.0),
        previewStart = o.optDouble("previewStart", 0.0),
        previewEnd = if (o.isNull("previewEnd")) null else o.optDouble("previewEnd", 0.0),
        chartFile = o.optString("chartFile"),
        musicFile = o.optString("musicFile"),
        illustrationFile = o.optString("illustrationFile"),
        diff = o.optString("diff"),
        lvl = o.optDouble("lvl", 0.0).toFloat(),
        formatVersion = if (o.isNull("formatVersion")) null else o.optInt("formatVersion"),
        lines = o.optInt("lines"),
        notes = o.optInt("notes"),
        duration = o.optDouble("duration", 0.0),
        infoFile = o.optString("infoFile"),
        warnings = o.optJSONArray("warnings")?.let { arr ->
            (0 until arr.length()).map { arr.optString(it) }
        } ?: emptyList(),
    )

    private fun coerceValue(key: String, raw: Any?): Any {
        // Android 的 JSONObject 用 JSONObject.NULL 表示 null（非 Kotlin null）：不先归一，
        // 它会以 "null" 字符串写进配置（可选颜色变白、文本字段字面显示 null）。
        val value: Any? = if (raw == null || raw == JSONObject.NULL) null else raw
        val field = RenderConfigData.allFields.firstOrNull { it.key == key }
        val type = field?.type
        return when (type) {
            app.DPRecorder.Next.settings.FieldType.Switch -> when (value) {
                is Boolean -> value
                is String -> value == "true"
                is Number -> value.toInt() != 0
                else -> false
            }
            app.DPRecorder.Next.settings.FieldType.Number, app.DPRecorder.Next.settings.FieldType.Time -> when (value) {
                is Number -> value
                is String -> value.trim().toLongOrNull() ?: value.trim().toDoubleOrNull() ?: value
                else -> value ?: 0
            }
            else -> when (value) {
                null -> ""
                is String -> value
                else -> value.toString()
            }
        }
    }

    private fun configSet(activity: Activity, c: Context, args: JSONObject): JSONObject {
        val key = args.optString("key")
        if (key.isBlank()) fail("缺少配置键")
        val value = coerceValue(key, args.opt("value"))
        RenderConfigData.setWithCoupling(key, value)
        RenderConfigData.save(c)
        if (key in setOf("volumeMusic", "volumeSfx", "offsetMs", "speed", "renderJudgeRange")) {
            GameSettings.applyFromRender(c)
        }
        return configState(c)
    }

    private fun configApplyChart(c: Context, e: JSONObject): JSONObject {
        val chart = chartFromJson(e)
        RenderConfigData.set("info.name", chart.name)
        RenderConfigData.set("info.composer", chart.composer)
        RenderConfigData.set("info.charter", chart.charter)
        RenderConfigData.set("info.illustrator", chart.illustrator)
        RenderConfigData.set("info.chart", chart.chartFile)
        RenderConfigData.set("info.music", chart.musicFile)
        RenderConfigData.set("info.illustration", chart.illustrationFile)
        RenderConfigData.set("diff", chart.diff)
        RenderConfigData.set("info.difficulty", chart.difficulty)
        RenderConfigData.set("difficulty", chart.difficulty)
        val lvl = if (chart.lvl > 0f) chart.lvl.toDouble() else chart.level.toDoubleOrNull()
        if (lvl != null) {
            RenderConfigData.set("lvl", if (lvl == lvl.toInt().toDouble()) lvl.toInt() else lvl)
        }
        RenderConfigData.touch()
        RenderConfigData.save(c)
        return configState(c)
    }

    /** 把桌面前端 buildConfig() 生成的整份 RenderConfig 一次性写进来。 */
    private fun configReplace(c: Context, args: JSONObject): JSONObject {
        val source = args.optJSONObject("config") ?: args.optJSONObject("values") ?: fail("缺少配置")
        val values = RenderConfigData.values
        val keys = source.keys()
        val synced = listOf("volumeMusic", "volumeSfx", "offsetMs", "speed", "renderJudgeRange")
        var touchedSettings = false
        while (keys.hasNext()) {
            val key = keys.next()
            if (!values.containsKey(key)) continue
            values[key] = if (key == "antiAliasing") {
                RenderConfigData.normalizeAntiAliasing(source.opt(key))
            } else {
                coerceValue(key, source.opt(key))
            }
            if (key in synced) touchedSettings = true
        }
        RenderConfigData.touch()
        RenderConfigData.save(c)
        if (touchedSettings) GameSettings.applyFromRender(c)
        return configState(c)
    }

    /** 所有预设（含「默认」）的配置快照：桌面端 get_presets 直接拿去塞进下拉框。 */
    private fun configPresets(c: Context): JSONObject {
        val out = JSONObject()
        val current = LinkedHashMap(RenderConfigData.values)
        RenderConfigData.reset()
        val defaults = JSONObject()
        RenderConfigData.values.forEach { (k, v) -> defaults.put(k, v) }
        RenderConfigData.values.clear()
        RenderConfigData.values.putAll(current)
        RenderConfigData.touch()
        out.put(RenderPresets.DEFAULT, defaults)
        val custom = RenderPresets.exportAll(c)
        val keys = custom.keys()
        while (keys.hasNext()) {
            val key = keys.next()
            out.put(key, custom.optJSONObject(key) ?: JSONObject())
        }
        return out
    }

    /** 谱面包内资源（曲绘/谱面/音乐）读成 base64；根路径是拆开的目录，单文件谱面则读它所在目录。 */
    private fun chartAsset(args: JSONObject): JSONObject {
        val rawRoot = File(args.optString("path"))
        val base = (if (rawRoot.isFile) rawRoot.parentFile else rawRoot) ?: rawRoot
        val name = args.optString("name")
        if (name.isBlank()) fail("缺少资源名")
        val baseCanon = base.canonicalFile
        val target = File(baseCanon, name).canonicalFile
        if (target != baseCanon && !target.path.startsWith(baseCanon.path + File.separator)) {
            fail("非法资源路径：$name")
        }
        if (!target.isFile) fail("找不到谱面资源：$name")
        val bytes = target.readBytes()
        val b64 = android.util.Base64.encodeToString(bytes, android.util.Base64.NO_WRAP)
        return JSONObject().put("base64", b64).put("size", bytes.size)
    }

    // ───────────────────────────── 播放 / 导出 / 任务 ─────────────────────────────

    private fun playStart(activity: Activity, c: Context, args: JSONObject): Boolean {
        val chart = chartFromJson(args.optJSONObject("chart") ?: fail("缺少谱面"))
        val preview = args.optBoolean("preview", false)
        val config = if (preview) {
            RenderConfigData.playEngineJsonFor(chart.path)
        } else {
            RenderConfigData.playEngineJsonFor(chart.path, autoplay = false, settings = GameSettings.load(c))
        }
        activity.startActivity(PlayActivity.intent(activity, chart, config, preview))
        return true
    }

    private fun specFor(c: Context, args: JSONObject): ExportSpec {
        val fmt = RenderConfigData.exportFormat()
        val w = args.optInt("width", fmt.width)
        val h = args.optInt("height", fmt.height)
        val fps = args.optInt("fps", fmt.fps)
        return RenderConfigData.exportSpec(w, h, fps)
    }

    private fun exportEnqueue(c: Context, args: JSONObject): JSONObject {
        val chart = chartFromJson(args.optJSONObject("chart") ?: fail("缺少谱面"))
        RenderConfigData.save(c)
        val q = queue(c)
        q.enqueue(listOf(chart), specFor(c, args), clearFirst = false)
        return JSONObject()
            .put("pendingCount", q.pendingCount)
            .put("state", tasksState(c))
    }

    private fun exportBatch(c: Context, args: JSONObject): JSONObject {
        val arr = args.optJSONArray("charts") ?: fail("缺少谱面列表")
        val list = (0 until arr.length()).mapNotNull { arr.optJSONObject(it)?.let(::chartFromJson) }
        RenderConfigData.save(c)
        val q = queue(c)
        q.enqueue(list, specFor(c, args), clearFirst = args.optBoolean("clearFirst", true))
        return JSONObject()
            .put("pendingCount", q.pendingCount)
            .put("state", tasksState(c))
    }

    private fun taskJson(t: ExportTask): JSONObject {
        val out = t.outputUri
        val display = if (out.startsWith("file:")) {
            val p = Uri.parse(out).path ?: out
            DprPaths.displayPath(File(p))
        } else out
        return JSONObject()
            .put("id", t.id)
            .put("chart", chartJson(t.chart))
            .put("spec", JSONObject()
                .put("width", t.spec.width)
                .put("height", t.spec.height)
                .put("fps", t.spec.fps)
                .put("mime", t.spec.mime)
                .put("quality", t.spec.quality))
            .put("status", t.status.name)
            .put("frame", t.frame)
            .put("total", t.total)
            .put("outputUri", t.outputUri)
            .put("outputDisplay", display)
            .put("error", t.error)
            .put("warning", t.warning)
            .put("muxing", t.muxing)
            .put("createdAt", t.createdAt)
            .put("finishedAt", t.finishedAt)
            .put("enableHitSound", t.enableHitSound)
    }

    private fun tasksState(c: Context): JSONObject {
        val q = queue(c)
        val arr = JSONArray()
        q.tasks.toList().forEach { arr.put(taskJson(it)) }
        return JSONObject()
            .put("tasks", arr)
            .put("activeId", q.activeId ?: JSONObject.NULL)
            .put("pendingId", q.pendingId ?: JSONObject.NULL)
            .put("lastId", q.lastId ?: JSONObject.NULL)
            .put("running", q.running)
            .put("pendingCount", q.pendingCount)
            .put("epoch", q.epoch)
            .put("activeTask", q.activeTask?.let { taskJson(it) } ?: JSONObject.NULL)
    }

    private fun openOutput(activity: Activity, uriString: String) {
        if (uriString.isBlank()) return
        runCatching {
            var uri = Uri.parse(uriString)
            if (uri.scheme == "file") {
                val f = File(uri.path ?: return)
                uri = DprPaths.scan(activity, f, "video/mp4") ?: uri
            }
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "video/mp4")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            activity.startActivity(intent)
        }.onFailure { Log.w(TAG, "打不开成品：${it.message}") }
    }

    // ───────────────────────────── 资源包 / 输出 / 文件 ─────────────────────────────

    private fun outputsList(c: Context, kind: String): JSONArray {
        val files = (DprPaths.chartDir.listFiles()?.toList() ?: emptyList()) +
            (DprPaths.videoDir.listFiles()?.toList() ?: emptyList())
        val filtered = files.filter { f ->
            when (kind) {
                "dirs" -> f.isDirectory
                "pez" -> f.isFile && f.name.endsWith(".pez", ignoreCase = true)
                "mp4" -> f.isFile && f.name.endsWith(".mp4", ignoreCase = true)
                else -> true
            }
        }.sortedByDescending { it.lastModified() }
        val arr = JSONArray()
        filtered.forEach { f ->
            arr.put(
                JSONObject()
                    .put("name", f.name)
                    .put("path", f.absolutePath)
                    .put("displayPath", DprPaths.displayPath(f))
                    .put("isDir", f.isDirectory)
                    .put("size", f.length())
                    .put("lastModified", f.lastModified())
            )
        }
        return arr
    }

    private fun deleteOutputPath(c: Context, path: String): Boolean {
        val root = DprPaths.rootDir.canonicalFile
        val target = File(path).canonicalFile
        if (target == root || !target.path.startsWith(root.path + File.separator)) fail("只能删除输出目录里的文件")
        return target.deleteRecursively()
    }

    private fun allowedRoots(c: Context): List<File> = listOfNotNull(
        runCatching { baseDir(c).canonicalFile }.getOrNull(),
        runCatching { c.cacheDir.canonicalFile }.getOrNull(),
        runCatching { DprPaths.rootDir.canonicalFile }.getOrNull(),
    )

    private fun withinAllowed(c: Context, file: File): Boolean {
        val target = runCatching { file.canonicalFile }.getOrNull() ?: return false
        return allowedRoots(c).any { root ->
            target == root || target.path.startsWith(root.path + File.separator)
        }
    }

    private fun requireAllowed(c: Context, path: String): File {
        if (path.isBlank()) fail("缺少文件路径")
        val file = File(path)
        if (!withinAllowed(c, file)) fail("路径不在应用目录内：$path")
        return file
    }

    private fun fileBytes(c: Context, args: JSONObject): JSONObject {
        val file = requireAllowed(c, args.optString("path"))
        if (!file.isFile) fail("文件不存在：${file.name}")
        if (file.length() > 256L * 1024 * 1024) fail("文件太大：${file.name}")
        val bytes = file.readBytes()
        val b64 = android.util.Base64.encodeToString(bytes, android.util.Base64.NO_WRAP)
        return JSONObject().put("base64", b64).put("size", bytes.size)
    }

    private fun fileText(c: Context, args: JSONObject): String {
        val file = requireAllowed(c, args.optString("path"))
        if (!file.isFile) fail("文件不存在：${file.name}")
        if (file.length() > 4L * 1024 * 1024) fail("文本文件太大：${file.name}")
        return file.readText(Charsets.UTF_8)
    }

    private fun filesTree(c: Context, args: JSONObject): JSONArray {
        val root = requireAllowed(c, args.optString("path"))
        val out = JSONArray()
        if (root.isDirectory) {
            val base = root
            root.walkTopDown().maxDepth(6).filter { it.isFile }.take(800).forEach { f ->
                out.put(f.relativeTo(base).invariantSeparatorsPath)
            }
        } else if (root.isFile && root.extension.lowercase(Locale.US) in setOf("zip", "pez", "pezp")) {
            runCatching {
                ZipFile(root).use { zip ->
                    val entries = zip.entries()
                    var count = 0
                    while (entries.hasMoreElements() && count < 800) {
                        val e = entries.nextElement()
                        if (!e.isDirectory) {
                            out.put(e.name)
                            count++
                        }
                    }
                }
            }.onFailure { fail(it.message ?: "无法读取压缩包") }
        }
        return out
    }

    private fun filesList(c: Context, args: JSONObject, dirs: Boolean): JSONArray {
        val dir = requireAllowed(c, args.optString("dir"))
        if (!dir.isDirectory) return JSONArray()
        val ext = args.optString("ext").lowercase(Locale.US).trimStart('.')
        val out = JSONArray()
        val list = dir.listFiles()?.filter { if (dirs) it.isDirectory else it.isFile } ?: emptyList()
        list.sortedByDescending { it.lastModified() }.forEach { f ->
            if (!dirs && ext.isNotBlank() && f.extension.lowercase(Locale.US) != ext) return@forEach
            out.put(JSONObject()
                .put("name", f.name)
                .put("path", f.absolutePath)
                .put("size", if (f.isFile) f.length() else 0L)
                .put("modified", f.lastModified()))
        }
        return out
    }

    private fun filesMissing(args: JSONObject): JSONArray {
        val out = JSONArray()
        val arr = args.optJSONArray("paths") ?: return out
        for (i in 0 until arr.length()) {
            val p = arr.optString(i)
            if (p.isNotBlank() && !File(p).exists()) out.put(p)
        }
        return out
    }

    private fun editorImportPaths(c: Context, args: JSONObject): JSONArray {
        val draftId = args.optString("draftId").ifBlank { fail("缺少草稿 id") }
        val mediaDir = MediaImport.mediaDir(baseDir(c), draftId)
        if (!mediaDir.exists()) mediaDir.mkdirs()
        val out = JSONArray()
        val arr = args.optJSONArray("paths") ?: return out
        for (i in 0 until arr.length()) {
            val path = arr.optString(i)
            if (path.isBlank()) continue
            val file = File(path)
            if (!file.isFile) continue
            val uri = Uri.fromFile(file)
            val chart = runCatching { EditorImport.fromUri(c, uri, mediaDir) }
            if (chart.isSuccess) {
                val ch = chart.getOrThrow()
                listOfNotNull(ch.chart, ch.music, ch.cover).forEach { media ->
                    out.put(JSONObject().put("dir", "").put("media", media.toJson()))
                }
            } else {
                runCatching { MediaImport.import(c, uri, mediaDir) }.getOrNull()?.let { media ->
                    out.put(JSONObject().put("dir", "").put("media", media.toJson()))
                }
            }
        }
        return out
    }

    private fun fileImage(path: String): JSONObject {
        if (path.isBlank()) fail("缺少图片路径")
        val f = File(path)
        if (!f.isFile) fail("图片不存在：$path")
        val ext = f.extension.lowercase(Locale.US)
        val mime = when (ext) {
            "png" -> "image/png"
            "jpg", "jpeg" -> "image/jpeg"
            "webp" -> "image/webp"
            "gif" -> "image/gif"
            "bmp" -> "image/bmp"
            "mp4", "m4v" -> "video/mp4"
            "webm" -> "video/webm"
            "mov" -> "video/quicktime"
            "mkv" -> "video/x-matroska"
            "ogg" -> "audio/ogg"
            "mp3" -> "audio/mpeg"
            "wav" -> "audio/wav"
            else -> "image/jpeg"
        }
        val bytes = f.readBytes()
        val b64 = android.util.Base64.encodeToString(bytes, android.util.Base64.NO_WRAP)
        return JSONObject().put("dataUrl", "data:$mime;base64,$b64").put("size", bytes.size)
    }

    private fun openUrl(activity: Activity, url: String) {
        if (url.isBlank()) return
        runCatching {
            activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        }.onFailure { Log.w(TAG, "打开链接失败：${it.message}") }
    }

    private fun openOutputDir(activity: Activity, c: Context) {
        runCatching {
            val dir = DprPaths.rootDir.apply { if (!exists()) mkdirs() }
            val uri = DprPaths.scan(activity, dir) ?: return
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "resource/folder")
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            activity.startActivity(intent)
        }.onFailure { Log.w(TAG, "打开输出目录失败：${it.message}") }
    }

    // ───────────────────────────── 接收文件 ─────────────────────────────

    private fun consumeIncoming(activity: Activity, c: Context): Any {
        val uri = pendingIncoming ?: return JSONObject.NULL
        pendingIncoming = null
        val malody = runCatching { IncomingFile.isMalody(c, uri) }.getOrDefault(false)
        if (malody) {
            val copied = copyMalodyToCache(c, uri) ?: fail("读不到分享进来的 Malody 文件")
            return JSONObject().put("kind", "malody").put("path", copied.absolutePath).put("name", copied.name)
        }
        val entry = ChartRepository(c).take(uri)
        return JSONObject().put("kind", "chart").put("chart", chartJson(entry))
    }

    private fun copyMalodyToCache(c: Context, uri: Uri): File? = runCatching {
        val name = IncomingFile.malodyName(c, uri).replace('/', '_').replace('\\', '_')
        val target = File(c.cacheDir, "malody_in/$name")
        target.parentFile?.mkdirs()
        c.contentResolver.openInputStream(uri)?.use { input ->
            target.outputStream().use { input.copyTo(it) }
        } ?: return null
        target
    }.getOrNull()

    // ───────────────────────────── 工具方法 ─────────────────────────────

    private fun jsonFromNative(raw: String?): Any {
        if (raw == null) fail("native 调用没有返回结果")
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) fail("native 调用返回空结果")
        return runCatching {
            if (trimmed.startsWith("[")) JSONArray(trimmed) else JSONObject(trimmed)
        }.getOrElse { JSONObject().put("raw", raw) }
    }

    private fun scoreWrite(c: Context, args: JSONObject): JSONObject {
        val dir = requireStorage(c)
        val raw = NativeEngine.scoreCalcWrite(
            source = args.optString("source"),
            name = args.optString("name"),
            noteCount = args.optInt("noteCount"),
            perfect = args.optInt("perfect"),
            good = args.optInt("good"),
            bad = args.optInt("bad"),
            miss = args.optInt("miss"),
            maxCombo = args.optInt("maxCombo"),
            notesJson = args.optString("notesJson", "[]"),
            scoreTotal = args.optInt("scoreTotal"),
            targetScore = args.optInt("targetScore"),
            outputDir = dir.absolutePath,
        )
        val parsed = runCatching { JSONArray("[${raw.trim()}]").getString(0) }.getOrNull()
        return JSONObject().put("raw", raw).put("path", parsed ?: raw).put("outDir", DprPaths.DISPLAY_CHART)
    }

    private fun malodyConvert(c: Context, args: JSONObject): JSONObject {
        val dir = requireStorage(c)
        val raw = NativeEngine.convertMalody(
            args.optString("path"),
            args.optInt("chart"),
            dir.absolutePath,
            args.optDouble("lineY", 0.12).toFloat(),
            args.optDouble("gap", 0.18).toFloat(),
            args.optDouble("speed", 2.7).toFloat(),
            args.optDouble("width", 1.0).toFloat(),
        )
        return JSONObject().put("result", jsonFromNative(raw)).put("outDir", DprPaths.DISPLAY_CHART)
    }

    private fun packageConvert(c: Context, args: JSONObject): JSONObject {
        val dir = requireStorage(c)
        val path = args.optString("path")
        val chart = args.optInt("chart")
        val lineY = args.optDouble("lineY", 0.12).toFloat()
        val speed = args.optDouble("speed", 2.7).toFloat()
        val width = args.optDouble("width", 1.0).toFloat()
        val level = args.optDouble("level", 0.0).toFloat()
        val delay = args.optDouble("delay", 0.0).toFloat()
        val raw = if (args.optString("kind") == "berry") {
            NativeEngine.convertBerry(path, chart, dir.absolutePath, lineY, speed, width, level, delay)
        } else {
            NativeEngine.convertPjsk(
                path, chart, dir.absolutePath, lineY, speed, width,
                args.optDouble("dragWidth", 1.0).toFloat(), level, delay,
            )
        }
        return JSONObject().put("result", jsonFromNative(raw)).put("outDir", DprPaths.DISPLAY_CHART)
    }

    private fun ffmpegPath(c: Context): String {
        val ff = Ffmpeg.ensure(c) ?: fail("这台机器的 ABI 不在支持范围（只带了 arm64-v8a / armeabi-v7a）")
        return ff
    }

    private fun noiseProbe(c: Context, path: String): JSONObject {
        val raw = NativeEngine.probeVideo(path, ffmpegPath(c))
        return JSONObject().put("result", jsonFromNative(raw))
    }

    private fun noiseConvert(c: Context, args: JSONObject): JSONObject {
        val dir = requireStorage(c)
        val ff = ffmpegPath(c)
        val raw = NativeEngine.convertVideoNoise(
            video = args.optString("video"),
            outputDir = dir.absolutePath,
            cols = args.optInt("cols", 50).coerceIn(2, 256),
            rows = 0,
            rate = args.optDouble("rate", 8.0).toFloat(),
            start = args.optDouble("start", 0.0).toFloat(),
            end = args.optDouble("end", 0.0).toFloat(),
            tolerance = args.optInt("tolerance", 6),
            keepAudio = args.optBoolean("keepAudio", true),
            aspect = args.optDouble("aspect", 0.0).toFloat(),
            name = args.optString("name"),
            ffmpeg = ff,
        )
        return JSONObject().put("result", jsonFromNative(raw)).put("outDir", DprPaths.DISPLAY_CHART)
    }

    private fun riztimeMerge(c: Context, args: JSONObject): JSONObject {
        val dir = requireStorage(c)
        val raw = NativeEngine.riztimeMerge(
            args.optString("rizlinePath"),
            args.optString("phigrosPath"),
            args.optDouble("offset", 0.0).toFloat(),
            args.optBoolean("nonRiztimeBg", true),
            args.optBoolean("noteOutline", true),
            dir.absolutePath,
        )
        return JSONObject().put("result", jsonFromNative(raw)).put("outDir", DprPaths.DISPLAY_CHART)
    }

    private fun chartModGenerate(c: Context, args: JSONObject): JSONObject {
        val dir = requireStorage(c)
        val arr = args.optJSONArray("charts") ?: fail("缺少谱面列表")
        val labels = args.optJSONArray("labels")?.let { a -> (0 until a.length()).map { a.optString(it) } } ?: emptyList()
        val entries = args.optJSONObject("entries") ?: JSONObject()
        val made = JSONArray()
        var firstError: String? = null
        for (i in 0 until arr.length()) {
            val path = arr.optJSONObject(i)?.optString("path") ?: continue
            runCatching {
                ChartConfig.generateModified(path, dir, labels, entries)
            }.onSuccess { made.put(it.name) }.onFailure { if (firstError == null) firstError = it.message }
        }
        return JSONObject()
            .put("made", made)
            .put("firstError", firstError ?: JSONObject.NULL)
            .put("outDir", DprPaths.DISPLAY_CHART)
    }

    // ───────────────────────────── 编辑器 ─────────────────────────────

    private fun draftJson(d: EditorDraft): JSONObject {
        val o = d.toJson()
        o.put("dir", d.dir)
        return o
    }

    private fun editorList(c: Context): JSONArray {
        val repo = DraftRepository(baseDir(c))
        val arr = JSONArray()
        repo.list().forEach { (draft, _) ->
            arr.put(
                JSONObject()
                    .put("draft", draftJson(draft))
                    .put("coverPath", draft.cover?.path ?: JSONObject.NULL)
            )
        }
        return arr
    }

    private fun editorLoad(c: Context, id: String): JSONObject {
        val repo = DraftRepository(baseDir(c))
        val draft = repo.load(id) ?: fail("草稿不存在或读不出来")
        val duration = draft.music?.path?.takeIf { File(it).isFile }
            ?.let { MediaImport.audioDuration(it) } ?: 0.0
        return JSONObject().put("draft", draftJson(draft)).put("duration", duration)
    }

    private fun editorSave(c: Context, draftObj: JSONObject): JSONObject {
        val repo = DraftRepository(baseDir(c))
        val saved = repo.save(EditorDraft.from(draftObj))
        val duration = saved.music?.path?.takeIf { File(it).isFile }
            ?.let { MediaImport.audioDuration(it) } ?: 0.0
        return JSONObject().put("draft", draftJson(saved)).put("duration", duration)
    }

    private fun editorExport(c: Context, id: String): JSONObject {
        val out = requireStorage(c)
        val draft = DraftRepository(baseDir(c)).load(id) ?: fail("草稿不存在或读不出来")
        val file = EditorExport.export(draft, out)
        return JSONObject().put("path", file.absolutePath).put("name", file.name).put("outDir", DprPaths.DISPLAY_CHART)
    }

    // ───────────────────────────── 网上渲染 / 集群 ─────────────────────────────

    private fun prefsNet(c: Context) = c.getSharedPreferences("netrender", Context.MODE_PRIVATE)

    private fun alias(c: Context): String = "DPRecorder@" + (Build.MODEL ?: "Android")

    private fun fingerprint(c: Context): String {
        val p = prefsNet(c)
        p.getString("fp", null)?.let { return it }
        val fp = UUID.randomUUID().toString().replace("-", "").take(16)
        p.edit().putString("fp", fp).apply()
        return fp
    }

    private fun netRefreshReceived(c: Context) {
        netReceived = runCatching {
            DprPaths.outDir.listFiles()
                ?.filter { it.isFile && it.name.endsWith(".mp4", ignoreCase = true) }
                ?.sortedByDescending { it.lastModified() }?.take(8) ?: emptyList()
        }.getOrDefault(emptyList())
    }

    private fun netState(c: Context): JSONObject {
        val p = prefsNet(c)
        netRefreshReceived(c)
        val devs = JSONArray()
        synchronized(netDevices) {
            netDevices.forEach { d ->
                devs.put(
                    JSONObject()
                        .put("alias", d.alias)
                        .put("ip", d.ip)
                        .put("port", d.port)
                        .put("protocol", d.protocol)
                        .put("fingerprint", d.fingerprint)
                )
            }
        }
        val received = JSONArray()
        netReceived.forEach { f ->
            received.put(
                JSONObject()
                    .put("name", f.name)
                    .put("path", f.absolutePath)
                    .put("displayPath", DprPaths.displayPath(f))
                    .put("size", f.length())
            )
        }
        return JSONObject()
            .put("host", p.getString("host", "") ?: "")
            .put("port", p.getString("port", NetRenderClient.DEFAULT_PORT.toString()) ?: "1016")
            .put("pin", p.getString("pin", "") ?: "")
            .put("clusterUrl", p.getString("cluster_url", "") ?: "")
            .put("alias", alias(c))
            .put("callbackPort", netPort)
            .put("devices", devs)
            .put("received", received)
            .put("message", netMessage)
            .put("clusterRunning", ClusterWorker.running)
            .put("clusterStatus", ClusterWorker.status)
            .put("shareRunning", shareServer?.state()?.optBoolean("running") ?: false)
            .put("sharePort", shareServer?.port ?: 0)
            .put("shareToken", shareServer?.token ?: "")
            .put("shareUrls", shareServer?.let { JSONArray(it.urls) } ?: JSONArray())
    }

    private fun netConfigure(c: Context, args: JSONObject): JSONObject {
        prefsNet(c).edit()
            .putString("host", args.optString("host"))
            .putString("port", args.optString("port", NetRenderClient.DEFAULT_PORT.toString()))
            .putString("pin", args.optString("pin"))
            .putString("cluster_url", args.optString("clusterUrl"))
            .apply()
        return netState(c)
    }

    private fun netStartServer(c: Context): JSONObject {
        if (netServer == null) {
            val server = NetRenderClient.CallbackServer(
                alias = alias(c),
                fingerprint = fingerprint(c),
                onDevice = { d ->
                    synchronized(netDevices) {
                        netDevices.removeAll { it.ip == d.ip && it.port == d.port }
                        netDevices.add(d)
                    }
                    netMessage = "发现设备：${d.alias}（${d.ip}:${d.port}）"
                },
                onReceived = { r ->
                    netReceived = listOf(r.file) + netReceived.filter { it.absolutePath != r.file.absolutePath }
                    netMessage = "已收到成片：${r.file.name} → ${DprPaths.DISPLAY_OUT}"
                    netRefreshReceived(c)
                },
                onError = { err -> netMessage = "回调服务错误：${err.take(160)}" },
            )
            netPort = runCatching { server.start() }.getOrDefault(0)
            if (netPort > 0) netServer = server else netMessage = "本地回调服务启动失败"
        }
        return netState(c)
    }

    private fun netConnect(c: Context, args: JSONObject): JSONObject {
        val host = args.optString("host").trim()
        val port = args.optString("port").toIntOrNull() ?: NetRenderClient.DEFAULT_PORT
        if (host.isBlank()) fail("请先填写电脑的局域网 IP")
        val d = NetRenderClient.fetchInfo(host, port)
        synchronized(netDevices) {
            netDevices.removeAll { it.ip == d.ip && it.port == d.port }
            netDevices.add(d)
        }
        netMessage = "已连接：${d.alias}（${d.ip}:${d.port}）"
        return netState(c)
    }

    private fun netShareStart(c: Context, args: JSONObject): JSONObject {
        val port = args.optInt("port", 1016)
        if (shareServer == null) {
            val s = ShareServer(
                context = c.applicationContext,
                alias = alias(c),
                onEnqueue = { file, id -> netShareEnqueue(c, file, id) },
                onError = { err -> netMessage = "链接分享服务错误：${err.take(160)}" },
            )
            val actual = runCatching { s.start(port) }.getOrDefault(0)
            if (actual > 0) {
                shareServer = s
                netMessage = "链接分享已启动（端口 $actual），把链接发给同一 WiFi 下的设备"
            } else {
                netMessage = "链接分享启动失败：端口 $port 可能被占用"
            }
        }
        return netState(c)
    }

    private fun netShareEnqueue(c: Context, file: File, shareId: String): String? {
        val app = c.applicationContext
        val entry = runCatching { ChartRepository(app).take(Uri.fromFile(file)) }.getOrNull() ?: return null
        RenderConfigData.load(app)
        val fmt = RenderConfigData.exportFormat()
        val spec = RenderConfigData.exportSpec(fmt.width, fmt.height, fmt.fps)
        val id = "share_${System.currentTimeMillis()}_$shareId"
        val output = File(DprPaths.ensureVideoDir(), "$shareId.mp4")
        val task = ExportTask(
            id = id,
            chart = entry,
            spec = spec,
            cliOutputPath = output.absolutePath,
            enableHitSound = (RenderConfigData.get("enableHitSound") as? Boolean) ?: true,
        )
        val latch = java.util.concurrent.CountDownLatch(1)
        var result: String? = null
        Handler(Looper.getMainLooper()).post {
            try {
                EngineHost.attach(app).enqueueTask(task)
                result = id
            } catch (e: Exception) {
                netMessage = "链接分享入队失败：${e.message ?: e.javaClass.simpleName}"
            } finally {
                latch.countDown()
            }
        }
        latch.await(10, java.util.concurrent.TimeUnit.SECONDS)
        return result
    }

    private fun netSearch(c: Context): JSONObject {
        if (netPort <= 0) fail("本地回调服务还没就绪")
        NetRenderClient.announce(alias(c), netPort, fingerprint(c))
        netMessage = "已发送局域网搜索，等待电脑端回应…"
        return netState(c)
    }

    private fun netSend(c: Context, args: JSONObject): JSONObject {
        if (netPort <= 0) fail("本地回调服务还没就绪")
        val host = args.optString("host").trim()
        val port = args.optString("port").toIntOrNull() ?: NetRenderClient.DEFAULT_PORT
        if (host.isBlank()) fail("请先填写电脑的局域网 IP")
        val path = args.optString("path")
        if (path.isBlank()) fail("请先选择要发送的谱面")
        NetRenderClient.sendChart(
            host = host, port = port, pin = args.optString("pin").trim(),
            file = File(path), alias = alias(c), callbackPort = netPort, fingerprint = fingerprint(c),
        )
        netMessage = "谱面已发送，等待电脑端渲染并回传成片…"
        return netState(c)
    }

    private fun clusterState(): JSONObject = JSONObject()
        .put("running", ClusterWorker.running)
        .put("status", ClusterWorker.status)
        .put("progress", ClusterWorker.progress.toDouble())
        .put("currentTask", ClusterWorker.currentTask)

    // ───────────────────────────── 图片 / 文件选择回调 ─────────────────────────────

    /**
     * 处理 Tauri 文件选择器回调。`kind` 是发起选择时的方法名。
     */
    fun handlePick(activity: Activity, kind: String, argsJson: String, uris: List<Uri>): Any? {
        bind(activity)
        val c = ctx(activity)
        val args = runCatching { JSONObject(argsJson.ifBlank { "{}" }) }.getOrDefault(JSONObject())
        return when (kind) {
            "pick.chart" -> {
                val uri = uris.firstOrNull() ?: return JSONObject.NULL
                chartJson(ChartRepository(c).take(uri))
            }
            "pick.charts" -> {
                val entries = JSONArray()
                val rejected = JSONArray()
                uris.forEach { uri ->
                    runCatching { ChartRepository(c).take(uri) }
                        .onSuccess { entries.put(chartJson(it)) }
                        .onFailure { err ->
                            val name = runCatching { IncomingFile.displayName(c, uri) }.getOrNull().orEmpty()
                            rejected.put(JSONObject().put("name", name.ifBlank { "未命名文件" }).put("error", err.message.orEmpty()))
                        }
                }
                JSONObject().put("entries", entries).put("rejected", rejected)
            }
            "pick.any" -> {
                val uri = uris.firstOrNull() ?: return JSONObject.NULL
                val sub = args.optString("subdir", "dpe_in")
                val f = copyToCache(c, uri, sub) ?: fail("读不到选中的文件")
                JSONObject().put("path", f.absolutePath).put("name", f.name)
            }
            "pick.malody" -> {
                val uri = uris.firstOrNull() ?: return JSONObject.NULL
                val f = copyMalodyToCache(c, uri) ?: fail("读不到选中的文件")
                JSONObject().put("path", f.absolutePath).put("name", f.name)
            }
            "pick.video" -> {
                val uri = uris.firstOrNull() ?: return JSONObject.NULL
                val f = copyVideoToCache(c, uri) ?: fail("读不到选中的视频")
                JSONObject().put("path", f.absolutePath).put("name", f.name)
            }
            "pick.netChart" -> {
                val uri = uris.firstOrNull() ?: return JSONObject.NULL
                val f = copyToCache(c, uri, "netrender_in") ?: fail("读不到选中的文件")
                JSONObject().put("path", f.absolutePath).put("name", f.name)
            }
            "pick.files" -> JSONArray().apply {
                uris.forEach { uri ->
                    copyToCache(c, uri, "import")?.absolutePath?.let { put(it) }
                }
            }
            "pick.respack" -> {
                val count = AppendantStore.import(c, uris)
                JSONObject().put("count", count).put("packs", packsJson(c))
            }
            "pick.editorChart" -> {
                val uri = uris.firstOrNull() ?: return JSONObject.NULL
                val repo = DraftRepository(baseDir(c))
                val created = repo.create()
                val mediaDir = MediaImport.mediaDir(baseDir(c), created.id)
                try {
                    val chart = EditorImport.fromUri(c, uri, mediaDir)
                    val next = created.copy(
                        name = chart.info.name.ifBlank { created.name },
                        info = chart.info,
                        chart = chart.chart,
                        music = chart.music ?: created.music,
                        cover = chart.cover ?: created.cover,
                        media = listOfNotNull(chart.chart, chart.music, chart.cover),
                    )
                    draftJson(repo.save(next))
                } catch (e: Throwable) {
                    repo.delete(created.id)
                    fail(e.message ?: "导入失败")
                }
            }
            "pick.editorMedia" -> {
                val draftObj = args.optJSONObject("draft") ?: fail("缺少草稿")
                editorImportMedia(c, draftObj, uris)
            }
            else -> fail("未知的选择器类型：$kind")
        }
    }

    private fun editorImportMedia(c: Context, draftObj: JSONObject, uris: List<Uri>): JSONObject {
        var draft = EditorDraft.from(draftObj)
        val mediaDir = MediaImport.mediaDir(baseDir(c), draft.id)
        val failures = mutableListOf<String>()
        var imported = 0
        uris.forEach { uri ->
            val chart = runCatching { EditorImport.fromUri(c, uri, mediaDir) }
            if (chart.isSuccess) {
                val ch = chart.getOrThrow()
                listOfNotNull(ch.chart, ch.music, ch.cover).forEach { media ->
                    draft = draft.withMedia(media)
                    imported++
                }
            } else {
                val display = runCatching { IncomingFile.displayName(c, uri) }.getOrNull().orEmpty()
                val isChartLike = app.DPRecorder.Next.editor.classifyMedia(display) == app.DPRecorder.Next.editor.KIND_CHART ||
                    IncomingFile.extOf(display) in setOf("pez", "zip", "pezp")
                if (isChartLike) {
                    failures += "$display：${chart.exceptionOrNull()?.message.orEmpty()}"
                } else {
                    runCatching { MediaImport.import(c, uri, mediaDir) }.getOrNull()?.let {
                        draft = draft.withMedia(it)
                        imported++
                    }
                }
            }
        }
        if (imported == 0) {
            fail(failures.firstOrNull() ?: "没有可识别的素材（谱面 / 音频 / 图片 / 歌词）")
        }
        val saved = DraftRepository(baseDir(c)).save(draft)
        val status = if (failures.isEmpty()) "已导入 $imported 项素材" else "已导入 $imported 项，跳过 ${failures.size} 项"
        return JSONObject().put("draft", draftJson(saved)).put("status", status)
    }

    private fun copyToCache(context: Context, uri: Uri, subdir: String): File? = runCatching {
        val name = IncomingFile.displayName(context, uri)
            .ifBlank { "input_${System.currentTimeMillis()}.bin" }
            .replace(Regex("""[\\/:*?"<>|]"""), "_")
        val target = File(context.cacheDir, "$subdir/$name")
        target.parentFile?.mkdirs()
        context.contentResolver.openInputStream(uri)?.use { input ->
            target.outputStream().use { input.copyTo(it) }
        } ?: return null
        target
    }.getOrNull()

    private fun copyVideoToCache(context: Context, uri: Uri): File? = runCatching {
        val name = IncomingFile.displayName(context, uri).ifBlank { "input.mp4" }
            .replace(Regex("""[\\/:*?"<>|]"""), "_")
        val target = File(context.cacheDir, "noise_in/$name")
        target.parentFile?.mkdirs()
        context.contentResolver.openInputStream(uri)?.use { input ->
            target.outputStream().use { input.copyTo(it) }
        } ?: return null
        target
    }.getOrNull()
}
