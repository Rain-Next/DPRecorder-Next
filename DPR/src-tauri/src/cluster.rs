//! 集群渲染：主节点（master）把任务队列里的谱面分发给局域网内的多个工作节点（worker，
//! 桌面端 DPRecorder-Next 或安卓端 DPRecorder-Next），各节点用本机引擎渲染后回传成片，主节点汇总落盘。
//!
//! 只用标准库实现 HTTP 服务端与客户端（桌面端 Windows / macOS / Linux 通用）：
//! - 主节点监听 `0.0.0.0:<port>`（默认 1017），worker 主动轮询（拉模式）：
//!   `POST /api/cluster/register`、`POST /api/cluster/heartbeat`、`GET /api/cluster/poll`、
//!   `GET /api/cluster/chart/<id>`、`POST /api/cluster/result`、`POST /api/cluster/fail`、`GET /api/cluster/info`；
//! - 工作节点后台线程：注册 → 轮询任务 → 下载谱面 → 调用本机 `DPRecorder-Next --render` → 上传成片；
//! - 主节点定时检查节点心跳（30 秒超时），失联节点的任务自动重新排队（最多 3 次）。

use crate::render::RenderConfig;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, State};

const EVENT: &str = "cluster://update";
/// 主节点 HTTP 服务默认端口（避开网上渲染的 1016）。
const DEFAULT_PORT: u16 = 1017;
const MAX_CONNECTIONS: u64 = 64;
static ACTIVE_CONNECTIONS: AtomicU64 = AtomicU64::new(0);
/// 工作节点心跳超时（毫秒）。
const WORKER_TIMEOUT_MS: i64 = 30_000;
/// 单个任务最多分发次数（失败 / 节点失联后重排队）。
const MAX_TASK_ATTEMPTS: u32 = 3;
/// 工作节点单个渲染子进程的最长运行时间（秒）。
const RENDER_TIMEOUT_SECS: u64 = 10 * 60;
/// 单张谱面下载上限（字节）。
const MAX_CHART_BYTES: u64 = 512 * 1024 * 1024;
/// 上传成片的大小上限（4 GB）。
const MAX_RESULT_BYTES: u64 = 4 * 1024 * 1024 * 1024;

fn lock_inner(inner: &Arc<Mutex<Inner>>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn rand_hex(len: usize) -> String {
    static CTR: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
    let mut x = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
        ^ CTR.fetch_add(1, Ordering::Relaxed).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ ((std::process::id() as u64) << 17);
    const HEX: &[u8] = b"0123456789abcdef";
    let mut s = String::with_capacity(len);
    while s.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        s.push(HEX[(x & 0xf) as usize] as char);
    }
    s
}

// ───────────────────────────── 配置 / 状态模型 ─────────────────────────────

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClusterConfig {
    /// 主节点名称（显示在节点列表 / 连接状态里）。
    pub name: String,
    /// 主节点 HTTP 端口。
    pub port: u16,
    /// 成片输出目录；留空用设置里的默认输出目录。
    pub output_dir: String,
}

impl Default for ClusterConfig {
    fn default() -> Self {
        let host = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "PC".into());
        Self {
            name: format!("DPRecorder-Next@{host}"),
            port: DEFAULT_PORT,
            output_dir: String::new(),
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterTask {
    pub id: String,
    /// 谱面文件名。
    pub name: String,
    /// 主节点上的谱面路径。
    pub chart_path: String,
    /// queued / assigned / rendering / done / failed
    pub status: String,
    pub worker_id: String,
    pub worker_name: String,
    pub progress: f64,
    pub output: String,
    pub message: String,
    pub attempts: u32,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterWorkerInfo {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub online: bool,
    pub task_id: String,
    pub task_name: String,
    pub progress: f64,
    pub last_seen: i64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterView {
    pub master_running: bool,
    pub worker_running: bool,
    pub config: ClusterConfig,
    pub port: u16,
    pub addresses: Vec<String>,
    pub resolved_output_dir: String,
    pub tasks: Vec<ClusterTask>,
    pub workers: Vec<ClusterWorkerInfo>,
    /// 工作节点模式：主节点地址（http://IP:端口）。
    pub master_url: String,
    pub worker_name: String,
    pub worker_id: String,
    /// 工作节点当前正在渲染的任务。
    pub worker_task: Option<ClusterTask>,
    pub worker_progress: f64,
    pub worker_message: String,
    pub error: String,
}

struct WorkerState {
    id: String,
    name: String,
    platform: String,
    last_seen: i64,
    task_id: String,
    progress: f64,
}

struct Inner {
    master_running: bool,
    config: ClusterConfig,
    tasks: Vec<ClusterTask>,
    workers: HashMap<String, WorkerState>,
    worker_running: bool,
    master_url: String,
    worker_name: String,
    worker_id: String,
    worker_task: Option<ClusterTask>,
    worker_progress: f64,
    worker_message: String,
    error: String,
}

pub struct ClusterState {
    inner: Arc<Mutex<Inner>>,
    stop: Mutex<Option<Arc<AtomicBool>>>,
    worker_stop: Mutex<Option<Arc<AtomicBool>>>,
}

impl ClusterState {
    pub fn new() -> Self {
        let host = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "PC".into());
        Self {
            inner: Arc::new(Mutex::new(Inner {
                master_running: false,
                config: ClusterConfig::default(),
                tasks: Vec::new(),
                workers: HashMap::new(),
                worker_running: false,
                master_url: String::new(),
                worker_name: format!("DPRecorder-Next@{host}"),
                worker_id: format!("w-{}", rand_hex(12)),
                worker_task: None,
                worker_progress: 0.0,
                worker_message: String::new(),
                error: String::new(),
            })),
            stop: Mutex::new(None),
            worker_stop: Mutex::new(None),
        }
    }
}

fn resolve_output_dir(config: &ClusterConfig) -> PathBuf {
    let raw = config.output_dir.trim();
    if !raw.is_empty() {
        return PathBuf::from(raw);
    }
    crate::common::get_output_dir().unwrap_or_else(|_| {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| std::env::temp_dir())
            .join("output")
    })
}

fn local_ips() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // 连多个目标探测不同网卡的出口 IP（默认路由 / 常见内网段 / VPN 虚拟网卡）。
    for target in ["8.8.8.8:80", "192.168.1.1:80", "172.16.0.1:80", "10.0.0.1:80"] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(target).is_ok() {
                if let Ok(addr) = sock.local_addr() {
                    let ip = addr.ip();
                    // 链路本地地址（169.254.0.0/16、fe80::/10）不是能跨机器访问的出口地址，跳过
                    // （IpAddr 本身没有 is_link_local，IPv4 / IPv6 要分开判断）。
                    let link_local = match ip {
                        IpAddr::V4(v4) => v4.is_link_local(),
                        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
                    };
                    if !ip.is_loopback() && !ip.is_unspecified() && !link_local {
                        let text = ip.to_string();
                        if !out.contains(&text) {
                            out.push(text);
                        }
                    }
                }
            }
        }
    }
    if out.is_empty() {
        out.push("127.0.0.1".into());
    }
    out
}

fn view_of(inner: &Arc<Mutex<Inner>>) -> ClusterView {
    let i = lock_inner(inner);
    let now = now_ms();
    let workers: Vec<ClusterWorkerInfo> = i
        .workers
        .values()
        .map(|w| {
            let task = i.tasks.iter().find(|t| t.id == w.task_id);
            ClusterWorkerInfo {
                id: w.id.clone(),
                name: w.name.clone(),
                platform: w.platform.clone(),
                online: now - w.last_seen <= WORKER_TIMEOUT_MS,
                task_id: w.task_id.clone(),
                task_name: task.map(|t| t.name.clone()).unwrap_or_default(),
                progress: if w.task_id.is_empty() { 0.0 } else { w.progress },
                last_seen: w.last_seen,
            }
        })
        .collect();
    let mut workers = workers;
    workers.sort_by(|a, b| a.name.cmp(&b.name));
    ClusterView {
        master_running: i.master_running,
        worker_running: i.worker_running,
        config: i.config.clone(),
        port: i.config.port,
        addresses: local_ips(),
        resolved_output_dir: resolve_output_dir(&i.config).display().to_string(),
        tasks: i.tasks.clone(),
        workers,
        master_url: i.master_url.clone(),
        worker_name: i.worker_name.clone(),
        worker_id: i.worker_id.clone(),
        worker_task: i.worker_task.clone(),
        worker_progress: i.worker_progress,
        worker_message: i.worker_message.clone(),
        error: i.error.clone(),
    }
}

fn emit_view(inner: &Arc<Mutex<Inner>>, app: &AppHandle) {
    let view = view_of(inner);
    if let Ok(v) = serde_json::to_value(&view) {
        let _ = app.emit(EVENT, v);
    }
}

// ───────────────────────────── Tauri 命令 ─────────────────────────────

#[tauri::command]
pub fn cluster_state(state: State<'_, ClusterState>) -> ClusterView {
    view_of(&state.inner)
}

#[tauri::command]
pub fn cluster_start_master(
    app: AppHandle,
    state: State<'_, ClusterState>,
    config: ClusterConfig,
) -> Result<ClusterView, String> {
    {
        let mut i = lock_inner(&state.inner);
        if i.master_running {
            return Ok(view_of(&state.inner));
        }
        let mut cfg = config;
        if cfg.port == 0 {
            cfg.port = DEFAULT_PORT;
        }
        i.config = cfg;
        i.error.clear();
    }
    let (port, name) = {
        let i = lock_inner(&state.inner);
        (i.config.port, i.config.name.clone())
    };
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .with_context(|| format!("无法监听端口 {port}（可能被其他程序占用）"))
        .map_err(|e| format!("{e:#}"))?;
    listener.set_nonblocking(true).map_err(|e| format!("{e:#}"))?;
    let stop = Arc::new(AtomicBool::new(false));
    *state.stop.lock().unwrap_or_else(|e| e.into_inner()) = Some(stop.clone());
    {
        let mut i = lock_inner(&state.inner);
        i.master_running = true;
    }
    tracing::info!("[集群渲染] 主节点启动：{name} http://0.0.0.0:{port}");

    let inner = state.inner.clone();
    let app2 = app.clone();
    let stop2 = stop.clone();
    thread::spawn(move || {
        while !stop2.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _peer)) => {
                    if ACTIVE_CONNECTIONS.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                        ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                        let _ = write_json(&mut stream, 503, &json!({"error": "too many connections"}));
                        continue;
                    }
                    let inner = inner.clone();
                    let app = app2.clone();
                    let run = move || {
                        struct Guard;
                        impl Drop for Guard {
                            fn drop(&mut self) {
                                ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                            }
                        }
                        let _g = Guard;
                        if let Err(e) = handle_conn(stream, inner.clone(), app.clone()) {
                            tracing::warn!("[集群渲染] 请求处理失败：{e:#}");
                        }
                    };
                    if thread::Builder::new().name("cluster-conn".into()).spawn(run).is_err() {
                        ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(12));
                }
                Err(_) => thread::sleep(Duration::from_millis(40)),
            }
        }
        {
            let mut i = lock_inner(&inner);
            i.master_running = false;
        }
        emit_view(&inner, &app2);
        tracing::info!("[集群渲染] 主节点已停止");
    });

    // 心跳超时清理：失联节点移除，其进行中的任务重新排队（超过次数标记失败）。
    let inner = state.inner.clone();
    let app3 = app.clone();
    let stop3 = stop.clone();
    thread::spawn(move || {
        while !stop3.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_secs(3));
            let mut changed = false;
            {
                let mut i = lock_inner(&inner);
                let now = now_ms();
                let dead: Vec<String> = i
                    .workers
                    .iter()
                    .filter(|(_, w)| now - w.last_seen > WORKER_TIMEOUT_MS)
                    .map(|(id, _)| id.clone())
                    .collect();
                for wid in dead {
                    if let Some(w) = i.workers.remove(&wid) {
                        if let Some(t) = i.tasks.iter_mut().find(|t| t.id == w.task_id) {
                            if t.status == "assigned" || t.status == "rendering" {
                                t.attempts += 1;
                                t.worker_id.clear();
                                t.worker_name.clear();
                                t.progress = 0.0;
                                if t.attempts >= MAX_TASK_ATTEMPTS {
                                    t.status = "failed".into();
                                    t.message = format!("节点 {} 失联，重试 {} 次后失败", w.name, t.attempts);
                                } else {
                                    t.status = "queued".into();
                                    t.message = format!("节点 {} 失联，重新排队", w.name);
                                }
                                t.updated_at = now;
                                changed = true;
                            }
                        }
                    } else {
                        changed = true;
                    }
                }
            }
            if changed {
                emit_view(&inner, &app3);
            }
        }
    });

    emit_view(&state.inner, &app);
    Ok(view_of(&state.inner))
}

#[tauri::command]
pub fn cluster_stop_master(app: AppHandle, state: State<'_, ClusterState>) -> ClusterView {
    if let Some(stop) = state.stop.lock().unwrap_or_else(|e| e.into_inner()).take() {
        stop.store(true, Ordering::Relaxed);
    }
    {
        let mut i = lock_inner(&state.inner);
        i.master_running = false;
    }
    emit_view(&state.inner, &app);
    view_of(&state.inner)
}

#[tauri::command]
pub fn cluster_add_task(
    app: AppHandle,
    state: State<'_, ClusterState>,
    path: String,
) -> Result<ClusterView, String> {
    let p = PathBuf::from(path.trim());
    if !p.is_file() {
        return Err(format!("找不到谱面文件：{}", p.display()));
    }
    let name = p
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("chart")
        .to_string();
    {
        let mut i = lock_inner(&state.inner);
        let now = now_ms();
        i.tasks.push(ClusterTask {
            id: format!("t-{}", rand_hex(10)),
            name,
            chart_path: p.display().to_string(),
            status: "queued".into(),
            worker_id: String::new(),
            worker_name: String::new(),
            progress: 0.0,
            output: String::new(),
            message: "排队等待分发".into(),
            attempts: 0,
            created_at: now,
            updated_at: now,
        });
    }
    emit_view(&state.inner, &app);
    Ok(view_of(&state.inner))
}

#[tauri::command]
pub fn cluster_remove_task(app: AppHandle, state: State<'_, ClusterState>, id: String) -> ClusterView {
    {
        let mut i = lock_inner(&state.inner);
        i.tasks.retain(|t| t.id != id);
        for w in i.workers.values_mut() {
            if w.task_id == id {
                w.task_id.clear();
                w.progress = 0.0;
            }
        }
    }
    emit_view(&state.inner, &app);
    view_of(&state.inner)
}

#[tauri::command]
pub fn cluster_clear_tasks(app: AppHandle, state: State<'_, ClusterState>) -> ClusterView {
    {
        let mut i = lock_inner(&state.inner);
        i.tasks.clear();
        for w in i.workers.values_mut() {
            w.task_id.clear();
            w.progress = 0.0;
        }
    }
    emit_view(&state.inner, &app);
    view_of(&state.inner)
}

#[tauri::command]
pub fn cluster_start_worker(
    app: AppHandle,
    state: State<'_, ClusterState>,
    master_url: String,
    name: String,
) -> Result<ClusterView, String> {
    let url = master_url.trim().trim_end_matches('/').to_string();
    if url.is_empty() {
        return Err("请先填写主节点地址（例如 http://192.168.1.10:1017）".into());
    }
    {
        let mut i = lock_inner(&state.inner);
        if i.worker_running {
            return Ok(view_of(&state.inner));
        }
        i.master_url = url.clone();
        if !name.trim().is_empty() {
            i.worker_name = name.trim().to_string();
        }
        i.worker_running = true;
        i.worker_task = None;
        i.worker_progress = 0.0;
        i.worker_message = "正在连接主节点…".into();
    }
    let stop = Arc::new(AtomicBool::new(false));
    *state.worker_stop.lock().unwrap_or_else(|e| e.into_inner()) = Some(stop.clone());
    let inner = state.inner.clone();
    let app2 = app.clone();
    let wid = {
        let i = lock_inner(&state.inner);
        i.worker_id.clone()
    };
    let wname = {
        let i = lock_inner(&state.inner);
        i.worker_name.clone()
    };
    thread::spawn(move || {
        worker_loop(inner.clone(), app2.clone(), stop, url, wname, wid);
        {
            let mut i = lock_inner(&inner);
            i.worker_running = false;
            i.worker_task = None;
            i.worker_progress = 0.0;
            i.worker_message = "已停止".into();
        }
        emit_view(&inner, &app2);
    });
    emit_view(&state.inner, &app);
    Ok(view_of(&state.inner))
}

#[tauri::command]
pub fn cluster_stop_worker(app: AppHandle, state: State<'_, ClusterState>) -> ClusterView {
    if let Some(stop) = state.worker_stop.lock().unwrap_or_else(|e| e.into_inner()).take() {
        stop.store(true, Ordering::Relaxed);
    }
    {
        let mut i = lock_inner(&state.inner);
        i.worker_running = false;
        i.worker_task = None;
        i.worker_message = "正在停止…".into();
    }
    emit_view(&state.inner, &app);
    view_of(&state.inner)
}

// ───────────────────────────── HTTP 服务端（主节点） ─────────────────────────────

fn read_line(stream: &mut TcpStream) -> Result<String> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                if byte[0] == b'\n' {
                    break;
                }
                if byte[0] != b'\r' {
                    buf.push(byte[0]);
                }
                if buf.len() > 16 * 1024 {
                    bail!("请求头过长");
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(String::from_utf8_lossy(&buf).to_string())
}

fn read_request(stream: &mut TcpStream) -> Result<(String, String, String, HashMap<String, String>)> {
    let first = read_line(stream)?;
    if first.is_empty() {
        bail!("空请求");
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    let mut headers = HashMap::new();
    loop {
        let line = read_line(stream)?;
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    Ok((method, path, query, headers))
}

fn read_body_vec(stream: &mut TcpStream, headers: &HashMap<String, String>, max: u64) -> Result<Vec<u8>> {
    if let Some(len) = headers.get("content-length").and_then(|v| v.parse::<u64>().ok()) {
        if len > max {
            bail!("请求体过大");
        }
        let mut buf = vec![0u8; len as usize];
        stream.read_exact(&mut buf)?;
        return Ok(buf);
    }
    if headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false)
    {
        let mut out = Vec::new();
        loop {
            let line = read_line(stream)?;
            let size_str = line.split(';').next().unwrap_or("").trim();
            let size = u64::from_str_radix(size_str, 16).with_context(|| format!("无效 chunk 长度：{line}"))?;
            if size == 0 {
                let _ = read_line(stream);
                break;
            }
            if size > max.saturating_sub(out.len() as u64) {
                bail!("请求体过大");
            }
            let mut chunk = vec![0u8; size as usize];
            stream.read_exact(&mut chunk)?;
            out.extend_from_slice(&chunk);
            let _ = read_line(stream);
        }
        return Ok(out);
    }
    Ok(Vec::new())
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn write_json(stream: &mut TcpStream, status: u16, value: &Value) -> Result<()> {
    let body = serde_json::to_vec(value)?;
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "OK",
    };
    write_response(stream, status, reason, "application/json", &body)
}

fn query_get(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(k) == key {
            return Some(percent_decode(v));
        }
    }
    None
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn safe_file_name(raw: &str) -> String {
    let name = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .trim()
        .trim_matches('.');
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    if cleaned.is_empty() {
        "chart.pez".into()
    } else {
        cleaned
    }
}

fn handle_conn(mut stream: TcpStream, inner: Arc<Mutex<Inner>>, app: AppHandle) -> Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));    let (method, path, query, headers) = read_request(&mut stream)?;

    // 上传成片走流式写文件，不能先读进内存。
    if method == "POST" && path == "/api/cluster/result" {
        return handle_result(&mut stream, &headers, &query, inner, app);
    }

    if method == "POST" && path == "/api/cluster/register" {
        let body = read_body_vec(&mut stream, &headers, 64 * 1024)?;
        let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if id.is_empty() {
            return write_json(&mut stream, 400, &json!({"error": "缺少 id"}));
        }
        let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("worker").to_string();
        let platform = v.get("platform").and_then(|x| x.as_str()).unwrap_or("").to_string();
        {
            let mut i = lock_inner(&inner);
            let entry = i.workers.entry(id.clone()).or_insert(WorkerState {
                id: id.clone(),
                name: name.clone(),
                platform: platform.clone(),
                last_seen: 0,
                task_id: String::new(),
                progress: 0.0,
            });
            entry.name = name;
            entry.platform = platform;
            entry.last_seen = now_ms();
        }
        let master = lock_inner(&inner).config.name.clone();
        emit_view(&inner, &app);
        return write_json(&mut stream, 200, &json!({"ok": true, "master": master}));
    }

    if method == "POST" && path == "/api/cluster/heartbeat" {
        let body = read_body_vec(&mut stream, &headers, 64 * 1024)?;
        let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let task_id = v.get("taskId").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let progress = v.get("progress").and_then(|x| x.as_f64()).unwrap_or(0.0);
        {
            let mut i = lock_inner(&inner);
            let now = now_ms();
            if let Some(w) = i.workers.get_mut(&id) {
                w.last_seen = now;
            }
            // 只接受任务当前归属者、且仍处于 assigned/rendering 的进度上报，
            // 防止旧节点或已重排的任务被迟到的 heartbeat 改写。
            if !task_id.is_empty() {
                let owned = i.tasks.iter().any(|t| {
                    t.id == task_id
                        && t.worker_id == id
                        && (t.status == "assigned" || t.status == "rendering")
                });
                if owned {
                    if let Some(w) = i.workers.get_mut(&id) {
                        w.task_id = task_id.clone();
                        w.progress = progress;
                    }
                    if let Some(t) = i.tasks.iter_mut().find(|t| t.id == task_id) {
                        if t.status == "assigned" {
                            t.status = "rendering".into();
                        }
                        t.progress = progress;
                        t.updated_at = now;
                    }
                }
            }
        }
        return write_json(&mut stream, 200, &json!({"ok": true}));
    }

    if method == "GET" && path == "/api/cluster/poll" {
        let wid = query_get(&query, "worker_id").unwrap_or_default();
        let registered = {
            let i = lock_inner(&inner);
            i.workers.contains_key(&wid)
        };
        if !registered {
            return write_json(&mut stream, 409, &json!({"error": "worker not registered"}));
        }
        let task = {
            let mut i = lock_inner(&inner);
            let now = now_ms();
            let mut picked: Option<ClusterTask> = None;
            let busy = i
                .workers
                .get(&wid)
                .map(|w| !w.task_id.is_empty())
                .unwrap_or(false);
            if let Some(w) = i.workers.get_mut(&wid) {
                w.last_seen = now;
            }
            if !busy {
                let queued_idx = i.tasks.iter().position(|t| t.status == "queued");
                if let Some(idx) = queued_idx {
                    let worker_name = i.workers.get(&wid).map(|w| w.name.clone()).unwrap_or_default();
                    let task_id = i.tasks[idx].id.clone();
                    {
                        let t = &mut i.tasks[idx];
                        t.status = "assigned".into();
                        t.worker_id = wid.clone();
                        t.worker_name = worker_name;
                        t.progress = 0.0;
                        t.message = "已分发给节点".into();
                        t.updated_at = now;
                        picked = Some(t.clone());
                    }
                    if let Some(w) = i.workers.get_mut(&wid) {
                        w.task_id = task_id;
                        w.progress = 0.0;
                    }
                }
            }
            picked
        };
        if task.is_some() {
            emit_view(&inner, &app);
        }
        let payload = match task {
            Some(t) => json!({
                "task": {
                    "id": t.id,
                    "name": t.name,
                    "chart": format!("/api/cluster/chart/{}", t.id),
                }
            }),
            None => json!({"task": null}),
        };
        return write_json(&mut stream, 200, &payload);
    }

    if method == "GET" && path.starts_with("/api/cluster/chart/") {
        let id = path.trim_start_matches("/api/cluster/chart/").to_string();
        let chart_path = {
            let i = lock_inner(&inner);
            i.tasks
                .iter()
                .find(|t| t.id == id)
                .map(|t| PathBuf::from(&t.chart_path))
        };
        let Some(chart_path) = chart_path else {
            return write_json(&mut stream, 404, &json!({"error": "任务不存在"}));
        };
        let mut file = match File::open(&chart_path) {
            Ok(f) => f,
            Err(e) => return write_json(&mut stream, 404, &json!({"error": format!("打开谱面失败：{e}")})),
        };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
        );
        // 谱面可能很大（含视频/多难度），手机端在 WiFi 上接收可能远超 30 秒；
        // 30 秒写超时会让拷贝中途失败，而错误被吞掉后客户端只会收到半截响应
        // （Android OkHttp 报 "unexpected end of stream"）。给传输单独放宽超时并记录失败。
        let _ = stream.set_write_timeout(Some(Duration::from_secs(600)));
        stream.write_all(head.as_bytes())?;
        match std::io::copy(&mut file, &mut stream) {
            Ok(n) if n != len => {
                tracing::warn!("[集群渲染] 谱面 {} 只发送了 {n}/{len} 字节", chart_path.display());
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!("[集群渲染] 发送谱面 {} 中断：{e}", chart_path.display());
            }
        }
        let _ = stream.flush();
        return Ok(());
    }

    if method == "POST" && path == "/api/cluster/fail" {
        let task_id = query_get(&query, "task_id").unwrap_or_default();
        let worker_id = query_get(&query, "worker_id").unwrap_or_default();
        let body = read_body_vec(&mut stream, &headers, 64 * 1024)?;
        let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let error = v.get("error").and_then(|x| x.as_str()).unwrap_or("渲染失败").to_string();
        {
            let mut i = lock_inner(&inner);
            let now = now_ms();
            let owned = i.tasks.iter().any(|t| {
                t.id == task_id
                    && t.worker_id == worker_id
                    && (t.status == "assigned" || t.status == "rendering")
            });
            if !owned {
                return write_json(&mut stream, 409, &json!({"error": "task not owned by worker"}));
            }
            if let Some(w) = i.workers.get_mut(&worker_id) {
                w.task_id.clear();
                w.progress = 0.0;
                w.last_seen = now;
            }
            if let Some(t) = i.tasks.iter_mut().find(|t| t.id == task_id) {
                t.attempts += 1;
                t.worker_id.clear();
                t.worker_name.clear();
                t.progress = 0.0;
                t.updated_at = now;
                if t.attempts >= MAX_TASK_ATTEMPTS {
                    t.status = "failed".into();
                    t.message = error;
                } else {
                    t.status = "queued".into();
                    t.message = format!("{error}（重新排队，第 {} 次）", t.attempts);
                }
            }
        }
        emit_view(&inner, &app);
        return write_json(&mut stream, 200, &json!({"ok": true}));
    }

    if method == "GET" && path == "/api/cluster/info" {
        let i = lock_inner(&inner);
        let queued = i.tasks.iter().filter(|t| t.status == "queued").count();
        let done = i.tasks.iter().filter(|t| t.status == "done").count();
        return write_json(
            &mut stream,
            200,
            &json!({"name": i.config.name, "workers": i.workers.len(), "queued": queued, "done": done}),
        );
    }

    write_json(&mut stream, 404, &json!({"error": "not found"}))
}

fn handle_result(
    stream: &mut TcpStream,
    headers: &HashMap<String, String>,
    query: &str,
    inner: Arc<Mutex<Inner>>,
    app: AppHandle,
) -> Result<()> {
    // 成片可能有几十上百 MB，手机在 WiFi 上边读相册边上传可能很慢：放宽读超时，避免
    // 读请求体超时后连接被直接关闭、客户端只看到 "unexpected end of stream"。
    let _ = stream.set_read_timeout(Some(Duration::from_secs(600)));
    let task_id = query_get(query, "task_id").unwrap_or_default();
    let worker_id = query_get(query, "worker_id").unwrap_or_default();
    let (chart_name, out_dir) = {
        let i = lock_inner(&inner);
        // 只接受任务当前归属者、且仍处于 assigned/rendering 的结果，
        // 防止旧节点迟到上传覆盖已重排给其他节点的任务。
        let owned = i.tasks.iter().any(|t| {
            t.id == task_id
                && t.worker_id == worker_id
                && (t.status == "assigned" || t.status == "rendering")
        });
        if !owned {
            return write_json(stream, 409, &json!({"error": "task not owned by worker"}));
        }
        let Some(t) = i.tasks.iter().find(|t| t.id == task_id) else {
            return write_json(stream, 404, &json!({"error": "任务不存在"}));
        };
        (t.name.clone(), resolve_output_dir(&i.config))
    };
    if let Err(e) = fs::create_dir_all(&out_dir) {
        return write_json(stream, 500, &json!({"error": format!("创建输出目录失败：{e}")}));
    }
    let stem = Path::new(&chart_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output")
        .to_string();
    let mut out_path = out_dir.join(format!("{}.mp4", safe_file_name(&stem)));
    let mut n = 2;
    while out_path.exists() {
        out_path = out_dir.join(format!("{}_{}.mp4", safe_file_name(&stem), n));
        n += 1;
    }
    let mut file = match File::create(&out_path) {
        Ok(f) => f,
        Err(e) => return write_json(stream, 500, &json!({"error": format!("创建成片文件失败：{e}")})),
    };

    // 流式接收成片（Content-Length 或 chunked）；任何截断 / 非法长度 / 超限都拒绝并删文件。
    let received = receive_result_body(stream, headers, &mut file);
    let _ = file.flush();
    drop(file);

    let written = match received {
        Ok(n) if n > 0 && n <= MAX_RESULT_BYTES => n,
        Ok(0) => {
            let _ = fs::remove_file(&out_path);
            return write_json(stream, 400, &json!({"error": "成片为空"}));
        }
        Ok(_) => {
            let _ = fs::remove_file(&out_path);
            return write_json(stream, 413, &json!({"error": "成片超过大小上限"}));
        }
        Err(e) => {
            let _ = fs::remove_file(&out_path);
            return write_json(stream, 400, &json!({"error": format!("成片接收不完整：{e:#}")}));
        }
    };

    {
        let mut i = lock_inner(&inner);
        let now = now_ms();
        if let Some(w) = i.workers.get_mut(&worker_id) {
            w.task_id.clear();
            w.progress = 0.0;
            w.last_seen = now;
        }
        if let Some(t) = i.tasks.iter_mut().find(|t| t.id == task_id) {
            t.status = "done".into();
            t.progress = 100.0;
            t.output = out_path.display().to_string();
            t.message = format!("渲染完成（{}）", out_path.file_name().and_then(|s| s.to_str()).unwrap_or(""));
            t.updated_at = now;
        }
    }
    emit_view(&inner, &app);
    tracing::info!("[集群渲染] 收到成片 {task_id} -> {}", out_path.display());
    write_json(stream, 200, &json!({"ok": true, "output": out_path.display().to_string()}))
}

/// 完整接收上传正文；提前 EOF、非法 chunk 长度、缺少 chunked 终止块或超限一律返回 Err。
fn receive_result_body(
    stream: &mut TcpStream,
    headers: &HashMap<String, String>,
    file: &mut File,
) -> Result<u64> {
    let mut buf = [0u8; 64 * 1024];
    if let Some(len) = headers.get("content-length").and_then(|v| v.parse::<u64>().ok()) {
        if len > MAX_RESULT_BYTES {
            bail!("成片超过大小上限");
        }
        let mut remaining = len;
        while remaining > 0 {
            let want = remaining.min(buf.len() as u64) as usize;
            let n = stream.read(&mut buf[..want])?;
            if n == 0 {
                bail!("Content-Length 未收完（还差 {} 字节）", remaining);
            }
            file.write_all(&buf[..n])?;
            remaining -= n as u64;
        }
        return Ok(len);
    }
    if headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false)
    {
        let mut total = 0u64;
        loop {
            let line = read_line(stream)?;
            let size_str = line.split(';').next().unwrap_or("").trim();
            let size = u64::from_str_radix(size_str, 16).with_context(|| format!("非法 chunk 长度：{line}"))?;
            if size == 0 {
                // 必须读到合法的 0 终止块（忽略其后的 trailer 空行）。
                let _ = read_line(stream);
                return Ok(total);
            }
            if total.saturating_add(size) > MAX_RESULT_BYTES {
                bail!("成片超过大小上限");
            }
            let mut remaining = size;
            while remaining > 0 {
                let want = remaining.min(buf.len() as u64) as usize;
                let n = stream.read(&mut buf[..want])?;
                if n == 0 {
                    bail!("chunk 未收完（还差 {} 字节）", remaining);
                }
                file.write_all(&buf[..n])?;
                remaining -= n as u64;
                total += n as u64;
            }
            let _ = read_line(stream);
        }
    }
    bail!("缺少 Content-Length 或 Transfer-Encoding: chunked")
}

// ───────────────────────────── HTTP 客户端（工作节点） ─────────────────────────────

fn parse_master_url(raw: &str) -> Result<(String, u16)> {
    let mut s = raw.trim().to_string();
    if s.starts_with("https://") {
        bail!("集群渲染仅支持 http:// 明文地址，不支持 https://");
    }
    if let Some(rest) = s.strip_prefix("http://") {
        s = rest.to_string();
    }
    let s = s.trim_end_matches('/');
    if s.is_empty() {
        bail!("主节点地址为空");
    }
    if let Some(rest) = s.strip_prefix('[') {
        // IPv6：[fe80::1]:1017 或 [fe80::1]
        if let Some((host, port)) = rest.split_once("]:") {
            if host.is_empty() {
                bail!("IPv6 地址为空");
            }
            return Ok((host.to_string(), port.parse().unwrap_or(DEFAULT_PORT)));
        }
        if let Some(host) = rest.strip_suffix(']') {
            if host.is_empty() {
                bail!("IPv6 地址为空");
            }
            return Ok((host.to_string(), DEFAULT_PORT));
        }
        bail!("IPv6 地址缺少右括号 ]");
    }
    match s.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && !host.contains(':') => {
            Ok((host.to_string(), port.parse().unwrap_or(DEFAULT_PORT)))
        }
        _ => Ok((s.to_string(), DEFAULT_PORT)),
    }
}

/// HTTP Host 头：IPv6 字面量需要加方括号。
fn host_header(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn http_connect(host: &str, port: u16) -> Result<TcpStream> {
    let stream = TcpStream::connect((host, port)).with_context(|| format!("连接主节点 {host}:{port} 失败"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(120)));
    Ok(stream)
}

fn read_response_body(stream: &mut TcpStream, headers: &HashMap<String, String>) -> Result<Vec<u8>> {
    if let Some(len) = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()) {
        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf)?;
        return Ok(buf);
    }
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf)?;
    Ok(buf)
}

fn read_response_head(stream: &mut TcpStream) -> Result<(u16, HashMap<String, String>)> {
    let first = read_line(stream)?;
    let status = first
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let mut headers = HashMap::new();
    loop {
        let line = read_line(stream)?;
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    Ok((status, headers))
}

fn http_get_json(host: &str, port: u16, path: &str) -> Result<Value> {
    let mut stream = http_connect(host, port)?;
    let hh = host_header(host, port);
    let req = format!("GET {path} HTTP/1.1\r\nHost: {hh}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes())?;
    stream.flush()?;
    let (status, headers) = read_response_head(&mut stream)?;
    let body = read_response_body(&mut stream, &headers)?;
    if status != 200 {
        bail!("HTTP {status}: {}", String::from_utf8_lossy(&body));
    }
    Ok(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn http_post_json(host: &str, port: u16, path: &str, value: &Value) -> Result<Value> {
    let body = serde_json::to_vec(value)?;
    let mut stream = http_connect(host, port)?;
    let hh = host_header(host, port);
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {hh}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(req.as_bytes())?;
    stream.write_all(&body)?;
    stream.flush()?;
    let (status, headers) = read_response_head(&mut stream)?;
    let resp = read_response_body(&mut stream, &headers)?;
    if status != 200 {
        bail!("HTTP {status}: {}", String::from_utf8_lossy(&resp));
    }
    Ok(serde_json::from_slice(&resp).unwrap_or(Value::Null))
}

fn http_download(host: &str, port: u16, path: &str, dest: &Path, worker_id: &str, task_id: &str) -> Result<u64> {
    let mut stream = http_connect(host, port)?;
    // 谱面传输期间也要续心跳：大谱面在慢网络上可能超过 30 秒，主节点会误判节点失联并重排任务。
    let _ = stream.set_read_timeout(Some(Duration::from_secs(600)));
    let hh = host_header(host, port);
    let req = format!("GET {path} HTTP/1.1\r\nHost: {hh}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes())?;
    stream.flush()?;
    let (status, headers) = read_response_head(&mut stream)?;
    if status != 200 {
        let body = read_response_body(&mut stream, &headers)?;
        bail!("HTTP {status}: {}", String::from_utf8_lossy(&body));
    }
    let expected = headers.get("content-length").and_then(|v| v.parse::<u64>().ok());
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut file = File::create(dest)?;
    let mut total = 0u64;
    let mut buf = [0u8; 64 * 1024];
    let mut last_beat = Instant::now();
    loop {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_CHART_BYTES {
            bail!("谱面超过大小上限");
        }
        file.write_all(&buf[..n])?;
        if last_beat.elapsed() >= Duration::from_secs(4) {
            last_beat = Instant::now();
            let _ = http_post_json(
                host,
                port,
                "/api/cluster/heartbeat",
                &json!({"id": worker_id, "taskId": task_id, "progress": 0.0}),
            );
        }
    }
    file.flush()?;
    if let Some(expected) = expected {
        if total != expected {
            let _ = fs::remove_file(dest);
            bail!("谱面下载不完整：{total}/{expected} 字节");
        }
    }
    Ok(total)
}

fn http_upload(host: &str, port: u16, path: &str, file: &Path, worker_id: &str, task_id: &str) -> Result<Value> {
    let mut f = File::open(file)?;
    let len = f.metadata()?.len();
    let mut stream = http_connect(host, port)?;
    let hh = host_header(host, port);
    // 成片可能很大：上传期间继续发心跳，避免主节点按 30 秒心跳超时把节点踢掉、把任务重排。
    let beat_stop = Arc::new(AtomicBool::new(false));
    let beat_stop2 = beat_stop.clone();
    let (bh, bw, bt) = (host.to_string(), worker_id.to_string(), task_id.to_string());
    let beat = thread::spawn(move || {
        while !beat_stop2.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_secs(4));
            if beat_stop2.load(Ordering::Relaxed) {
                break;
            }
            let _ = http_post_json(
                &bh,
                port,
                "/api/cluster/heartbeat",
                &json!({"id": &bw, "taskId": &bt, "progress": 100.0}),
            );
        }
    });
    let result = (|| -> Result<Value> {
        let req = format!(
            "POST {path} HTTP/1.1\r\nHost: {hh}\r\nContent-Type: application/octet-stream\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes())?;
        std::io::copy(&mut f, &mut stream)?;
        stream.flush()?;
        let (status, headers) = read_response_head(&mut stream)?;
        let resp = read_response_body(&mut stream, &headers)?;
        if status != 200 {
            bail!("HTTP {status}: {}", String::from_utf8_lossy(&resp));
        }
        Ok(serde_json::from_slice(&resp).unwrap_or(Value::Null))
    })();
    beat_stop.store(true, Ordering::Relaxed);
    let _ = beat.join();
    result
}

// ───────────────────────────── 工作节点主循环 ─────────────────────────────

fn worker_loop(
    inner: Arc<Mutex<Inner>>,
    app: AppHandle,
    stop: Arc<AtomicBool>,
    master_url: String,
    name: String,
    worker_id: String,
) {
    let (host, port) = match parse_master_url(&master_url) {
        Ok(v) => v,
        Err(e) => {
            let mut i = lock_inner(&inner);
            i.worker_message = format!("主节点地址无效：{e:#}");
            emit_view(&inner, &app);
            return;
        }
    };
    let mut registered = false;
    let mut last_beat = Instant::now() - Duration::from_secs(10);

    while !stop.load(Ordering::Relaxed) {
        if !registered {
            match http_post_json(
                &host,
                port,
                "/api/cluster/register",
                &json!({"id": &worker_id, "name": &name, "platform": std::env::consts::OS}),
            ) {
                Ok(v) => {
                    registered = true;
                    let master = v.get("master").and_then(|x| x.as_str()).unwrap_or("主节点");
                    {
                        let mut i = lock_inner(&inner);
                        i.worker_message = format!("已连接主节点：{master}");
                    }
                    emit_view(&inner, &app);
                }
                Err(e) => {
                    {
                        let mut i = lock_inner(&inner);
                        i.worker_message = format!("连接主节点失败：{e:#}");
                    }
                    emit_view(&inner, &app);
                    sleep_stop(&stop, Duration::from_secs(3));
                    continue;
                }
            }
        }

        // 轮询任务
        let polled = match http_get_json(&host, port, &format!("/api/cluster/poll?worker_id={worker_id}")) {
            Ok(v) => v,
            Err(e) => {
                registered = false;
                {
                    let mut i = lock_inner(&inner);
                    i.worker_message = format!("与主节点通信失败：{e:#}");
                }
                emit_view(&inner, &app);
                sleep_stop(&stop, Duration::from_secs(3));
                continue;
            }
        };

        let task = polled.get("task").filter(|t| !t.is_null()).cloned();
        if let Some(t) = task {
            let task_id = t.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let task_name = t.get("name").and_then(|x| x.as_str()).unwrap_or("chart").to_string();
            let chart_url = t.get("chart").and_then(|x| x.as_str()).unwrap_or("").to_string();
            {
                let mut i = lock_inner(&inner);
                i.worker_task = Some(ClusterTask {
                    id: task_id.clone(),
                    name: task_name.clone(),
                    chart_path: String::new(),
                    status: "rendering".into(),
                    worker_id: worker_id.clone(),
                    worker_name: name.clone(),
                    progress: 0.0,
                    output: String::new(),
                    message: "正在下载谱面…".into(),
                    attempts: 0,
                    created_at: now_ms(),
                    updated_at: now_ms(),
                });
                i.worker_progress = 0.0;
                i.worker_message = format!("正在处理：{task_name}");
            }
            emit_view(&inner, &app);

            match process_task(&inner, &app, &stop, &host, port, &worker_id, &task_id, &task_name, &chart_url) {
                Ok(()) => {
                    {
                        let mut i = lock_inner(&inner);
                        i.worker_task = None;
                        i.worker_progress = 0.0;
                        i.worker_message = format!("已完成：{task_name}");
                    }
                    emit_view(&inner, &app);
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    if stop.load(Ordering::Relaxed) {
                        // 用户主动停止节点：任务并未真正失败，不上报 /fail，避免主节点扣重试次数。
                        tracing::info!("[集群渲染] 工作节点已停止，跳过任务 {task_name} 的失败上报");
                        {
                            let mut i = lock_inner(&inner);
                            i.worker_task = None;
                            i.worker_progress = 0.0;
                            i.worker_message = "已停止".into();
                        }
                        emit_view(&inner, &app);
                        break;
                    }
                    tracing::warn!("[集群渲染] 任务 {task_name} 失败：{msg}");
                    let _ = http_post_json(
                        &host,
                        port,
                        &format!("/api/cluster/fail?task_id={task_id}&worker_id={worker_id}"),
                        &json!({"error": msg}),
                    );
                    {
                        let mut i = lock_inner(&inner);
                        i.worker_task = None;
                        i.worker_progress = 0.0;
                        i.worker_message = format!("失败：{msg}");
                    }
                    emit_view(&inner, &app);
                }
            }
            last_beat = Instant::now();
            continue;
        }

        // 空闲：定期心跳
        if last_beat.elapsed() >= Duration::from_secs(2) {
            let _ = http_post_json(
                &host,
                port,
                "/api/cluster/heartbeat",
                &json!({"id": &worker_id, "taskId": "", "progress": 0.0}),
            );
            last_beat = Instant::now();
        }
        sleep_stop(&stop, Duration::from_millis(800));
    }
}

fn sleep_stop(stop: &Arc<AtomicBool>, dur: Duration) {
    let start = Instant::now();
    while !stop.load(Ordering::Relaxed) && start.elapsed() < dur {
        thread::sleep(Duration::from_millis(100));
    }
}

fn process_task(
    inner: &Arc<Mutex<Inner>>,
    app: &AppHandle,
    stop: &Arc<AtomicBool>,
    host: &str,
    port: u16,
    worker_id: &str,
    task_id: &str,
    task_name: &str,
    chart_url: &str,
) -> Result<()> {
    let work_dir = std::env::temp_dir().join("dpr-cluster").join(task_id);
    let _ = fs::create_dir_all(&work_dir);
    let chart_path = work_dir.join(safe_file_name(task_name));
    http_download(host, port, chart_url, &chart_path, worker_id, task_id).context("下载谱面失败")?;

    {
        let mut i = lock_inner(inner);
        if let Some(t) = i.worker_task.as_mut() {
            t.message = "正在渲染…".into();
        }
        i.worker_message = format!("正在渲染：{task_name}");
    }
    emit_view(inner, app);

    // 渲染配置：与网上渲染一致，优先程序目录下的 config.toml，其次默认配置。
    let cfg_json = {
        let parsed = crate::common::bundled_resource("config.toml")
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|text| toml::from_str::<RenderConfig>(&text).ok());
        match parsed {
            Some(c) => serde_json::to_string(&c).unwrap_or_else(|_| "{}".into()),
            None => serde_json::to_string(&RenderConfig::default()).unwrap_or_else(|_| "{}".into()),
        }
    };
    let out_dir = work_dir.join("out");
    let _ = fs::create_dir_all(&out_dir);

    let exe = std::env::current_exe().context("找不到程序路径")?;
    let mut cmd = Command::new(&exe);
    cmd.arg("--render")
        .arg("--input")
        .arg(&chart_path)
        .arg("--output")
        .arg(&out_dir)
        .arg("--config")
        .arg(&cfg_json)
        .arg("--json")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().context("启动渲染进程失败")?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_handle = thread::spawn(move || {
        let mut lines = Vec::new();
        if let Some(s) = stdout {
            for line in BufReader::new(s).lines().map_while(|l| l.ok()) {
                lines.push(line);
            }
        }
        lines
    });
    let progress = Arc::new(Mutex::new(0.0f64));
    let progress_err = progress.clone();
    let err_handle = thread::spawn(move || {
        let mut text = String::new();
        if let Some(s) = stderr {
            for line in BufReader::new(s).lines().map_while(|l| l.ok()) {
                if let Some(p) = parse_progress_line(&line) {
                    if let Ok(mut g) = progress_err.lock() {
                        *g = p;
                    }
                }
                text.push_str(&line);
                text.push('\n');
            }
        }
        text
    });

    let wait_start = Instant::now();
    let mut last_progress_push = Instant::now() - Duration::from_secs(5);
    let mut last_pct = 0.0f64;
    let mut exit_status = None;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                exit_status = Some(s);
                break;
            }
            Ok(None) => {}
            Err(e) => bail!("等待渲染进程失败：{e}"),
        }
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("已停止");
        }
        if wait_start.elapsed() > Duration::from_secs(RENDER_TIMEOUT_SECS) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("渲染超时");
        }
        // 从 stderr 的进度行（`[渲染] 42%（123/456 帧…）`）取百分比上报
        if last_progress_push.elapsed() >= Duration::from_secs(2) {
            let pct = progress.lock().map(|g| *g).unwrap_or(0.0);
            if (pct - last_pct).abs() >= 0.5 {
                last_pct = pct;
                {
                    let mut i = lock_inner(inner);
                    i.worker_progress = pct;
                    if let Some(t) = i.worker_task.as_mut() {
                        t.progress = pct;
                    }
                }
                emit_view(inner, app);
            }
            let _ = http_post_json(
                host,
                port,
                "/api/cluster/heartbeat",
                &json!({"id": worker_id, "taskId": task_id, "progress": last_pct}),
            );
            last_progress_push = Instant::now();
        }
        thread::sleep(Duration::from_millis(200));
    }
    let out_lines = out_handle.join().unwrap_or_default();
    let err_text = err_handle.join().unwrap_or_default();
    let status = exit_status.ok_or_else(|| anyhow!("渲染进程没有退出状态"))?;

    let mut output = String::new();
    let mut ok = false;
    let mut err_msg = String::new();
    for line in out_lines.iter().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            output = v.get("output").and_then(|x| x.as_str()).unwrap_or("").to_string();
            ok = v.get("ok").and_then(|x| x.as_bool()) == Some(true);
            if let Some(e) = v.get("error").and_then(|x| x.as_str()) {
                err_msg = e.to_string();
            }
            break;
        }
    }
    if !status.success() || !ok || output.is_empty() {
        let reason = if !err_msg.is_empty() {
            err_msg
        } else {
            let tail: Vec<&str> = err_text.lines().rev().take(3).collect();
            let tail = tail.into_iter().rev().collect::<Vec<_>>().join(" / ");
            if tail.is_empty() {
                format!("渲染失败（退出码 {:?}）", status.code())
            } else {
                format!("渲染失败：{tail}")
            }
        };
        bail!("{reason}");
    }

    {
        let mut i = lock_inner(inner);
        i.worker_progress = 100.0;
        if let Some(t) = i.worker_task.as_mut() {
            t.progress = 100.0;
            t.message = "正在上传成片…".into();
        }
        i.worker_message = format!("正在上传成片：{task_name}");
    }
    emit_view(inner, app);

    let out_path = PathBuf::from(&output);
    let _ = http_post_json(
        host,
        port,
        "/api/cluster/heartbeat",
        &json!({"id": worker_id, "taskId": task_id, "progress": 100.0}),
    );
    http_upload(
        host,
        port,
        &format!("/api/cluster/result?task_id={task_id}&worker_id={worker_id}"),
        &out_path,
        worker_id,
        task_id,
    )
    .context("上传成片失败")?;

    let _ = fs::remove_dir_all(&work_dir);
    Ok(())
}

/// 解析渲染子进程的进度行：`[渲染] 42%（123/456 帧，已用 1.2s，剩余约 3s）` → `Some(42.0)`。
fn parse_progress_line(line: &str) -> Option<f64> {
    if !line.contains("[渲染]") {
        return None;
    }
    let idx = line.find('%')?;
    let head = &line[..idx];
    let num: String = head
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    num.parse::<f64>().ok().map(|p| p.clamp(0.0, 100.0))
}
