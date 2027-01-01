package app.DPRecorder.Next.net

import app.DPRecorder.Next.i18n.tr

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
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
                // 用户主动停止节点：不上报 /fail，保留 stopLocked() 设置好的「已停止」。
                if (!stop.get()) {
                    val msg = e.message ?: e.javaClass.simpleName
                    status = tr("失败：{0}", msg)
                    runCatching {
                        httpJson(
                            "$base/api/cluster/fail?task_id=$taskId&worker_id=$nodeId",
                            JSONObject().put("error", msg).toString(),
                        )
                    }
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
        download("$base$chartUrl", chartFile) {
            // 大谱面下载可能超过主节点 30 秒心跳超时，下载过程中持续续命。
            runCatching { heartbeat(base, nodeId, taskId, 0f) }
        }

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
        // 大视频上传可能超过主节点 30 秒心跳超时：上传期间单独发心跳，避免任务被重排 / 踢掉。
        val beatStop = AtomicBoolean(false)
        val beatThread = Thread({
            while (!beatStop.get()) {
                try {
                    Thread.sleep(4000)
                } catch (_: InterruptedException) {
                    break
                }
                if (!beatStop.get()) runCatching { heartbeat(base, nodeId, taskId, 100f) }
            }
        }, "cluster-upload-hb")
        beatThread.isDaemon = true
        beatThread.start()
        try {
            val conn = (URL("$base/api/cluster/result?task_id=$taskId&worker_id=$nodeId").openConnection() as HttpURLConnection)
            conn.requestMethod = "POST"
            conn.connectTimeout = 15000
            conn.readTimeout = 300000
            conn.doOutput = true
            conn.setRequestProperty("Content-Type", "application/octet-stream")
            conn.setRequestProperty("Accept-Encoding", "identity")
            // 能拿到大小就用定长流（主节点按 Content-Length 读取最稳）；拿不到再退回 chunked。
            val size = contentSize(context, uri)
            if (size >= 0) conn.setFixedLengthStreamingMode(size) else conn.setChunkedStreamingMode(64 * 1024)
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
        } finally {
            beatStop.set(true)
            beatThread.interrupt()
        }
    }

    /** 成片内容 URI 的大小（拿不到 / 未知返回 -1）。 */
    private fun contentSize(context: Context, uri: Uri): Long {
        var size = -1L
        runCatching {
            context.contentResolver.openAssetFileDescriptor(uri, "r")?.use { fd ->
                if (fd.length >= 0) size = fd.length
            }
        }
        if (size >= 0) return size
        runCatching {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.SIZE), null, null, null)?.use { c ->
                if (c.moveToFirst()) {
                    val idx = c.getColumnIndex(OpenableColumns.SIZE)
                    if (idx >= 0 && !c.isNull(idx)) {
                        val v = c.getLong(idx)
                        if (v >= 0) size = v
                    }
                }
            }
        }
        return size
    }

    private fun httpJson(url: String, body: String?): JSONObject {
        val conn = (URL(url).openConnection() as HttpURLConnection)
        conn.connectTimeout = 8000
        conn.readTimeout = 15000
        conn.requestMethod = if (body != null) "POST" else "GET"
        conn.setRequestProperty("Accept-Encoding", "identity")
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

    private fun download(url: String, dest: File, onProgress: () -> Unit = {}) {
        val tmp = File(dest.parentFile, dest.name + ".part")
        var lastErr: Exception? = null
        for (attempt in 0 until 3) {
            try {
                tmp.delete()
                val conn = (URL(url).openConnection() as HttpURLConnection)
                conn.connectTimeout = 10000
                conn.readTimeout = 120000
                // 禁止透明 gzip / 重定向，保证按原始字节长度校验完整性。
                conn.instanceFollowRedirects = false
                conn.setRequestProperty("Accept-Encoding", "identity")
                try {
                    val code = conn.responseCode
                    if (code != 200) throw IllegalStateException(tr("下载谱面失败：HTTP {0}", code))
                    val expected = conn.contentLengthLong
                    var total = 0L
                    var lastBeat = System.currentTimeMillis()
                    conn.inputStream.use { input ->
                        tmp.outputStream().use { out ->
                            val buf = ByteArray(64 * 1024)
                            while (true) {
                                val n = input.read(buf)
                                if (n < 0) break
                                out.write(buf, 0, n)
                                total += n
                                val now = System.currentTimeMillis()
                                if (now - lastBeat >= 4000) {
                                    lastBeat = now
                                    onProgress()
                                }
                            }
                            out.flush()
                        }
                    }
                    if (expected >= 0 && total != expected) {
                        throw IllegalStateException(tr("谱面下载不完整：{0}/{1} 字节", total, expected))
                    }
                    if (!tmp.renameTo(dest)) {
                        tmp.copyTo(dest, overwrite = true)
                        tmp.delete()
                    }
                    return
                } finally {
                    conn.disconnect()
                }
            } catch (e: Exception) {
                lastErr = e
                tmp.delete()
                if (attempt < 2) sleep(1000L * (attempt + 1))
            }
        }
        throw lastErr ?: IllegalStateException(tr("下载谱面失败"))
    }

    private fun sleep(ms: Long) {
        try {
            Thread.sleep(ms)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
        }
    }
}
