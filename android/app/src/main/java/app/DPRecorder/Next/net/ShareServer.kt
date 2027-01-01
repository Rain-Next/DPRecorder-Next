package app.DPRecorder.Next.net

import android.content.Context
import app.DPRecorder.Next.engine.EngineHost
import app.DPRecorder.Next.engine.ExportStatus
import app.DPRecorder.Next.storage.DprPaths
import org.json.JSONArray
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.File
import java.io.FileInputStream
import java.net.Inet4Address
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.net.URLDecoder
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 链接分享服务端（Android）：与 LocalSend 回调服务并存。
 *
 * 局域网浏览器打开 `http://<手机IP>:<port>/s/<token>`，上传谱面 → 复用本机
 * [app.DPRecorder.Next.engine.ExportQueue] 渲染 → 在页面下载成片。
 * 分享页由 `assets/share/` 提供（构建时从 DPR/dist-share 同步）。
 */
class ShareServer(
    private val context: Context,
    private val alias: String,
    private val onEnqueue: (File, String) -> String?,
    private val onError: (String) -> Unit = {},
) {
    data class Task(
        val id: String,
        val fileName: String,
        val chartPath: String,
        var outputPath: String,
        var exportId: String = "",
        var status: String = "receiving",
        var message: String = "正在接收…",
        val createdAt: Long = System.currentTimeMillis(),
    )

    private var server: ServerSocket? = null
    private val running = AtomicBoolean(false)
    private val pool = Executors.newCachedThreadPool()
    private val tasks = ConcurrentHashMap<String, Task>()
    @Volatile
    var token: String = UUID.randomUUID().toString().replace("-", "").take(16)
        private set

    val port: Int get() = server?.localPort ?: 0

    val urls: List<String>
        get() = if (running.get()) localIps().map { "http://$it:$port/s/$token/" } else emptyList()

    fun regenToken() {
        token = UUID.randomUUID().toString().replace("-", "").take(16)
    }

    fun start(port: Int = 1016): Int {
        if (running.get()) return this.port
        val ss = ServerSocket(port)
        server = ss
        running.set(true)
        Thread({ acceptLoop(ss) }, "dpr-share-http").start()
        return ss.localPort
    }

    fun stop() {
        running.set(false)
        runCatching { server?.close() }
        server = null
        pool.shutdownNow()
    }

    fun state(): JSONObject = JSONObject()
        .put("running", running.get())
        .put("port", port)
        .put("token", token)
        .put("urls", JSONArray(urls))
        .put("alias", alias)

    private fun acceptLoop(ss: ServerSocket) {
        while (running.get()) {
            val socket = try {
                ss.accept()
            } catch (_: Exception) {
                if (!running.get()) break
                continue
            }
            pool.execute {
                try {
                    socket.use { handle(it) }
                } catch (e: Exception) {
                    onError(e.message ?: e.javaClass.simpleName)
                }
            }
        }
    }

    private fun handle(socket: Socket) {
        socket.soTimeout = 30_000
        val input = BufferedInputStream(socket.getInputStream())
        val out = socket.getOutputStream()
        val (method, target, headers) = readHead(input)
        val path = target.substringBefore('?')
        val query = target.substringAfter('?', "")
        val len = headers["content-length"]?.trim()?.toLongOrNull() ?: -1L

        when {
            method == "GET" && path == "/api/share/config" -> {
                respondJson(out, 200, JSONObject()
                    .put("port", port)
                    .put("autoRender", true)
                    .put("maxBytes", MAX_FILE_BYTES)
                    .put("deviceAlias", alias))
            }
            method == "GET" && path == "/api/share/tasks" -> {
                if (!tokenOk(query)) {
                    respondJson(out, 403, JSONObject().put("message", "分享链接已失效"))
                    return
                }
                val arr = JSONArray()
                tasks.values.sortedByDescending { it.createdAt }.take(32).forEach { t ->
                    syncExport(t)
                    arr.put(JSONObject()
                        .put("id", t.id)
                        .put("fileName", t.fileName)
                        .put("status", t.status)
                        .put("progress", if (t.status == "done") 100 else 0)
                        .put("message", t.message)
                        .put("output", File(t.outputPath).name)
                        .put("createdAt", t.createdAt))
                }
                respondJson(out, 200, JSONObject().put("tasks", arr))
            }
            method == "POST" && path == "/api/share/upload" -> {
                val chunked = headers["transfer-encoding"]?.contains("chunked", ignoreCase = true) == true
                handleUpload(input, out, query, len, chunked)
            }
            method == "GET" && path.startsWith("/api/share/video/") -> {
                if (!tokenOk(query)) {
                    respondJson(out, 403, JSONObject().put("message", "分享链接已失效"))
                    return
                }
                val id = path.removePrefix("/api/share/video/")
                val t = tasks[id]
                if (t != null) syncExport(t)
                val file = File(t?.outputPath.orEmpty())
                if (t?.status != "done" || !file.isFile) {
                    respondJson(out, 404, JSONObject().put("message", "成片尚未就绪"))
                    return
                }
                respondFile(out, file)
            }
            method == "GET" && path.startsWith("/s/") -> {
                val rest = path.removePrefix("/s/")
                val hasSlash = rest.contains('/')
                val (got, asset) = splitOnce(rest, '/') ?: (rest to "")
                if (got != token) {
                    respondRaw(out, 404, "text/plain; charset=utf-8", "link expired".toByteArray())
                    return
                }
                // `/s/<token>` 必须 301 到 `/s/<token>/`：分享页使用相对资源路径 `./assets/...`，
                // 缺少尾斜杠时浏览器会解析成 `/s/assets/...`，丢掉 token 全部 404。
                if (!hasSlash) {
                    val suffix = if (query.isNotEmpty()) "?$query" else ""
                    respondRedirect(out, "/s/$got/$suffix")
                    return
                }
                serveAsset(out, asset)
            }
            else -> respondJson(out, 404, JSONObject().put("message", "Not Found"))
        }
    }

    private fun tokenOk(query: String): Boolean {
        val got = queryParam(query, "token")
        return got.isNotEmpty() && got == token
    }

    private fun handleUpload(input: BufferedInputStream, out: java.io.OutputStream, query: String, len: Long, chunked: Boolean) {
        if (!tokenOk(query)) {
            respondJson(out, 403, JSONObject().put("message", "分享链接已失效，请刷新链接"))
            return
        }
        val rawName = queryParam(query, "name")
        val name = safeName(rawName)
        if (!isChartFile(name)) {
            respondJson(out, 400, JSONObject().put("message", "只接受 .pez / .zip / .json / .pec 谱面文件"))
            return
        }
        if (chunked || len < 0) {
            respondJson(out, 411, JSONObject().put("message", "上传缺少 Content-Length，暂不支持 chunked 上传"))
            return
        }
        if (len == 0L) {
            respondJson(out, 400, JSONObject().put("message", "上传文件为空"))
            return
        }
        if (len > MAX_FILE_BYTES) {
            respondJson(out, 413, JSONObject().put("message", "文件超过大小上限"))
            return
        }
        if (tasks.values.count { it.status == "receiving" || it.status == "queued" || it.status == "rendering" } >= MAX_TASKS) {
            respondJson(out, 429, JSONObject().put("message", "渲染队列已满，请稍后再试"))
            return
        }
        val id = UUID.randomUUID().toString().replace("-", "").take(12)
        val dir = runCatching { DprPaths.ensureChartDir() }.getOrElse {
            File(context.cacheDir, "share_in").apply { mkdirs() }
        }
        val target = File(dir, "${id}_$name")
        val tmp = File(dir, ".$id.part")
        val task = Task(id = id, fileName = name, chartPath = target.absolutePath, outputPath = File(DprPaths.ensureVideoDir(), "$id.mp4").absolutePath)
        tasks[id] = task
        try {
            var remaining = len
            java.io.FileOutputStream(tmp).use { fos ->
                val buf = ByteArray(64 * 1024)
                while (remaining > 0L) {
                    val want = minOf(remaining, buf.size.toLong()).toInt()
                    val n = input.read(buf, 0, want)
                    if (n < 0) break
                    if (n == 0) continue
                    fos.write(buf, 0, n)
                    remaining -= n
                }
            }
            if (remaining != 0L) throw java.io.IOException("上传不完整，缺少 $remaining 字节")
            if (target.exists()) target.delete()
            if (!tmp.renameTo(target)) {
                tmp.copyTo(target, overwrite = true)
                tmp.delete()
            }
        } catch (e: Exception) {
            tmp.delete()
            task.status = "failed"
            task.message = "接收失败：${e.message ?: e.javaClass.simpleName}"
            respondJson(out, 500, JSONObject().put("message", task.message))
            return
        }
        task.status = "queued"
        task.message = "等待渲染…"
        val exportId = runCatching { onEnqueue(target, id) }.getOrElse {
            task.status = "failed"
            task.message = "入队失败：${it.message ?: it.javaClass.simpleName}"
            respondJson(out, 500, JSONObject().put("message", task.message))
            return
        }
        task.exportId = exportId.orEmpty()
        task.status = "rendering"
        task.message = "渲染中…"
        respondJson(out, 200, JSONObject().put("taskId", id).put("status", "rendering"))
    }

    /** 从进程级导出队列实时同步任务状态，避免另起一套状态机。 */
    private fun syncExport(t: Task) {
        val eid = t.exportId.ifBlank { return }
        val q = EngineHost.queueIfReady() ?: return
        val e = q.tasks.firstOrNull { it.id == eid } ?: return
        t.status = when (e.status) {
            ExportStatus.DONE -> "done"
            ExportStatus.FAILED, ExportStatus.CANCELED -> "failed"
            ExportStatus.RUNNING -> "rendering"
            else -> "queued"
        }
        t.message = e.error.ifBlank { e.warning.ifBlank { t.message } }
        if (e.outputUri.isNotBlank()) {
            val uri = e.outputUri.removePrefix("file://")
            val out = File(uri)
            if (out.isFile) t.outputPath = out.absolutePath
        }
    }

    private fun serveAsset(out: java.io.OutputStream, asset: String) {
        val rel = asset.ifEmpty { "index.html" }
        if (rel.contains("..") || !rel.all { it.isLetterOrDigit() || it in "-_./" }) {
            respondRaw(out, 400, "text/plain; charset=utf-8", "invalid asset".toByteArray())
            return
        }
        val direct = runCatching { context.assets.open("share/$rel").use { it.readBytes() } }.getOrNull()
        if (direct != null) {
            respondRaw(out, 200, mimeOf(rel), direct)
            return
        }
        // 静态资源（目录下的文件）缺失时不能拿 index.html 顶着 MIME 返回；只给
        // 无扩展名的前端路由（如 `/s/<token>/`）走 index.html 兜底。
        val isAssetPath = rel.startsWith("assets/") || rel.substringAfterLast('/').contains('.')
        if (isAssetPath && rel != "index.html") {
            respondRaw(out, 404, "text/plain; charset=utf-8", "asset not found".toByteArray())
            return
        }
        val index = runCatching { context.assets.open("share/index.html").use { it.readBytes() } }.getOrNull()
        if (index == null) {
            respondRaw(out, 503, "text/html; charset=utf-8",
                "分享页资源未构建，请执行 pnpm build:share".toByteArray(Charsets.UTF_8))
            return
        }
        respondRaw(out, 200, "text/html; charset=utf-8", index)
    }

    private fun readHead(input: BufferedInputStream): Triple<String, String, Map<String, String>> {
        val line = readLine(input) ?: return Triple("", "", emptyMap())
        val parts = line.split(' ')
        val method = parts.getOrElse(0) { "" }
        val target = parts.getOrElse(1) { "" }
        val headers = HashMap<String, String>()
        while (true) {
            val h = readLine(input) ?: break
            if (h.isEmpty()) break
            val idx = h.indexOf(':')
            if (idx > 0) headers[h.substring(0, idx).trim().lowercase()] = h.substring(idx + 1).trim()
        }
        return Triple(method, target, headers)
    }

    private fun readLine(input: BufferedInputStream): String? {
        val buf = ByteArray(4096)
        var n = 0
        while (true) {
            val b = input.read()
            if (b < 0) return if (n == 0) null else String(buf, 0, n, Charsets.ISO_8859_1)
            if (b == '\n'.code) {
                val end = if (n > 0 && buf[n - 1] == '\r'.code.toByte()) n - 1 else n
                return String(buf, 0, end, Charsets.ISO_8859_1)
            }
            if (n >= buf.size) return String(buf, 0, n, Charsets.ISO_8859_1)
            buf[n++] = b.toByte()
        }
    }

    private fun respondJson(out: java.io.OutputStream, status: Int, json: JSONObject) {
        respondRaw(out, status, "application/json; charset=utf-8", json.toString().toByteArray(Charsets.UTF_8))
    }

    private fun respondRedirect(out: java.io.OutputStream, location: String) {
        val head = "HTTP/1.1 301 Moved Permanently\r\nLocation: $location\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        out.write(head.toByteArray(Charsets.ISO_8859_1))
        out.flush()
    }

    private fun respondRaw(out: java.io.OutputStream, status: Int, contentType: String, body: ByteArray) {
        val reason = when (status) {
            200 -> "OK"; 400 -> "Bad Request"; 403 -> "Forbidden"; 404 -> "Not Found"
            411 -> "Length Required"; 413 -> "Payload Too Large"; 429 -> "Too Many Requests"
            500 -> "Internal Server Error"; 503 -> "Service Unavailable"; else -> "OK"
        }
        val head = "HTTP/1.1 $status $reason\r\nContent-Type: $contentType\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n"
        out.write(head.toByteArray(Charsets.ISO_8859_1))
        out.write(body)
        out.flush()
    }

    private fun respondFile(out: java.io.OutputStream, file: File) {
        val head = "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: ${file.length()}\r\nConnection: close\r\n\r\n"
        out.write(head.toByteArray(Charsets.ISO_8859_1))
        FileInputStream(file).use { fis -> fis.copyTo(out, 64 * 1024) }
        out.flush()
    }

    companion object {
        private const val MAX_FILE_BYTES = 2L * 1024 * 1024 * 1024
        private const val MAX_TASKS = 8

        fun localIps(): List<String> {
            val out = mutableListOf<String>()
            runCatching {
                val en = NetworkInterface.getNetworkInterfaces()
                while (en.hasMoreElements()) {
                    val ni = en.nextElement()
                    if (ni.isLoopback || !ni.isUp) continue
                    val addrs = ni.inetAddresses
                    while (addrs.hasMoreElements()) {
                        val a = addrs.nextElement()
                        if (a is Inet4Address && !a.isLoopbackAddress && !a.isLinkLocalAddress && !a.isAnyLocalAddress) {
                            a.hostAddress?.let { out.add(it) }
                        }
                    }
                }
            }
            return (out.ifEmpty { listOf("127.0.0.1") }).distinct()
        }

        fun queryParam(query: String, key: String): String {
            val pairs = query.split('&')
            for (p in pairs) {
                val (k, v) = splitOnce(p, '=') ?: continue
                if (k == key) return runCatching { URLDecoder.decode(v, "UTF-8") }.getOrDefault(v)
            }
            return ""
        }

        fun safeName(raw: String): String {
            val cleaned = raw.substringAfterLast('/').replace(Regex("""[\\/:*?"<>|\r\n]"""), "_").trim('.', ' ')
            return cleaned.ifBlank { "share.chart" }
        }

        fun isChartFile(name: String): Boolean =
            listOf(".pez", ".zip", ".json", ".pec").any { name.endsWith(it, ignoreCase = true) }

        fun mimeOf(path: String): String = when (path.substringAfterLast('.', "").lowercase()) {
            "html" -> "text/html; charset=utf-8"
            "js", "mjs" -> "text/javascript; charset=utf-8"
            "css" -> "text/css; charset=utf-8"
            "json" -> "application/json; charset=utf-8"
            "svg" -> "image/svg+xml"
            "png" -> "image/png"
            "ico" -> "image/x-icon"
            "woff2" -> "font/woff2"
            "ttf" -> "font/ttf"
            else -> "application/octet-stream"
        }

        fun splitOnce(s: String, sep: Char): Pair<String, String>? {
            val i = s.indexOf(sep)
            return if (i < 0) null else s.substring(0, i) to s.substring(i + 1)
        }
    }
}
