package app.DPRecorder.Next.net

import app.DPRecorder.Next.i18n.tr
import app.DPRecorder.Next.storage.DprPaths
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URL
import java.net.URLEncoder
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

private const val MAX_VIDEO_BYTES = 2L * 1024 * 1024 * 1024

/** 局域网里发现到的 / 手动填写的电脑端「网上渲染」设备。 */
data class NetDevice(
    val alias: String,
    val ip: String,
    val port: Int,
    val protocol: String = "http",
    val fingerprint: String = "",
)

/** 电脑端回传的成片。 */
data class NetReceived(val file: File, val from: String)

/**
 * Android 端「网上渲染」的 LocalSend 客户端。
 *
 * 协议与桌面端 `DPR/src-tauri/src/netrender.rs` 对齐：
 * 1. 手机先在本地起一个回调 HTTP 服务（随机端口），把端口写进 `info.port`；
 * 2. 向 `http://<电脑>:<端口>` 发 `prepare-upload` / `upload` 把谱面发过去；
 * 3. 电脑渲染完成后按 `info.protocol` / `info.port` 回调手机：`prepare-upload` → `upload`，
 *    手机把成片存进 `/sdcard/Android/data/app.DPRecorder.Next/files/video`。
 *
 * 电脑端需在「网上渲染」页启动服务，并打开「自动渲染」与「渲染完成后回传」。
 */
object NetRenderClient {
    const val DEFAULT_PORT = 1016
    private const val MULTICAST_ADDR = "224.0.0.167"
    private const val MULTICAST_PORT = 53317

    fun deviceInfo(alias: String, port: Int, fingerprint: String): JSONObject = JSONObject().apply {
        put("alias", alias)
        put("version", "2.1")
        put("deviceModel", "DPRecorder-Next-Android")
        put("deviceType", "mobile")
        put("fingerprint", fingerprint)
        put("port", port)
        put("protocol", "http")
        put("download", false)
    }

    /** 发一条 LocalSend announce；电脑端的组播监听收到后会 POST `/register` 回我们的回调服务。 */
    fun announce(alias: String, port: Int, fingerprint: String) {
        val payload = deviceInfo(alias, port, fingerprint).put("announcement", true).toString().toByteArray()
        DatagramSocket().use { sock ->
            sock.soTimeout = 1500
            val addr = InetAddress.getByName(MULTICAST_ADDR)
            sock.send(DatagramPacket(payload, payload.size, addr, MULTICAST_PORT))
        }
    }

    /** 查询电脑端设备信息（顺便确认地址/端口可达）。 */
    fun fetchInfo(host: String, port: Int, timeoutMs: Int = 4000): NetDevice {
        val conn = open(URL("http://${host.trim()}:$port/api/localsend/v2/info"), "GET", timeoutMs)
        try {
            val text = readText(conn.inputStream)
            val o = JSONObject(text)
            return NetDevice(
                alias = o.optString("alias").ifBlank { host },
                ip = host.trim(),
                port = o.optInt("port", port).let { if (it <= 0) port else it },
                protocol = o.optString("protocol").ifBlank { "http" },
                fingerprint = o.optString("fingerprint"),
            )
        } finally {
            conn.disconnect()
        }
    }

    /**
     * 把谱面发给电脑端。返回 `prepare-upload` 的响应（含 sessionId）；上传失败抛异常。
     */
    fun sendChart(
        host: String,
        port: Int,
        pin: String,
        file: File,
        alias: String,
        callbackPort: Int,
        fingerprint: String,
        timeoutMs: Int = 300_000,
    ) {
        val fileId = UUID.randomUUID().toString().replace("-", "").take(12)
        val files = JSONObject().put(
            fileId,
            JSONObject().apply {
                put("id", fileId)
                put("fileName", file.name)
                put("size", file.length())
                put("fileType", "application/octet-stream")
            },
        )
        val body = JSONObject().apply {
            put("info", deviceInfo(alias, callbackPort, fingerprint))
            put("files", files)
        }
        val pinQuery = if (pin.isNotBlank()) "?pin=" + URLEncoder.encode(pin, "UTF-8") else ""
        val base = "http://${host.trim()}:$port"
        val prep = open(URL("$base/api/localsend/v2/prepare-upload$pinQuery"), "POST", 8000)
        val prepText = try {
            prep.doOutput = true
            prep.setRequestProperty("Content-Type", "application/json")
            prep.outputStream.use { it.write(body.toString().toByteArray()) }
            val code = prep.responseCode
            val text = readText(if (code in 200..299) prep.inputStream else prep.errorStream)
            if (code !in 200..299) throw IllegalStateException(tr("电脑端拒绝接收（HTTP {0}）：{1}", code, text.take(160)))
            text
        } finally {
            prep.disconnect()
        }
        val prepared = JSONObject(prepText)
        val sessionId = prepared.optString("sessionId")
        val token = prepared.optJSONObject("files")?.optString(fileId).orEmpty()
        if (sessionId.isBlank() || token.isBlank()) throw IllegalStateException(tr("电脑端没有返回会话或文件 token"))

        val uploadUrl = URL(
            "$base/api/localsend/v2/upload?sessionId=" + enc(sessionId) + "&fileId=" + enc(fileId) + "&token=" + enc(token),
        )
        val conn = open(uploadUrl, "POST", timeoutMs)
        try {
            conn.doOutput = true
            conn.setRequestProperty("Content-Type", "application/octet-stream")
            conn.setFixedLengthStreamingMode(file.length())
            file.inputStream().use { input ->
                conn.outputStream.use { out -> input.copyTo(out, 64 * 1024) }
            }
            val code = conn.responseCode
            if (code !in 200..299) {
                val text = readText(conn.errorStream)
                throw IllegalStateException(tr("上传谱面失败（HTTP {0}）：{1}", code, text.take(160)))
            }
            readText(conn.inputStream)
        } finally {
            conn.disconnect()
        }
    }

    private fun enc(s: String): String = URLEncoder.encode(s, "UTF-8")

    private fun open(url: URL, method: String, timeoutMs: Int): HttpURLConnection {
        val conn = url.openConnection() as HttpURLConnection
        conn.requestMethod = method
        conn.connectTimeout = minOf(timeoutMs, 8000)
        conn.readTimeout = timeoutMs
        conn.useCaches = false
        conn.instanceFollowRedirects = false
        return conn
    }

    private fun readText(stream: InputStream?): String =
        stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() } ?: ""

    /**
     * 手机端回调 HTTP 服务：接收电脑端的 register（发现）与回传成片（prepare-upload / upload）。
     */
    class CallbackServer(
        private val alias: String,
        private val fingerprint: String,
        private val onDevice: (NetDevice) -> Unit,
        private val onReceived: (NetReceived) -> Unit,
        private val onError: (String) -> Unit = {},
    ) {
        private var server: ServerSocket? = null
        private val running = AtomicBoolean(false)
        private val pool = Executors.newCachedThreadPool()
        private val sessions = ConcurrentHashMap<String, MutableMap<String, Pending>>()

        private data class Pending(val name: String, val token: String, var done: Boolean = false)

        val port: Int get() = server?.localPort ?: 0

        fun start(): Int {
            val ss = ServerSocket(0)
            server = ss
            running.set(true)
            Thread({ acceptLoop(ss) }, "netrender-cb").start()
            return ss.localPort
        }

        fun stop() {
            running.set(false)
            runCatching { server?.close() }
            server = null
            pool.shutdownNow()
        }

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
            val peerIp = socket.inetAddress.hostAddress.orEmpty()

            when {
                method == "GET" && (path == "/api/localsend/v2/info" || path == "/api/localsend/v2/register") -> {
                    respond(out, 200, deviceInfo(alias, port, fingerprint))
                }
                method == "POST" && (path == "/api/localsend/v2/register" || path == "/api/localsend/v1/register") -> {
                    val text = readBodyText(input, len)
                    val o = runCatching { JSONObject(text) }.getOrNull()
                    if (o != null) {
                        onDevice(
                            NetDevice(
                                alias = o.optString("alias").ifBlank { peerIp },
                                ip = peerIp,
                                port = o.optInt("port", MULTICAST_PORT).let { if (it <= 0) MULTICAST_PORT else it },
                                protocol = o.optString("protocol").ifBlank { "http" },
                                fingerprint = o.optString("fingerprint"),
                            ),
                        )
                    }
                    respond(out, 200, deviceInfo(alias, port, fingerprint))
                }
                method == "POST" && path == "/api/localsend/v2/prepare-upload" -> {
                    val text = readBodyText(input, len)
                    val o = JSONObject(text)
                    val files = o.optJSONObject("files") ?: JSONObject()
                    val sid = UUID.randomUUID().toString().replace("-", "").take(16)
                    val tokens = JSONObject()
                    val map = ConcurrentHashMap<String, Pending>()
                    val keys = files.keys()
                    while (keys.hasNext()) {
                        val fid = keys.next()
                        val meta = files.optJSONObject(fid) ?: continue
                        val name = safeName(meta.optString("fileName").ifBlank { "received.bin" })
                        val token = UUID.randomUUID().toString().replace("-", "").take(16)
                        map[fid] = Pending(name, token)
                        tokens.put(fid, token)
                    }
                    sessions[sid] = map
                    respond(out, 200, JSONObject().put("sessionId", sid).put("files", tokens))
                }
                method == "POST" && path == "/api/localsend/v2/upload" -> {
                    val sid = queryParam(query, "sessionId")
                    val fid = queryParam(query, "fileId")
                    val token = queryParam(query, "token")
                    val pending = sessions[sid]?.get(fid)
                    if (pending == null || pending.token != token) {
                        respond(out, 403, JSONObject().put("message", "token 无效"))
                        return
                    }
                    val chunked = headers["transfer-encoding"]?.lowercase()?.contains("chunked") == true
                    if (chunked || len < 0L) {
                        respond(out, 411, JSONObject().put("message", "上传缺少 Content-Length，暂不支持 chunked 上传"))
                        return
                    }
                    if (len == 0L) {
                        respond(out, 400, JSONObject().put("message", "上传文件为空"))
                        return
                    }
                    if (len > MAX_VIDEO_BYTES) {
                        respond(out, 413, JSONObject().put("message", "成片超过大小上限"))
                        return
                    }
                    val file = try {
                        receiveToFile(input, len, pending.name)
                    } catch (e: Exception) {
                        respond(out, 500, JSONObject().put("message", "接收失败：${e.message ?: e.javaClass.simpleName}"))
                        return
                    }
                    pending.done = true
                    respond(out, 200, JSONObject())
                    onReceived(NetReceived(file, peerIp))
                }
                method == "POST" && path == "/api/localsend/v2/cancel" -> {
                    respond(out, 200, JSONObject())
                }
                else -> respond(out, 404, JSONObject().put("message", "Not Found"))
            }
        }

        private fun receiveToFile(input: InputStream, contentLength: Long, name: String): File {
            val dir = runCatching { DprPaths.ensureVideoDir() }.getOrElse {
                // 没有存储权限时退回应用私有目录，至少不丢文件。
                java.io.File(System.getProperty("java.io.tmpdir") ?: "/data/local/tmp").apply { mkdirs() }
            }
            val stem = DprPaths.safeName(name.substringBeforeLast('.'))
            val ext = "." + name.substringAfterLast('.', "mp4").ifBlank { "mp4" }
            var target = java.io.File(dir, stem + ext)
            var i = 1
            while (target.exists()) target = java.io.File(dir, "${stem}_${i++}$ext")
            val tmp = java.io.File(target.parentFile, ".${UUID.randomUUID()}.part")
            try {
                var remaining = contentLength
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
                if (remaining != 0L) throw java.io.IOException("成片接收不完整，缺少 $remaining 字节")
                if (target.exists()) target.delete()
                if (!tmp.renameTo(target)) {
                    tmp.copyTo(target, overwrite = true)
                    tmp.delete()
                }
                return target
            } catch (e: Exception) {
                tmp.delete()
                throw e
            }
        }

        private fun safeName(raw: String): String =
            raw.substringAfterLast('/').substringAfterLast('\\')
                .replace(Regex("""[\\/:*?"<>|\u0000-\u001f]"""), "_")
                .trim().trim('.').ifBlank { "received.bin" }.take(120)

        private fun queryParam(query: String, key: String): String =
            query.split('&').firstNotNullOfOrNull { kv ->
                val i = kv.indexOf('=')
                if (i > 0 && kv.substring(0, i) == key) {
                    java.net.URLDecoder.decode(kv.substring(i + 1), "UTF-8")
                } else null
            }.orEmpty()

        private data class Head(val method: String, val target: String, val headers: Map<String, String>)

        private fun readHead(input: InputStream): Head {
            val buf = ByteArrayOutputStream()
            var b = input.read()
            while (b >= 0) {
                buf.write(b)
                val arr = buf.toByteArray()
                if (arr.size >= 4 && arr[arr.size - 4] == '\r'.code.toByte() && arr[arr.size - 3] == '\n'.code.toByte() &&
                    arr[arr.size - 2] == '\r'.code.toByte() && arr[arr.size - 1] == '\n'.code.toByte()
                ) break
                if (arr.size > 64 * 1024) throw IllegalStateException("请求头过大")
                b = input.read()
            }
            val lines = buf.toString("UTF-8").split("\r\n")
            val first = lines.firstOrNull().orEmpty().split(" ")
            val headers = HashMap<String, String>()
            for (line in lines.drop(1)) {
                val i = line.indexOf(':')
                if (i > 0) headers[line.substring(0, i).trim().lowercase()] = line.substring(i + 1).trim()
            }
            return Head(first.getOrElse(0) { "" }, first.getOrElse(1) { "/" }, headers)
        }

        private fun readBodyText(input: InputStream, len: Long): String {
            if (len <= 0) return ""
            if (len > 32L * 1024 * 1024) throw IllegalStateException("请求体过大")
            val bytes = ByteArray(len.toInt())
            var off = 0
            while (off < bytes.size) {
                val n = input.read(bytes, off, bytes.size - off)
                if (n < 0) break
                off += n
            }
            return String(bytes, 0, off, Charsets.UTF_8)
        }

        private fun respond(out: OutputStream, code: Int, body: JSONObject) {
            val bytes = body.toString().toByteArray(Charsets.UTF_8)
            val reason = when (code) {
                200 -> "OK"
                400 -> "Bad Request"
                403 -> "Forbidden"
                404 -> "Not Found"
                411 -> "Length Required"
                413 -> "Payload Too Large"
                429 -> "Too Many Requests"
                500 -> "Internal Server Error"
                else -> "Error"
            }
            val head = "HTTP/1.1 $code $reason\r\nContent-Type: application/json\r\n" +
                "Content-Length: ${bytes.size}\r\nConnection: close\r\n\r\n"
            out.write(head.toByteArray(Charsets.UTF_8))
            out.write(bytes)
            out.flush()
        }
    }
}
