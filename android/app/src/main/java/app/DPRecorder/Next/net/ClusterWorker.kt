package app.DPRecorder.Next.net

import app.DPRecorder.Next.i18n.tr

import android.content.Context
import android.net.Uri
import app.DPRecorder.Next.chart.ChartRepository
import app.DPRecorder.Next.engine.EngineHost
import app.DPRecorder.Next.engine.ExportSpec
import app.DPRecorder.Next.engine.ExportStatus
import app.DPRecorder.Next.engine.ExportTask
import app.DPRecorder.Next.settings.RenderConfigData
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 集群渲染的安卓工作节点：连接桌面端「集群渲染」主节点（HTTP，默认端口 1017），
 * 轮询领取谱面任务 → 下载谱面 → 用应用内的导出队列（[EngineHost.queueIfReady]）渲染 →
 * 把成片上传回主节点。协议与桌面端 `DPR/src-tauri/src/cluster.rs` 一致。
 */
object ClusterWorker {
    @Volatile
    var running: Boolean = false
        private set

    @Volatile
    var status: String = ""

    @Volatile
    var progress: Float = 0f

    @Volatile
    var currentTask: String = ""

    private var thread: Thread? = null

    /** 每次 start 生成独立停止标志，旧线程退出时不会覆盖新线程状态。 */
    @Volatile
    private var stopFlagRef: AtomicBoolean? = null

    @Synchronized
    fun start(context: Context, masterUrl: String, name: String) {
        val url = masterUrl.trim().trimEnd('/')
        if (url.isEmpty()) {
            status = tr("请先填写主节点地址")
            return
        }
        val appContext = context.applicationContext
        val nodeId = "a-" + UUID.randomUUID().toString().replace("-", "").take(12)
        val nodeName = name.ifBlank { "DPRecorder-Next@Android" }
        stopLocked()
        val stop = AtomicBoolean(false)
        stopFlagRef = stop
        running = true
        status = tr("正在连接主节点…")
        progress = 0f
        currentTask = ""
        val t = Thread({
            try {
                loop(appContext, url, nodeName, nodeId, stop)
            } catch (e: Throwable) {
                if (!stop.get()) status = tr("工作节点异常：{0}", e.message ?: e.javaClass.simpleName)
            } finally {
                // 只有当前代次的线程才允许清理状态
                if (stopFlagRef === stop) {
                    running = false
                    progress = 0f
                    currentTask = ""
                }
            }
        }, "cluster-worker")
        t.isDaemon = true
        thread = t
        t.start()
    }

    @Synchronized
    fun stop() = stopLocked()

    private fun stopLocked() {
        stopFlagRef?.set(true)
        running = false
        thread?.let { t ->
            t.interrupt()
            try {
                t.join(2000)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
            }
        }
        thread = null
        stopFlagRef = null
        if (status.isNotEmpty()) status = tr("已停止")
    }

    private fun loop(context: Context, base: String, name: String, nodeId: String, stop: AtomicBoolean) {
        var registered = false
        while (!stop.get()) {
            if (!registered) {
                try {
                    val body = JSONObject().put("id", nodeId).put("name", name).put("platform", "android")
                    httpJson("$base/api/cluster/register", body.toString())
                    registered = true
                    status = tr("已连接主节点")
                } catch (e: Exception) {
                    status = tr("连接主节点失败：{0}", e.message ?: e.javaClass.simpleName)
                    sleep(3000)
                    continue
                }
            }
            val poll = try {
                httpJson("$base/api/cluster/poll?worker_id=$nodeId", null)
            } catch (e: Exception) {
                registered = false
                status = tr("与主节点通信失败：{0}", e.message ?: e.javaClass.simpleName)
                sleep(3000)
                continue
            }
            val task = poll.optJSONObject("task")
            if (task == null) {
                runCatching { heartbeat(base, nodeId, "", 0f) }
                sleep(1500)
                continue
            }
            val taskId = task.optString("id")
            val taskName = task.optString("name")
            val chartUrl = task.optString("chart")
            currentTask = taskName
            progress = 0f
            status = tr("正在处理：{0}", taskName)
            try {
                processTask(context, base, nodeId, taskId, taskName, chartUrl, stop)
                status = tr("已完成：{0}", taskName)
            } catch (e: Exception) {
                val msg = e.message ?: e.javaClass.simpleName
                status = tr("失败：{0}", msg)
                runCatching {
                    httpJson(
                        "$base/api/cluster/fail?task_id=$taskId&worker_id=$nodeId",
                        JSONObject().put("error", msg).toString(),
                    )
                }
            }
            currentTask = ""
            progress = 0f
        }
    }

    private fun processTask(context: Context, base: String, nodeId: String, taskId: String, taskName: String, chartUrl: String, stop: AtomicBoolean) {
        val dir = File(context.cacheDir, "cluster/$taskId")
        dir.mkdirs()
        val safeName = taskName.replace(Regex("[\\\\/:*?\"<>|]"), "_").ifBlank { "chart.pez" }
        val chartFile = File(dir, safeName)
        download("$base$chartUrl", chartFile)

        val queue = EngineHost.queueIfReady() ?: throw IllegalStateException(tr("引擎尚未就绪，请先打开一次应用"))
        val entry = ChartRepository(context).probe(chartFile)
        val fmt = RenderConfigData.exportFormat()
        val task = ExportTask(
            id = "cluster_${taskId}_${System.currentTimeMillis()}",
            chart = entry,
            spec = ExportSpec(fmt.width, fmt.height, fmt.fps),
        )
        queue.enqueueTask(task)

        val deadline = System.currentTimeMillis() + 15 * 60 * 1000L
        while (!stop.get()) {
            if (System.currentTimeMillis() > deadline) throw IllegalStateException(tr("等待导出超时"))
            val t = queue.tasks.firstOrNull { it.id == task.id }
                ?: throw IllegalStateException(tr("导出任务丢失"))
            when (t.status) {
                ExportStatus.DONE -> {
                    progress = 100f
                    runCatching { heartbeat(base, nodeId, taskId, 100f) }
                    uploadResult(context, base, nodeId, taskId, t.outputUri)
                    runCatching { dir.deleteRecursively() }
                    return
                }
                ExportStatus.FAILED, ExportStatus.CANCELED -> {
                    throw IllegalStateException(t.error.ifBlank { tr("导出失败") })
                }
                ExportStatus.RUNNING -> {
                    val p = if (t.total > 0) (t.frame * 100f / t.total).coerceIn(0f, 100f) else 0f
                    progress = p
                    runCatching { heartbeat(base, nodeId, taskId, p) }
                }
                else -> Unit
            }
            sleep(600)
        }
        throw IllegalStateException(tr("已停止"))
    }

    private fun heartbeat(base: String, nodeId: String, taskId: String, pct: Float) {
        val body = JSONObject().put("id", nodeId).put("taskId", taskId).put("progress", pct.toDouble())
        httpJson("$base/api/cluster/heartbeat", body.toString())
    }

    private fun uploadResult(context: Context, base: String, nodeId: String, taskId: String, outputUri: String) {
        if (outputUri.isBlank()) throw IllegalStateException(tr("没有成片可上传"))
        val uri = Uri.parse(outputUri)
        val conn = (URL("$base/api/cluster/result?task_id=$taskId&worker_id=$nodeId").openConnection() as HttpURLConnection)
        conn.requestMethod = "POST"
        conn.connectTimeout = 15000
        conn.readTimeout = 120000
        conn.doOutput = true
        conn.setChunkedStreamingMode(64 * 1024)
        conn.setRequestProperty("Content-Type", "application/octet-stream")
        val input = context.contentResolver.openInputStream(uri) ?: throw IllegalStateException(tr("读不到成片文件"))
        input.use { src ->
            conn.outputStream.use { out -> src.copyTo(out, 64 * 1024) }
        }
        val code = conn.responseCode
        if (code != 200) {
            val err = runCatching { conn.errorStream?.bufferedReader()?.readText() }.getOrNull().orEmpty()
            throw IllegalStateException("HTTP $code $err".take(200))
        }
        conn.disconnect()
    }

    private fun httpJson(url: String, body: String?): JSONObject {
        val conn = (URL(url).openConnection() as HttpURLConnection)
        conn.connectTimeout = 8000
        conn.readTimeout = 15000
        conn.requestMethod = if (body != null) "POST" else "GET"
        if (body != null) {
            conn.doOutput = true
            conn.setRequestProperty("Content-Type", "application/json")
            conn.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
        }
        val code = conn.responseCode
        val text = (if (code in 200..299) conn.inputStream else conn.errorStream)?.bufferedReader()?.use { it.readText() }.orEmpty()
        conn.disconnect()
        if (code !in 200..299) throw IllegalStateException("HTTP $code ${text.take(120)}")
        return if (text.isBlank()) JSONObject() else JSONObject(text)
    }

    private fun download(url: String, dest: File) {
        val conn = (URL(url).openConnection() as HttpURLConnection)
        conn.connectTimeout = 8000
        conn.readTimeout = 60000
        val code = conn.responseCode
        if (code != 200) {
            conn.disconnect()
            throw IllegalStateException(tr("下载谱面失败：HTTP {0}", code))
        }
        conn.inputStream.use { input -> dest.outputStream().use { out -> input.copyTo(out, 64 * 1024) } }
        conn.disconnect()
    }

    private fun sleep(ms: Long) {
        try {
            Thread.sleep(ms)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
        }
    }
}
