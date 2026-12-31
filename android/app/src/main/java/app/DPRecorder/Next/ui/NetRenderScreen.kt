package app.DPRecorder.Next.ui

import app.DPRecorder.Next.i18n.tr

import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.DPRecorder.Next.net.NetDevice
import app.DPRecorder.Next.net.NetRenderClient
import app.DPRecorder.Next.net.ClusterWorker
import app.DPRecorder.Next.storage.DprPaths
import app.DPRecorder.Next.storage.rememberStorageGate
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.util.UUID

/**
 * 安卓端「网上渲染」：手机作为 LocalSend 发送端，把谱面发到同一局域网里运行
 * 桌面端 DPR「网上渲染」服务的电脑；电脑自动渲染后按 LocalSend 协议回传成片，
 * 手机在本地回调服务里接收并保存到 `/sdcard/Android/data/app.DPRecorder.Next/files/video`。
 *
 * 电脑端需先在「网上渲染」页启动服务，并打开「自动渲染」与「渲染完成后回传」。
 */
@Composable
fun NetRenderScreen(onTab: (String) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val prefs = remember { context.getSharedPreferences("netrender", android.content.Context.MODE_PRIVATE) }
    val storage = rememberStorageGate()

    var host by remember { mutableStateOf(prefs.getString("host", "") ?: "") }
    var port by remember { mutableStateOf(prefs.getString("port", NetRenderClient.DEFAULT_PORT.toString()) ?: "1016") }
    var pin by remember { mutableStateOf(prefs.getString("pin", "") ?: "") }
    val fingerprint = remember {
        prefs.getString("fp", null) ?: UUID.randomUUID().toString().replace("-", "").take(16).also {
            prefs.edit().putString("fp", it).apply()
        }
    }
    val alias = remember { "DPRecorder-Next@" + (Build.MODEL ?: "Android") }

    var callbackPort by remember { mutableStateOf(0) }
    var devices by remember { mutableStateOf<List<NetDevice>>(emptyList()) }
    var received by remember { mutableStateOf<List<File>>(emptyList()) }
    var chartPath by remember { mutableStateOf<String?>(null) }
    var chartName by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var clusterUrl by remember { mutableStateOf(prefs.getString("cluster_url", "") ?: "") }
    var clusterRunning by remember { mutableStateOf(false) }
    var clusterStatus by remember { mutableStateOf("") }

    val mainHandler = remember { Handler(Looper.getMainLooper()) }
    storage.onDenied = { message = it }

    fun refreshReceived() {
        received = runCatching {
            DprPaths.videoDir.listFiles()
                ?.filter { it.isFile && it.name.endsWith(".mp4", ignoreCase = true) }
                ?.sortedByDescending { it.lastModified() }?.take(8) ?: emptyList()
        }.getOrDefault(emptyList())
    }
    LaunchedEffect(Unit) {
        refreshReceived()
        if (!storage.hasAccess()) storage.run { }
    }
    LaunchedEffect(Unit) {
        while (true) {
            clusterRunning = ClusterWorker.running
            clusterStatus = ClusterWorker.status
            delay(500)
        }
    }

    fun saveOptions() {
        prefs.edit().putString("host", host).putString("port", port).putString("pin", pin).apply()
    }

    DisposableEffect(Unit) {
        val server = NetRenderClient.CallbackServer(
            alias = alias,
            fingerprint = fingerprint,
            onDevice = { d ->
                mainHandler.post {
                    devices = (devices.filterNot { it.ip == d.ip && it.port == d.port } + d)
                    message = tr("发现设备：{0}（{1}:{2}）", d.alias, d.ip, d.port)
                }
            },
            onReceived = { r ->
                mainHandler.post {
                    received = listOf(r.file) + received.filter { it.absolutePath != r.file.absolutePath }
                    message = tr("已收到成片：{0} → {1}", r.file.name, DprPaths.DISPLAY_VIDEO)
                    refreshReceived()
                }
            },
            onError = { err ->
                mainHandler.post { message = tr("回调服务错误：{0}", err.take(160)) }
            },
        )
        callbackPort = runCatching { server.start() }.getOrDefault(0)
        if (callbackPort == 0) message = tr("本地回调服务启动失败")
        onDispose { server.stop() }
    }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val copied = withContext(Dispatchers.IO) { copyInputToCache(context, uri) }
            if (copied == null) {
                message = tr("读不到选中的文件")
            } else {
                chartPath = copied.absolutePath
                chartName = copied.name
                message = tr("已选择谱面：{0}", copied.name)
            }
        }
    }

    fun connect() {
        val h = host.trim()
        val p = port.trim().toIntOrNull() ?: NetRenderClient.DEFAULT_PORT
        if (h.isBlank()) {
            message = tr("请先填写电脑的局域网 IP")
            return
        }
        saveOptions()
        busy = true
        scope.launch {
            val r = withContext(Dispatchers.IO) { runCatching { NetRenderClient.fetchInfo(h, p) } }
            busy = false
            r.onSuccess { d ->
                devices = devices.filterNot { it.ip == d.ip && it.port == d.port } + d
                message = tr("已连接：{0}（{1}:{2}）", d.alias, d.ip, d.port)
            }.onFailure { e ->
                message = tr("连接失败：{0}", e.message ?: e.javaClass.simpleName)
            }
        }
    }

    fun search() {
        if (callbackPort <= 0) {
            message = tr("本地回调服务还没就绪")
            return
        }
        saveOptions()
        scope.launch {
            val r = withContext(Dispatchers.IO) {
                runCatching { NetRenderClient.announce(alias, callbackPort, fingerprint) }
            }
            message = r.fold(
                onSuccess = { tr("已发送局域网搜索，等待电脑端回应…") },
                onFailure = { tr("搜索广播失败：{0}", it.message ?: it.javaClass.simpleName) },
            )
        }
    }

    fun send() {
        val path = chartPath
        if (path == null) {
            message = tr("请先选择要发送的谱面")
            return
        }
        val h = host.trim()
        val p = port.trim().toIntOrNull() ?: NetRenderClient.DEFAULT_PORT
        if (h.isBlank()) {
            message = tr("请先填写电脑的局域网 IP")
            return
        }
        if (callbackPort <= 0) {
            message = tr("本地回调服务还没就绪")
            return
        }
        if (busy) return
        saveOptions()
        busy = true
        message = tr("正在发送谱面…")
        scope.launch {
            val r = withContext(Dispatchers.IO) {
                runCatching {
                    NetRenderClient.sendChart(
                        host = h, port = p, pin = pin.trim(),
                        file = File(path), alias = alias, callbackPort = callbackPort, fingerprint = fingerprint,
                    )
                }
            }
            busy = false
            message = r.fold(
                onSuccess = { tr("谱面已发送，等待电脑端渲染并回传成片…") },
                onFailure = { tr("发送失败：{0}", it.message ?: it.javaClass.simpleName) },
            )
        }
    }

    DprScaffold(
        part = Part.Editor,
        activeTab = "网上渲染",
        onTab = onTab,
        bottomBar = {
            Column(Modifier.fillMaxWidth().background(Phi.BgBase)) {
                Box(Modifier.fillMaxWidth().height(0.5.dp).background(Phi.Border3))
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        when {
                            busy -> tr("处理中…")
                            message != null -> message!!
                            else -> tr("选择谱面并发送到电脑渲染")
                        },
                        color = if (message?.contains(tr("失败")) == true || message?.contains(tr("错误")) == true) Phi.Error else Phi.TextSecondary,
                        fontSize = 12.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    Spacer(Modifier.width(8.dp))
                    DprButton(
                        tr("发送并渲染"),
                        { send() },
                        accent = true,
                        enabled = chartPath != null && host.isNotBlank() && callbackPort > 0 && !busy,
                    )
                }
            }
        },
    ) { _ ->
        Column(
            Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(start = 24.dp, end = 24.dp, top = 20.dp),
        ) {
            Text(tr("网上渲染"), color = Phi.Text, fontSize = 24.sp, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(6.dp))
            DprHint(
                tr("手机通过 LocalSend 协议把谱面发到局域网里的电脑（桌面端 DPR「网上渲染」服务），电脑渲染完成后自动回传成片到本机 {0}。", DprPaths.DISPLAY_VIDEO) +
                    tr("电脑端请先启动服务并打开「自动渲染」和「渲染完成后回传」。"),
            )

            DprGroup(tr("电脑端服务")) {
                DprConfigGrid(
                    cells = listOf(
                        CfgCell(tr("电脑地址（IP）")) {
                            DprTextField(
                                value = host,
                                onValueChange = { host = it; saveOptions() },
                                modifier = Modifier.fillMaxWidth(),
                            )
                        },
                        CfgCell(tr("端口")) {
                            DprTextField(
                                value = port,
                                onValueChange = { port = it.filter { c -> c.isDigit() }; saveOptions() },
                                numeric = true,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        },
                        CfgCell(tr("PIN（可选）")) {
                            DprTextField(
                                value = pin,
                                onValueChange = { pin = it; saveOptions() },
                                modifier = Modifier.fillMaxWidth(),
                            )
                        },
                    ),
                    preferColumns = 3,
                )
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    DprButton(tr("搜索局域网"), { search() }, accent = false)
                    Spacer(Modifier.width(8.dp))
                    DprButton(tr("连接测试"), { connect() }, accent = false, enabled = host.isNotBlank() && !busy)
                    Spacer(Modifier.weight(1f))
                    Text(
                        tr("本机回调端口：{0}", if (callbackPort > 0) callbackPort.toString() else "—"),
                        color = Phi.TextCaption,
                        fontSize = 11.sp,
                    )
                }
                DprHint(tr("默认端口 1016。也可以在电脑端用 LocalSend 直接发送谱面到电脑；这里由手机主动发送并等待回传。"))
            }

            DprGroup(tr("发现的电脑")) {
                if (devices.isEmpty()) {
                    Text(
                        tr("点「搜索局域网」或手动填写电脑 IP 后点「连接测试」"),
                        color = Phi.TextCaption,
                        fontSize = 13.sp,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
                    )
                } else {
                    devices.forEachIndexed { i, d ->
                        if (i > 0) DprHairline(Modifier.background(Phi.Border1))
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp)
                                .clickable {
                                    host = d.ip
                                    port = d.port.toString()
                                    saveOptions()
                                    message = tr("已选择设备：{0}", d.alias)
                                }
                                .padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f)) {
                                Text(d.alias, color = Phi.Text, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(
                                    "${d.ip}:${d.port}" + if (d.fingerprint.isNotBlank()) " · ${d.fingerprint.take(8)}" else "",
                                    color = Phi.TextCaption,
                                    fontSize = 11.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            if (host == d.ip && port == d.port.toString()) {
                                Text(tr("已选择"), color = Phi.Accent, fontSize = 12.sp)
                            }
                        }
                    }
                }
            }

            DprGroup(tr("集群渲染（作为工作节点）")) {
                DprConfigGrid(
                    cells = listOf(
                        CfgCell(tr("主节点地址")) {
                            DprTextField(
                                value = clusterUrl,
                                onValueChange = { clusterUrl = it; prefs.edit().putString("cluster_url", it).apply() },
                                modifier = Modifier.fillMaxWidth(),
                            )
                        },
                    ),
                    preferColumns = 1,
                )
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    DprButton(
                        if (clusterRunning) tr("停止工作节点") else tr("作为工作节点连接"),
                        {
                            if (clusterRunning) {
                                ClusterWorker.stop()
                            } else {
                                ClusterWorker.start(context, clusterUrl, alias)
                            }
                        },
                        accent = !clusterRunning,
                    )
                    Spacer(Modifier.width(8.dp))
                    Text(
                        clusterStatus.ifBlank {
                            tr("填写桌面端「集群渲染」主节点地址（如 http://192.168.1.10:1017），连接后本机接收任务并渲染回传")
                        },
                        color = Phi.TextCaption,
                        fontSize = 12.sp,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                }
            }

            DprGroup(tr("要发送的谱面")) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    DprButton(tr("选择谱面"), { picker.launch(arrayOf("*/*")) }, accent = chartPath == null)
                    Spacer(Modifier.width(10.dp))
                    Text(
                        if (chartPath == null) tr("未选择（.pez / .zip 谱面包或单文件谱面）") else chartName,
                        color = if (chartPath == null) Phi.TextCaption else Phi.Text,
                        fontSize = 14.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                }
            }

            DprGroup(tr("收到的成片 · {0}", DprPaths.DISPLAY_VIDEO)) {
                if (received.isEmpty()) {
                    Text(
                        tr("电脑端回传的成片（.mp4）会保存到 {0}", DprPaths.DISPLAY_VIDEO),
                        color = Phi.TextCaption,
                        fontSize = 13.sp,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
                    )
                } else {
                    received.forEachIndexed { i, f ->
                        if (i > 0) DprHairline(Modifier.background(Phi.Border1))
                        Row(
                            Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f)) {
                                Text(f.name, color = Phi.Text, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(
                                    tr("{0} · {1} KB", DprPaths.displayPath(f), (f.length() / 1024).coerceAtLeast(1)),
                                    color = Phi.TextCaption,
                                    fontSize = 11.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }
            }

            Spacer(Modifier.height(24.dp))
        }
    }
}
