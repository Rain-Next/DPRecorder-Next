// SPDX-License-Identifier: Apache-2.0
//
// 本模块实现 LocalSend 的文件传输协议（https://github.com/localsend/localsend ，Apache-2.0），
// 协议格式参照 LocalSend v2 文档与协议行为独立实现，未拷贝其源码。
// 版权声明：LocalSend — Copyright 2022-2026 Tien Nam Do；许可原文见 LICENSES/Apache-2.0.txt。

//! 网上渲染：用 LocalSend 的文件传输协议在局域网里接收谱面，自动调用桌面渲染器渲染成片，
//! 再把成片通过同一协议回传给发送设备。
//!
//! 本模块只用标准库实现 HTTP 服务端与组播发现，不引入额外依赖：
//! - HTTP 服务端监听 `0.0.0.0:<port>`（默认 1016，避开 LocalSend 默认 53317），实现 LocalSend v2 协议：
//!   `POST /api/localsend/v2/register`、`POST /api/localsend/v2/prepare-upload`、
//!   `POST /api/localsend/v2/upload`、`POST /api/localsend/v2/cancel`、`GET /api/localsend/v2/info`；
//! - UDP 组播 224.0.0.167:53317 监听 LocalSend 的 announce 并回 register，让对方发现本机；
//! - 收到的谱面文件交给 `DPRecorder-Next --render` 子进程渲染（与 CLI 同一条链路），
//!   渲染完成后用 reqwest 流式上传，按 LocalSend 协议回传给发送设备的服务端。

use crate::render::RenderConfig;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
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

const EVENT: &str = "netrender://update";
const CHART_EXTS: &[&str] = &[".pez", ".zip", ".json", ".pec"];
const MULTICAST_ADDR: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
/// HTTP 服务默认端口（避开 LocalSend 默认 53317，可与本机运行的 LocalSend 共存）。
const DEFAULT_PORT: u16 = 1016;
/// LocalSend 组播/SDP 发现固定使用的端口：发现报文仍监听它，回 register 时通告我们自己的 [DEFAULT_PORT]。
const MULTICAST_PORT: u16 = 53317;
/// 单次 prepare-upload 允许的最大文件数。
const MAX_FILES_PER_UPLOAD: usize = 64;
/// 单文件大小上限（2 GB）。
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// 同时处理的 HTTP 连接上限（防止狂连耗光线程/内存）。
const MAX_CONNECTIONS: u64 = 64;
/// 当前正在处理的 HTTP 连接数。
static ACTIVE_CONNECTIONS: AtomicU64 = AtomicU64::new(0);
/// 同时排队 / 接收 / 渲染的任务数上限（防止局域网持续上传把队列堆爆）。
const MAX_ACTIVE_TASKS: usize = 8;
/// 单个渲染子进程的最长运行时间（秒），超时强制结束。
const RENDER_TIMEOUT_SECS: u64 = 10 * 60;
/// 链接分享的大文件上传 / 成片下载期间单次读写的空闲超时（秒）。
const SHARE_TRANSFER_TIMEOUT_SECS: u64 = 600;

/// 同一时刻只跑一个渲染子进程（DPRecorder-Next 的渲染引擎独占 GL 上下文 / 音频设备）。
static RENDER_LOCK: Mutex<()> = Mutex::new(());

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
pub struct NetRenderConfig {
    /// 在 LocalSend 列表里显示的名字。
    pub alias: String,
    /// LocalSend 默认端口。
    pub port: u16,
    /// 收到谱面后自动渲染。
    pub auto_render: bool,
    /// 渲染完成后把成片回传给发送设备。
    pub auto_send_back: bool,
    /// 成片输出目录；留空用设置里的默认输出目录。
    pub output_dir: String,
    /// 接收文件的落盘目录；留空用 `<程序目录>/netrender`。
    pub inbox_dir: String,
    /// 可选 PIN（4~6 位数字字符）；空串表示不校验。
    pub pin: String,
}

impl Default for NetRenderConfig {
    fn default() -> Self {
        let host = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "PC".into());
        Self {
            alias: format!("DPRecorder-Next@{host}"),
            port: DEFAULT_PORT,
            auto_render: false,
            auto_send_back: true,
            output_dir: String::new(),
            inbox_dir: String::new(),
            pin: String::new(),
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetTask {
    pub id: String,
    pub file_name: String,
    pub chart_path: String,
    pub device_alias: String,
    pub device_ip: String,
    /// receiving / received / queued / rendering / sending / done / failed / ignored
    pub status: String,
    pub progress: f64,
    pub message: String,
    pub output: String,
    pub size: u64,
    pub received: u64,
    pub sent_back: bool,
    pub send_back_message: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetRenderView {
    pub running: bool,
    pub config: NetRenderConfig,
    pub fingerprint: String,
    pub device_model: String,
    pub addresses: Vec<String>,
    pub port: u16,
    pub tasks: Vec<NetTask>,
    pub error: String,
    pub inbox_dir: String,
    pub resolved_output_dir: String,
    /// 链接分享的随机 token（`http://<ip>:<port>/s/<token>`）
    pub share_token: String,
    /// 可直接复制的分享链接列表
    pub share_urls: Vec<String>,
}

#[derive(Clone)]
struct Sender {
    ip: String,
    port: u16,
}

struct SessionFile {
    id: String,
    name: String,
    token: String,
    size: u64,
    path: PathBuf,
    done: bool,
    received: u64,
    task_id: String,
}

struct Session {
    peer_ip: String,
    sender_info: Value,
    files: HashMap<String, SessionFile>,
}

struct Inner {
    config: NetRenderConfig,
    fingerprint: String,
    running: bool,
    error: String,
    tasks: Vec<NetTask>,
    sessions: HashMap<String, Session>,
    senders: HashMap<String, Sender>,
    share_token: String,
}

pub struct NetRenderState {
    inner: Arc<Mutex<Inner>>,
    stop: Mutex<Option<Arc<AtomicBool>>>,
}

impl NetRenderState {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                config: NetRenderConfig::default(),
                fingerprint: rand_hex(32),
                running: false,
                error: String::new(),
                tasks: Vec::new(),
                sessions: HashMap::new(),
                senders: HashMap::new(),
                share_token: rand_hex(16),
            })),
            stop: Mutex::new(None),
        }
    }
}

impl Default for NetRenderState {
    fn default() -> Self {
        Self::new()
    }
}

// ───────────────────────────── 路径 / 设备信息 ─────────────────────────────

fn inbox_dir(config: &NetRenderConfig) -> PathBuf {
    let raw = config.inbox_dir.trim();
    if !raw.is_empty() {
        return PathBuf::from(raw);
    }
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::temp_dir());
    base.join("netrender")
}

fn resolve_output_dir(config: &NetRenderConfig) -> PathBuf {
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
    let mut out = Vec::new();
    // connect 一个 UDP 套接字到外网地址只用来问系统「默认出口网卡的 IP」，不会真的发包。
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                if !addr.ip().is_loopback() {
                    out.push(addr.ip().to_string());
                }
            }
        }
    }
    if out.is_empty() {
        out.push("127.0.0.1".into());
    }
    out
}

fn device_info(inner: &Arc<Mutex<Inner>>) -> Value {
    let i = lock_inner(inner);
    json!({
        "alias": i.config.alias,
        "version": "2.1",
        "deviceModel": "DPRecorder-Next",
        "deviceType": "desktop",
        "fingerprint": i.fingerprint,
        "port": i.config.port,
        "protocol": "http",
        "download": false,
    })
}

fn view_of(inner: &Arc<Mutex<Inner>>) -> NetRenderView {
    let (config, fingerprint, running, error, tasks, share_token) = {
        let i = lock_inner(inner);
        (
            i.config.clone(),
            i.fingerprint.clone(),
            i.running,
            i.error.clone(),
            i.tasks.clone(),
            i.share_token.clone(),
        )
    };
    let addresses = local_ips();
    let share_urls = addresses
        .iter()
        .map(|ip| format!("http://{ip}:{}/s/{share_token}/", config.port))
        .collect();
    NetRenderView {
        running,
        port: config.port,
        addresses,
        inbox_dir: inbox_dir(&config).to_string_lossy().to_string(),
        resolved_output_dir: resolve_output_dir(&config).to_string_lossy().to_string(),
        config,
        fingerprint,
        device_model: "DPRecorder-Next".into(),
        tasks,
        error,
        share_token,
        share_urls,
    }
}

fn emit_view(inner: &Arc<Mutex<Inner>>, app: &AppHandle) {
    let _ = app.emit(EVENT, view_of(inner));
}

// ───────────────────────────── Tauri 命令 ─────────────────────────────

#[tauri::command]
pub fn netrender_state(state: State<'_, NetRenderState>) -> NetRenderView {
    view_of(&state.inner)
}

/// 刷新分享链接的随机 token（旧链接立即失效）。
#[tauri::command]
pub fn netrender_share_regen(app: AppHandle, state: State<'_, NetRenderState>) -> NetRenderView {
    {
        let mut i = lock_inner(&state.inner);
        i.share_token = rand_hex(16);
    }
    emit_view(&state.inner, &app);
    view_of(&state.inner)
}

#[tauri::command]
pub fn netrender_start(app: AppHandle, state: State<'_, NetRenderState>) -> Result<NetRenderView, String> {
    if let Err(e) = start_server(state.inner(), app.clone()) {
        {
            let mut i = lock_inner(&state.inner);
            i.error = e.to_string();
        }
        emit_view(&state.inner, &app);
        return Err(e.to_string());
    }
    Ok(view_of(&state.inner))
}

#[tauri::command]
pub fn netrender_stop(app: AppHandle, state: State<'_, NetRenderState>) -> NetRenderView {
    stop_server(state.inner(), &app);
    view_of(&state.inner)
}

#[tauri::command]
pub fn netrender_set_config(
    app: AppHandle,
    state: State<'_, NetRenderState>,
    config: NetRenderConfig,
) -> NetRenderView {
    {
        let mut i = lock_inner(&state.inner);
        let mut cfg = config;
        if cfg.port == 0 {
            cfg.port = DEFAULT_PORT;
        }
        cfg.pin = cfg.pin.trim().to_string();
        cfg.alias = cfg.alias.trim().to_string();
        if cfg.alias.is_empty() {
            cfg.alias = NetRenderConfig::default().alias;
        }
        i.config = cfg;
    }
    emit_view(&state.inner, &app);
    view_of(&state.inner)
}

#[tauri::command]
pub fn netrender_clear_tasks(app: AppHandle, state: State<'_, NetRenderState>) -> NetRenderView {
    {
        let mut i = lock_inner(&state.inner);
        let keep: Vec<String> = i
            .tasks
            .iter()
            .filter(|t| t.status == "receiving" || t.status == "queued" || t.status == "rendering" || t.status == "sending")
            .map(|t| t.id.clone())
            .collect();
        i.tasks.retain(|t| keep.contains(&t.id));
        i.senders.retain(|k, _| keep.contains(k));
    }
    emit_view(&state.inner, &app);
    view_of(&state.inner)
}

#[tauri::command]
pub fn netrender_remove_task(app: AppHandle, state: State<'_, NetRenderState>, id: String) -> NetRenderView {
    {
        let mut i = lock_inner(&state.inner);
        i.tasks.retain(|t| t.id != id);
        i.senders.remove(&id);
    }
    emit_view(&state.inner, &app);
    view_of(&state.inner)
}

#[tauri::command]
pub fn netrender_render_task(app: AppHandle, state: State<'_, NetRenderState>, id: String) -> Result<NetRenderView, String> {
    let chart = {
        let i = lock_inner(&state.inner);
        let t = i.tasks.iter().find(|t| t.id == id).ok_or_else(|| "任务不存在".to_string())?;
        if t.chart_path.is_empty() {
            return Err("还没有收到完整的谱面文件".into());
        }
        if is_active_status(&t.status) {
            return Err("任务正在进行中".into());
        }
        PathBuf::from(&t.chart_path)
    };
    spawn_render(state.inner.clone(), app.clone(), id, chart);
    Ok(view_of(&state.inner))
}

#[tauri::command]
pub fn netrender_send_back_task(app: AppHandle, state: State<'_, NetRenderState>, id: String) -> NetRenderView {
    spawn_send_back(state.inner.clone(), app.clone(), id);
    view_of(&state.inner)
}

fn is_active_status(status: &str) -> bool {
    matches!(status, "receiving" | "queued" | "rendering" | "sending")
}

fn set_task_status(inner: &Arc<Mutex<Inner>>, id: &str, status: &str, progress: Option<f64>, message: Option<&str>) {
    let mut i = lock_inner(inner);
    if let Some(t) = i.tasks.iter_mut().find(|t| t.id == id) {
        t.status = status.to_string();
        if let Some(p) = progress {
            t.progress = p;
        }
        if let Some(m) = message {
            t.message = m.to_string();
        }
        t.updated_at = now_ms();
    }
}

// ───────────────────────────── 服务端 ─────────────────────────────

fn start_server(state: &NetRenderState, app: AppHandle) -> Result<()> {
    {
        let i = lock_inner(&state.inner);
        if i.running {
            return Ok(());
        }
    }
    let (port, alias) = {
        let i = lock_inner(&state.inner);
        (i.config.port, i.config.alias.clone())
    };
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .with_context(|| format!("无法监听端口 {port}（可能被 LocalSend 或其他程序占用）"))?;
    listener.set_nonblocking(true)?;

    let stop = Arc::new(AtomicBool::new(false));
    *state.stop.lock().unwrap_or_else(|e| e.into_inner()) = Some(stop.clone());
    {
        let mut i = lock_inner(&state.inner);
        i.running = true;
        i.error.clear();
    }
    tracing::info!("[网上渲染] 服务启动：{alias} http://0.0.0.0:{port}");

    let inner = state.inner.clone();
    let app2 = app.clone();
    let stop2 = stop.clone();
    thread::spawn(move || {
        while !stop2.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, peer)) => {
                    // Windows 上 accept 出来的 socket 会继承监听 socket 的非阻塞模式；
                    // 若不显式切回阻塞，上传到一半 read_exact 会立即返回 10035 (WSAEWOULDBLOCK)。
                    if let Err(e) = stream.set_nonblocking(false) {
                        tracing::warn!("[网上渲染] 连接 {} 切换阻塞模式失败：{e}", peer);
                        continue;
                    }
                    if ACTIVE_CONNECTIONS.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                        ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                        let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                        let _ = write_response(
                            &mut stream,
                            503,
                            "Service Unavailable",
                            "application/json",
                            b"{\"message\":\"too many connections\"}",
                        );
                        continue;
                    }
                    let inner = inner.clone();
                    let app = app2.clone();
                    let run = move || {
                        struct ConnGuard;
                        impl Drop for ConnGuard {
                            fn drop(&mut self) {
                                ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                            }
                        }
                        let _guard = ConnGuard;
                        if let Err(e) = handle_connection(stream, peer, inner.clone(), app.clone()) {
                            tracing::warn!("[网上渲染] 连接 {} 处理失败：{e:#}", peer);
                        }
                    };
                    if let Err(e) = thread::Builder::new().name("netrender-conn".into()).spawn(run) {
                        ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                        tracing::warn!("[网上渲染] 创建连接线程失败：{e}");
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
            i.running = false;
        }
        emit_view(&inner, &app2);
        tracing::info!("[网上渲染] 服务已停止");
    });

    let inner = state.inner.clone();
    let app3 = app.clone();
    let stop3 = stop.clone();
    // 发现端口固定 53317：LocalSend 只会往这个端口发 announce；我们回 register 时带的是自己的 HTTP 端口。
    thread::spawn(move || udp_loop(inner, app3, stop3, MULTICAST_PORT));
    emit_view(&state.inner, &app);
    Ok(())
}

fn stop_server(state: &NetRenderState, app: &AppHandle) {
    if let Some(stop) = state.stop.lock().unwrap_or_else(|e| e.into_inner()).take() {
        stop.store(true, Ordering::Relaxed);
    }
    {
        let mut i = lock_inner(&state.inner);
        i.running = false;
    }
    emit_view(&state.inner, app);
}

fn udp_loop(inner: Arc<Mutex<Inner>>, app: AppHandle, stop: Arc<AtomicBool>, port: u16) {
    let socket = match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("[网上渲染] UDP 组播端口 {port} 绑定失败（不影响手动 IP 连接）：{e}");
            return;
        }
    };
    let _ = socket.join_multicast_v4(&MULTICAST_ADDR, &Ipv4Addr::UNSPECIFIED);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(400)));
    let mut buf = [0u8; 8192];
    while !stop.load(Ordering::Relaxed) {
        match socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                if n == 0 {
                    continue;
                }
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let Ok(v) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let fp = v.get("fingerprint").and_then(|x| x.as_str()).unwrap_or("");
                {
                    let i = lock_inner(&inner);
                    if i.fingerprint == fp || !i.running {
                        continue;
                    }
                }
                if v.get("announcement").and_then(|x| x.as_bool()) == Some(true) {
                    let ip = from.ip().to_string();
                    let p = v.get("port").and_then(|x| x.as_u64()).unwrap_or(port as u64) as u16;
                    let info = device_info(&inner);
                    let body = serde_json::to_vec(&info).unwrap_or_default();
                    thread::spawn(move || {
                        let _ = http_post_json(&format!("{ip}:{p}"), "/api/localsend/v2/register", &body);
                    });
                }
            }
            Err(_) => {
                // 超时 / EAGAIN：继续轮询 stop 标志
            }
        }
    }
    let _ = app;
}

/// 组播回应用到的极简 HTTP POST（std TcpStream，不校验证书 / 仅明文 http）。
fn http_post_json(addr: &str, path: &str, body: &[u8]) -> Result<()> {
    let mut stream = TcpStream::connect(addr).with_context(|| format!("连接 {addr} 失败"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    let mut sink = [0u8; 1024];
    while let Ok(n) = stream.read(&mut sink) {
        if n == 0 {
            break;
        }
    }
    Ok(())
}

fn handle_connection(mut stream: TcpStream, peer: SocketAddr, inner: Arc<Mutex<Inner>>, app: AppHandle) -> Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let (method, target, headers) = read_headers(&mut stream)?;
    let (path, query) = match target.split_once('?') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (target.clone(), String::new()),
    };
    // 链接分享与 LocalSend 并存：先尝试分享路由，未命中再走 LocalSend v2。
    if handle_share(&mut stream, &method, &path, &query, &headers, &peer, &inner, &app)? {
        return Ok(());
    }
    match (method.as_str(), path.as_str()) {
        ("POST", "/api/localsend/v2/register") | ("POST", "/api/localsend/v1/register") => {
            let _ = read_body_vec(&mut stream, &headers, 4 * 1024 * 1024)?;
            respond_json(&mut stream, 200, &device_info(&inner))?;
        }
        ("GET", "/api/localsend/v2/info") | ("GET", "/api/localsend/v1/info") | ("GET", "/api/localsend/v2/register") => {
            respond_json(&mut stream, 200, &device_info(&inner))?;
        }
        ("POST", "/api/localsend/v2/prepare-upload") => {
            let body = match read_body_vec(&mut stream, &headers, 8 * 1024 * 1024) {
                Ok(b) => b,
                Err(e) => {
                    respond_json(&mut stream, 400, &json!({"message": format!("{e:#}")}))?;
                    return Ok(());
                }
            };
            let (status, value) = handle_prepare(&inner, &app, &peer, &query, &body);
            respond_json(&mut stream, status, &value)?;
        }
        ("POST", "/api/localsend/v2/upload") => {
            handle_upload(&mut stream, &headers, &inner, &app, &peer, &query)?;
        }
        ("POST", "/api/localsend/v2/cancel") => {
            let sid = query_get(&query, "sessionId").unwrap_or_default();
            let _ = read_body_vec(&mut stream, &headers, 1024 * 1024);
            cancel_session(&inner, &app, &sid);
            respond_json(&mut stream, 200, &json!({}))?;
        }
        _ => {
            respond_json(&mut stream, 404, &json!({"message": "Not Found"}))?;
        }
    }
    Ok(())
}

// ───────────────────────────── HTTP 解析 / 响应 ─────────────────────────────

fn read_headers(stream: &mut TcpStream) -> Result<(String, String, HashMap<String, String>)> {
    let mut buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    loop {
        let n = stream.read(&mut byte).context("读取请求头失败")?;
        if n == 0 {
            bail!("连接提前关闭");
        }
        buf.push(byte[0]);
        if buf.len() >= 4 && &buf[buf.len() - 4..] == b"\r\n\r\n" {
            break;
        }
        if buf.len() > 64 * 1024 {
            bail!("请求头过大");
        }
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    Ok((method, target, headers))
}

fn maybe_send_continue(stream: &mut TcpStream, headers: &HashMap<String, String>) {
    if headers
        .get("expect")
        .map(|v| v.to_ascii_lowercase().contains("100-continue"))
        .unwrap_or(false)
    {
        let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = stream.flush();
    }
}

fn is_chunked(headers: &HashMap<String, String>) -> bool {
    headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false)
}

fn content_length(headers: &HashMap<String, String>) -> Option<u64> {
    headers.get("content-length").and_then(|v| v.trim().parse::<u64>().ok())
}

fn read_line_crlf(stream: &mut TcpStream) -> Result<String> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let n = stream.read(&mut byte)?;
        if n == 0 {
            break;
        }
        if byte[0] == b'\n' {
            break;
        }
        if byte[0] != b'\r' {
            buf.push(byte[0]);
        }
        if buf.len() > 4096 {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&buf).trim().to_string())
}

fn read_body_vec(stream: &mut TcpStream, headers: &HashMap<String, String>, max: u64) -> Result<Vec<u8>> {
    maybe_send_continue(stream, headers);
    let mut out = Vec::new();
    if is_chunked(headers) {
        loop {
            let line = read_line_crlf(stream)?;
            let size = u64::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16)
                .map_err(|_| anyhow!("非法的 chunk 长度：{line}"))?;
            if size == 0 {
                let _ = read_line_crlf(stream);
                break;
            }
            if size > max.saturating_sub(out.len() as u64) {
                bail!("请求体过大");
            }
            let start = out.len();
            out.resize(start + size as usize, 0);
            stream.read_exact(&mut out[start..])?;
            let _ = read_line_crlf(stream);
        }
    } else {
        let len = content_length(headers).unwrap_or(0);
        if len > max {
            bail!("请求体过大（{len} 字节）");
        }
        if len > 0 {
            out.resize(len as usize, 0);
            stream.read_exact(&mut out)?;
        }
    }
    Ok(out)
}

fn write_response(stream: &mut TcpStream, status: u16, reason: &str, content_type: &str, body: &[u8]) -> Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn respond_json(stream: &mut TcpStream, status: u16, value: &Value) -> Result<()> {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        _ => "Error",
    };
    write_response(stream, status, reason, "application/json", &body)
}

fn write_redirect(stream: &mut TcpStream, location: &str) -> Result<()> {
    let head = format!(
        "HTTP/1.1 301 Moved Permanently\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes())?;
    stream.flush()?;
    Ok(())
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
            // 按字节取十六进制，避免对含非 ASCII 字符的 &str 做字节切片时 panic。
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn query_get(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        if k == key {
            Some(percent_decode(v))
        } else {
            None
        }
    })
}

// ───────────────────────────── prepare-upload / upload ─────────────────────────────

fn safe_file_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("file");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "file".into()
    } else if trimmed.chars().count() > 180 {
        trimmed.chars().take(180).collect()
    } else {
        trimmed
    }
}

fn is_chart_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    CHART_EXTS.iter().any(|ext| lower.ends_with(ext))
}

fn handle_prepare(
    inner: &Arc<Mutex<Inner>>,
    app: &AppHandle,
    peer: &SocketAddr,
    query: &str,
    body: &[u8],
) -> (u16, Value) {
    let Ok(root) = serde_json::from_slice::<Value>(body) else {
        return (400, json!({"message": "请求 JSON 解析失败"}));
    };
    let (pin_required, base_inbox) = {
        let i = lock_inner(inner);
        (i.config.pin.clone(), inbox_dir(&i.config))
    };
    if !pin_required.is_empty() {
        let supplied = query_get(query, "pin")
            .or_else(|| root.get("pin").and_then(|v| v.as_str()).map(|s| s.to_string()))
            .unwrap_or_default();
        if supplied != pin_required {
            return (401, json!({"message": "PIN 校验失败"}));
        }
    }
    let info = root.get("info").cloned().unwrap_or_else(|| json!({}));
    let alias = info
        .get("alias")
        .and_then(|v| v.as_str())
        .unwrap_or("未知设备")
        .to_string();
    let Some(files) = root.get("files").and_then(|v| v.as_object()) else {
        return (400, json!({"message": "缺少 files 字段"}));
    };
    if files.is_empty() {
        return (400, json!({"message": "没有要接收的文件"}));
    }
    if files.len() > MAX_FILES_PER_UPLOAD {
        return (
            400,
            json!({"message": format!("一次最多接收 {MAX_FILES_PER_UPLOAD} 个文件")}),
        );
    }
    {
        let i = lock_inner(inner);
        let active = i
            .tasks
            .iter()
            .filter(|t| matches!(t.status.as_str(), "receiving" | "queued" | "rendering"))
            .count();
        if active + files.len() > MAX_ACTIVE_TASKS {
            return (
                409,
                json!({"message": format!("渲染队列已满（最多同时 {MAX_ACTIVE_TASKS} 个任务），请稍后再试")}),
            );
        }
    }

    let sid = rand_hex(16);
    let session_dir = base_inbox.join(&sid);
    if let Err(e) = fs::create_dir_all(&session_dir) {
        return (500, json!({"message": format!("创建接收目录失败：{e}")}));
    }

    let mut tokens = Map::new();
    let mut session_files: HashMap<String, SessionFile> = HashMap::new();
    let mut new_tasks: Vec<NetTask> = Vec::new();
    let mut task_senders: Vec<(String, String, String)> = Vec::new();
    for (file_id, meta) in files {
        let raw_name = meta.get("fileName").and_then(|v| v.as_str()).unwrap_or("file");
        let name = safe_file_name(raw_name);
        let size = meta.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        if size > MAX_FILE_BYTES {
            let _ = fs::remove_dir_all(&session_dir);
            return (
                400,
                json!({"message": format!("文件 {name} 超过单文件上限（{} GB）", MAX_FILE_BYTES / (1024 * 1024 * 1024))}),
            );
        }
        let token = rand_hex(16);
        let task_id = rand_hex(12);
        let mut path = session_dir.join(&name);
        if path.exists() {
            let stem = Path::new(&name).file_stem().and_then(|s| s.to_str()).unwrap_or("file").to_string();
            let ext = Path::new(&name).extension().and_then(|s| s.to_str()).map(|s| format!(".{s}")).unwrap_or_default();
            path = session_dir.join(format!("{stem}-{}{ext}", &task_id[..6]));
        }
        tokens.insert(file_id.clone(), json!(token));
        session_files.insert(
            file_id.clone(),
            SessionFile {
                id: file_id.clone(),
                name: name.clone(),
                token: token.clone(),
                size,
                path: path.clone(),
                done: false,
                received: 0,
                task_id: task_id.clone(),
            },
        );
        let _ = &path;
        task_senders.push((task_id.clone(), peer.ip().to_string(), alias.clone()));
        new_tasks.push(NetTask {
            id: task_id,
            file_name: name,
            chart_path: String::new(),
            device_alias: alias.clone(),
            device_ip: peer.ip().to_string(),
            status: "receiving".into(),
            progress: 0.0,
            message: String::new(),
            output: String::new(),
            size,
            received: 0,
            sent_back: false,
            send_back_message: String::new(),
            created_at: now_ms(),
            updated_at: now_ms(),
        });
    }
    let _ = task_senders;

    {
        let mut i = lock_inner(inner);
        i.tasks.extend(new_tasks);
        i.sessions.insert(
            sid.clone(),
            Session {
                peer_ip: peer.ip().to_string(),
                sender_info: info.clone(),
                files: session_files,
            },
        );
    }
    emit_view(inner, app);
    tracing::info!("[网上渲染] {alias}（{}）准备发送 {} 个文件", peer.ip(), tokens.len());
    (200, json!({"sessionId": sid, "files": tokens}))
}

fn handle_upload(
    stream: &mut TcpStream,
    headers: &HashMap<String, String>,
    inner: &Arc<Mutex<Inner>>,
    app: &AppHandle,
    _peer: &SocketAddr,
    query: &str,
) -> Result<()> {
    let sid = query_get(query, "sessionId").unwrap_or_default();
    let file_id = query_get(query, "fileId").unwrap_or_default();
    let token = query_get(query, "token").unwrap_or_default();

    let found = {
        let i = lock_inner(inner);
        i.sessions.get(&sid).and_then(|s| {
            s.files.get(&file_id).map(|f| {
                (
                    f.token.clone(),
                    f.path.clone(),
                    f.name.clone(),
                    f.size,
                    f.task_id.clone(),
                    s.peer_ip.clone(),
                    s.sender_info.clone(),
                )
            })
        })
    };
    let Some((expect_token, path, name, size, task_id, sender_ip, sender_info)) = found else {
        respond_json(stream, 409, &json!({"message": "会话或文件不存在"}))?;
        return Ok(());
    };
    if expect_token != token {
        respond_json(stream, 403, &json!({"message": "token 无效"}))?;
        return Ok(());
    }

    maybe_send_continue(stream, headers);
    if let Err(e) = stream_to_file(stream, headers, &path, inner, &task_id, size, app) {
        tracing::warn!("[网上渲染] 接收 {name} 失败：{e:#}");
        {
            let mut i = lock_inner(inner);
            if let Some(t) = i.tasks.iter_mut().find(|t| t.id == task_id) {
                t.status = "failed".into();
                t.message = format!("接收失败：{e}");
                t.updated_at = now_ms();
            }
        }
        emit_view(inner, app);
        respond_json(stream, 400, &json!({"message": format!("{e:#}")}))?;
        return Ok(());
    }

    // 文件接收完成：登记会话、更新任务并触发渲染
    let auto_render = {
        let mut i = lock_inner(inner);
        if let Some(s) = i.sessions.get_mut(&sid) {
            if let Some(f) = s.files.get_mut(&file_id) {
                f.done = true;
                f.received = size;
            }
        }
        let port = sender_info.get("port").and_then(|v| v.as_u64()).unwrap_or(53317) as u16;
        i.senders.insert(
            task_id.clone(),
            Sender {
                ip: sender_ip.clone(),
                port,
            },
        );
        let auto_render = i.config.auto_render;
        if let Some(t) = i.tasks.iter_mut().find(|t| t.id == task_id) {
            t.received = size;
            t.progress = 100.0;
            t.chart_path = path.to_string_lossy().to_string();
            t.updated_at = now_ms();
            if is_chart_file(&name) {
                if auto_render {
                    t.status = "queued".into();
                    t.message = "已接收，等待渲染".into();
                } else {
                    t.status = "received".into();
                    t.message = "已接收（未开启自动渲染）".into();
                }
            } else {
                t.status = "ignored".into();
                t.message = "不是谱面文件，已忽略（支持 .pez / .zip / .json / .pec）".into();
            }
        }
        auto_render
    };
    emit_view(inner, app);
    respond_json(stream, 200, &json!({}))?;

    if is_chart_file(&name) && auto_render {
        spawn_render(inner.clone(), app.clone(), task_id, path);
    }
    Ok(())
}

fn stream_to_file(
    stream: &mut TcpStream,
    headers: &HashMap<String, String>,
    path: &Path,
    inner: &Arc<Mutex<Inner>>,
    task_id: &str,
    size: u64,
    app: &AppHandle,
) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // 临时文件按 task_id 命名：同一目录下同主名不同扩展名的文件（a.pez / a.zip）不会共用一个 .part。
    let tmp = path.with_file_name(format!(".{task_id}.part"));
    let result = (|| -> Result<()> {
        let mut file = File::create(&tmp)?;
        let mut total: u64 = 0;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        // chunked 上传没有 Content-Length，无法计算百分比：进度保持 0，完成后再置 100%。
        let size_known = size > 0;
        let total_hint = size.max(1);
        // 实际上限：不超过声明的 size（声明为 0 时不按声明限制），同时绝不超过单文件上限。
        let limit = if size > 0 { size.min(MAX_FILE_BYTES) } else { MAX_FILE_BYTES };

        let mut check_progress = |total: u64| {
            if last_emit.elapsed() >= Duration::from_millis(150) {
                last_emit = Instant::now();
                {
                    let mut i = lock_inner(inner);
                    if let Some(t) = i.tasks.iter_mut().find(|t| t.id == task_id) {
                        t.received = total;
                        t.progress = if size_known {
                            ((total as f64 / total_hint as f64) * 100.0).clamp(0.0, 99.0)
                        } else {
                            0.0
                        };
                        t.updated_at = now_ms();
                    }
                }
                emit_view(inner, app);
            }
        };

        if is_chunked(headers) {
            loop {
                let line = read_line_crlf(stream)?;
                let chunk = u64::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16)
                    .map_err(|_| anyhow!("非法的 chunk 长度：{line}"))?;
                if chunk == 0 {
                    let _ = read_line_crlf(stream);
                    break;
                }
                let mut remaining = chunk;
                let mut buf = [0u8; 64 * 1024];
                while remaining > 0 {
                    let want = remaining.min(buf.len() as u64) as usize;
                    if want as u64 > limit.saturating_sub(total) {
                        bail!("上传内容超过大小上限（{limit} 字节）");
                    }
                    stream.read_exact(&mut buf[..want])?;
                    file.write_all(&buf[..want])?;
                    remaining -= want as u64;
                    total += want as u64;
                    check_progress(total);
                }
                let _ = read_line_crlf(stream);
            }
        } else {
            let len = content_length(headers).ok_or_else(|| anyhow!("缺少 Content-Length"))?;
            if len > limit {
                bail!("上传内容超过大小上限（{limit} 字节）");
            }
            if len > 0 {
                let mut remaining = len;
                let mut buf = [0u8; 64 * 1024];
                while remaining > 0 {
                    let want = remaining.min(buf.len() as u64) as usize;
                    if want as u64 > limit.saturating_sub(total) {
                        bail!("上传内容超过大小上限（{limit} 字节）");
                    }
                    stream.read_exact(&mut buf[..want])?;
                    file.write_all(&buf[..want])?;
                    remaining -= want as u64;
                    total += want as u64;
                    check_progress(total);
                }
            }
        }
        file.flush()?;
        drop(file);
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp, path).with_context(|| format!("重命名到 {} 失败", path.display()))?;
        {
            let mut i = lock_inner(inner);
            if let Some(t) = i.tasks.iter_mut().find(|t| t.id == task_id) {
                t.size = total;
                t.received = total;
                t.updated_at = now_ms();
            }
        }
        Ok(())
    })();
    if result.is_err() {
        // 失败时删除半截的临时文件，不留垃圾。
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn cancel_session(inner: &Arc<Mutex<Inner>>, app: &AppHandle, sid: &str) {
    let mut i = lock_inner(inner);
    if let Some(s) = i.sessions.remove(sid) {
        for f in s.files.values() {
            if let Some(t) = i.tasks.iter_mut().find(|t| t.id == f.task_id) {
                if t.status == "receiving" {
                    t.status = "failed".into();
                    t.message = "发送方已取消".into();
                    t.updated_at = now_ms();
                }
            }
        }
    }
    drop(i);
    emit_view(inner, app);
}

// ───────────────────────────── 渲染 ─────────────────────────────

fn spawn_render(inner: Arc<Mutex<Inner>>, app: AppHandle, task_id: String, chart_path: PathBuf) {
    set_task_status(&inner, &task_id, "queued", Some(0.0), Some("排队等待渲染…"));
    emit_view(&inner, &app);
    thread::spawn(move || {
        let _guard = RENDER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 排队期间任务被移除 / 清掉 / 状态变更：不再启动渲染。
        {
            let i = lock_inner(&inner);
            let still = i.tasks.iter().any(|t| t.id == task_id && t.status == "queued");
            if !still {
                return;
            }
        }
        run_render(inner, app, task_id, chart_path);
    });
}

fn run_render(inner: Arc<Mutex<Inner>>, app: AppHandle, task_id: String, chart_path: PathBuf) {
    let (out_dir, auto_send_back, alias) = {
        let i = lock_inner(&inner);
        (resolve_output_dir(&i.config), i.config.auto_send_back, i.config.alias.clone())
    };
    if let Err(e) = fs::create_dir_all(&out_dir) {
        finish_render_failed(&inner, &app, &task_id, format!("创建输出目录失败：{e}"));
        return;
    }
    set_task_status(&inner, &task_id, "rendering", Some(0.0), Some("正在渲染…"));
    emit_view(&inner, &app);
    tracing::info!("[网上渲染] 开始渲染 {} -> {}", chart_path.display(), out_dir.display());

    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            finish_render_failed(&inner, &app, &task_id, format!("找不到程序路径：{e}"));
            return;
        }
    };
    // 优先用程序目录下用户保存的 config.toml（当前渲染设置），没有再退回默认配置。
    let cfg_json = {
        let parsed = crate::common::bundled_resource("config.toml")
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|text| toml::from_str::<RenderConfig>(&text).ok());
        match parsed {
            Some(c) => serde_json::to_string(&c).unwrap_or_else(|_| "{}".into()),
            None => serde_json::to_string(&RenderConfig::default()).unwrap_or_else(|_| "{}".into()),
        }
    };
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
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            finish_render_failed(&inner, &app, &task_id, format!("启动渲染进程失败：{e}"));
            return;
        }
    };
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
    let err_handle = thread::spawn(move || {
        let mut text = String::new();
        if let Some(s) = stderr {
            let mut r = BufReader::new(s);
            let _ = r.read_to_string(&mut text);
        }
        text
    });
    // 等子进程退出，同时处理超时和“任务被移除 / 清空”的取消：
    // 超时就 kill；任务从列表消失也立刻 kill 并结束，不留后台渲染进程。
    let wait_start = Instant::now();
    let mut exit_status = None;
    let mut killed_reason: Option<String> = None;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                exit_status = Some(s);
                break;
            }
            Ok(None) => {}
            Err(e) => {
                killed_reason = Some(format!("等待渲染进程失败：{e}"));
                break;
            }
        }
        if wait_start.elapsed() > Duration::from_secs(RENDER_TIMEOUT_SECS) {
            let _ = child.kill();
            let _ = child.wait();
            killed_reason = Some(format!("渲染超时（超过 {} 分钟）", RENDER_TIMEOUT_SECS / 60));
            break;
        }
        let removed = {
            let i = lock_inner(&inner);
            !i.tasks.iter().any(|t| t.id == task_id)
        };
        if removed {
            let _ = child.kill();
            let _ = child.wait();
            killed_reason = Some("任务已取消".into());
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    let out_lines = out_handle.join().unwrap_or_default();
    let err_text = err_handle.join().unwrap_or_default();
    if let Some(reason) = killed_reason {
        finish_render_failed(&inner, &app, &task_id, reason);
        return;
    }
    let status = Ok::<_, std::io::Error>(match exit_status {
        Some(s) => s,
        None => {
            finish_render_failed(&inner, &app, &task_id, "渲染进程没有退出状态".into());
            return;
        }
    });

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
    let success = matches!(&status, Ok(s) if s.success()) && ok && !output.is_empty();
    if !success {
        let reason = if !err_msg.is_empty() {
            err_msg
        } else if !output.is_empty() && matches!(&status, Ok(s) if s.success()) {
            "渲染器没有返回成片路径".to_string()
        } else {
            let tail: Vec<&str> = err_text.lines().rev().take(3).collect();
            let tail = tail.into_iter().rev().collect::<Vec<_>>().join(" / ");
            if tail.is_empty() {
                format!("渲染失败（退出码 {:?}）", status.ok().and_then(|s| s.code()))
            } else {
                format!("渲染失败：{tail}")
            }
        };
        finish_render_failed(&inner, &app, &task_id, reason);
        return;
    }

    {
        let mut i = lock_inner(&inner);
        if let Some(t) = i.tasks.iter_mut().find(|t| t.id == task_id) {
            t.status = "done".into();
            t.progress = 100.0;
            t.output = output.clone();
            t.message = format!("渲染完成：{}", Path::new(&output).file_name().and_then(|s| s.to_str()).unwrap_or(&output));
            t.updated_at = now_ms();
        }
    }
    emit_view(&inner, &app);
    tracing::info!("[网上渲染] 渲染完成 {task_id}: {output}");
    let _ = alias;

    // 只有 LocalSend 来源的任务才回传；链接分享由浏览器直接下载成片。
    let has_sender = auto_send_back && lock_inner(&inner).senders.contains_key(&task_id);
    if has_sender {
        spawn_send_back(inner, app, task_id);
    }
}

fn finish_render_failed(inner: &Arc<Mutex<Inner>>, app: &AppHandle, task_id: &str, reason: String) {
    tracing::warn!("[网上渲染] 渲染失败 {task_id}: {reason}");
    set_task_status(inner, task_id, "failed", None, Some(&reason));
    emit_view(inner, app);
}

// ───────────────────────────── 回传到发送方 ─────────────────────────────

fn spawn_send_back(inner: Arc<Mutex<Inner>>, app: AppHandle, task_id: String) {
    thread::spawn(move || {
        let fetched = {
            let i = lock_inner(&inner);
            let task = i
                .tasks
                .iter()
                .find(|t| t.id == task_id)
                .map(|t| (t.output.clone(), t.file_name.clone()));
            let sender = i.senders.get(&task_id).cloned();
            let info = json!({
                "alias": i.config.alias,
                "version": "2.1",
                "deviceModel": "DPRecorder-Next",
                "deviceType": "desktop",
                "fingerprint": i.fingerprint,
                "port": i.config.port,
                "protocol": "http",
                "download": false,
            });
            (task, sender, info)
        };
        let (task, sender, our_info) = fetched;
        let (Some((output, _file_name)), Some(sender)) = (task, sender) else {
            mark_send_back(&inner, &app, &task_id, false, "缺少发送方信息或成片，无法回传");
            return;
        };
        if output.is_empty() {
            mark_send_back(&inner, &app, &task_id, false, "还没有成片，无法回传");
            return;
        }
        set_task_status(&inner, &task_id, "sending", Some(100.0), Some("正在回传成片…"));
        emit_view(&inner, &app);
        match tauri::async_runtime::block_on(send_back_async(
            our_info,
            sender.ip.clone(),
            sender.port,
            PathBuf::from(&output),
        )) {
            Ok(()) => {
                {
                    let mut i = lock_inner(&inner);
                    if let Some(t) = i.tasks.iter_mut().find(|t| t.id == task_id) {
                        t.status = "done".into();
                        t.sent_back = true;
                        t.send_back_message = "已回传给发送设备".into();
                        t.message = "渲染完成，已回传".into();
                        t.updated_at = now_ms();
                    }
                }
                emit_view(&inner, &app);
                tracing::info!("[网上渲染] 已回传 {output} -> {}:{}", sender.ip, sender.port);
            }
            Err(e) => {
                {
                    let mut i = lock_inner(&inner);
                    if let Some(t) = i.tasks.iter_mut().find(|t| t.id == task_id) {
                        t.status = "done".into();
                        t.sent_back = false;
                        t.send_back_message = format!("回传失败：{e:#}");
                        t.updated_at = now_ms();
                    }
                }
                emit_view(&inner, &app);
                tracing::warn!("[网上渲染] 回传失败：{e:#}");
            }
        }
    });
}

fn mark_send_back(inner: &Arc<Mutex<Inner>>, app: &AppHandle, task_id: &str, ok: bool, msg: &str) {
    {
        let mut i = lock_inner(inner);
        if let Some(t) = i.tasks.iter_mut().find(|t| t.id == task_id) {
            t.sent_back = ok;
            t.send_back_message = msg.to_string();
            t.updated_at = now_ms();
        }
    }
    emit_view(inner, app);
}

async fn send_back_async(
    our_info: Value,
    ip: String,
    port: u16,
    file: PathBuf,
) -> Result<()> {
    let meta = fs::metadata(&file).with_context(|| format!("读不到成片 {}", file.display()))?;
    let size = meta.len();
    let file_name = file
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("output.mp4")
        .to_string();
    let mime = if file_name.to_ascii_lowercase().ends_with(".png") {
        "image/png"
    } else if file_name.to_ascii_lowercase().ends_with(".zip") {
        "application/zip"
    } else {
        "video/mp4"
    };
    // 本机对 LocalSend 声明的是 http，回传也只走局域网明文 HTTP；不再信任对方 info 里的
    // protocol 拼 https，也就无需忽略证书校验。
    let base = format!("http://{ip}:{port}");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(600))
        .build()
        .context("创建 HTTP 客户端失败")?;

    let file_id = rand_hex(8);
    let mut files_map = Map::new();
    files_map.insert(
        file_id.clone(),
        json!({
            "id": file_id.clone(),
            "fileName": file_name,
            "size": size,
            "fileType": mime,
        }),
    );
    let body = json!({
        "info": our_info,
        "files": files_map,
    });
    let resp = client
        .post(format!("{base}/api/localsend/v2/prepare-upload"))
        .json(&body)
        .send()
        .await
        .with_context(|| format!("连接发送方 {base} 失败"))?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        bail!("对方拒绝接收（HTTP {}）：{}", status.as_u16(), text.chars().take(120).collect::<String>());
    }
    let prepared: Value = resp.json().await.context("发送方返回的 prepare-upload 不是 JSON")?;
    let session = prepared
        .get("sessionId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("发送方没有返回 sessionId"))?
        .to_string();
    let token = prepared
        .get("files")
        .and_then(|v| v.get(&file_id))
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("发送方没有返回文件 token"))?
        .to_string();

    // 大文件流式上传，避免整段读进内存；显式 Content-Length 让接收端仍能校验完整性。
    let upload_file = tokio::fs::File::open(&file)
        .await
        .with_context(|| format!("读取成片失败：{}", file.display()))?;
    let upload_url = format!(
        "{base}/api/localsend/v2/upload?sessionId={session}&fileId={file_id}&token={token}"
    );
    let resp = client
        .post(upload_url)
        .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
        .header(reqwest::header::CONTENT_LENGTH, size.to_string())
        .body(reqwest::Body::from(upload_file))
        .send()
        .await
        .context("上传成片失败")?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        bail!("上传被拒绝（HTTP {}）：{}", status.as_u16(), text.chars().take(120).collect::<String>());
    }
    Ok(())
}

// ───────────────────────────── 链接分享（与 LocalSend 并存） ─────────────────────────────
// 局域网浏览器打开 `http://<ip>:<port>/s/<token>`，上传谱面 → 自动渲染 → 下载成片。
// 分享接口以 token 鉴权，复用 LocalSend 的收件箱、渲染子进程与任务列表。

fn share_token_ok(inner: &Arc<Mutex<Inner>>, query: &str) -> bool {
    let want = lock_inner(inner).share_token.clone();
    let got = query_get(query, "token").unwrap_or_default();
    !want.is_empty() && got == want
}

fn share_dir() -> Option<PathBuf> {
    if let Some(html) = crate::common::bundled_resource("share/index.html") {
        return html.parent().map(Path::to_path_buf);
    }
    let exe = std::env::current_exe().ok()?;
    let parent = exe.parent()?;
    for dir in [Some(parent.join("share")), parent.parent().map(|p| p.join("share"))].into_iter().flatten() {
        if dir.join("index.html").is_file() {
            return Some(dir);
        }
    }
    None
}

fn share_mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        _ => "application/octet-stream",
    }
}

fn serve_share_static(stream: &mut TcpStream, asset: &str) -> Result<()> {
    // 只放行安全的相对路径，杜绝 ../ 穿越
    let asset = asset.trim_start_matches('/');
    if asset.contains("..") || !asset.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-./".contains(&b)) {
        return write_response(stream, 400, "Bad Request", "text/plain; charset=utf-8", b"invalid asset path");
    }
    let rel = if asset.is_empty() { "index.html" } else { asset };
    if let Some(dir) = share_dir() {
        let file = dir.join(rel);
        if file.is_file() {
            if let Ok(data) = fs::read(&file) {
                return write_response(stream, 200, "OK", share_mime(rel), &data);
            }
        }
        // 静态资源（目录下的文件）缺失时不能拿 index.html 顶着 MIME 返回；只给
        // 无扩展名的前端路由（如 `/s/<token>/`）走 index.html 兜底。
        let is_asset_path = rel.starts_with("assets/") || rel.rsplit('/').next().unwrap_or(rel).contains('.');
        if is_asset_path && rel != "index.html" {
            return write_response(stream, 404, "Not Found", "text/plain; charset=utf-8", b"asset not found");
        }
        // SPA 兜底：未找到的页面路由回 index.html
        if let Ok(data) = fs::read(dir.join("index.html")) {
            return write_response(stream, 200, "OK", "text/html; charset=utf-8", &data);
        }
    }
    // 不能写 `b"..."`：Rust 的字节串只允许 ASCII，中文需要 UTF-8 普通字符串再取字节。
    let fallback = "<!doctype html><html lang=zh-CN><meta charset=utf-8><title>DPRecorder-Next</title><body style='font:14px sans-serif;padding:32px'>分享页资源未构建。请在 DPR 目录执行 <code>pnpm build:share</code> 后重启服务。</body></html>".as_bytes();
    write_response(stream, 503, "Service Unavailable", "text/html; charset=utf-8", fallback)
}

fn write_file_response(stream: &mut TcpStream, path: &Path) -> Result<()> {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(SHARE_TRANSFER_TIMEOUT_SECS)));
    let len = fs::metadata(path)?.len();
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes())?;
    let mut file = File::open(path)?;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 { break; }
        stream.write_all(&buf[..n])?;
    }
    Ok(())
}

fn handle_share_upload(
    stream: &mut TcpStream,
    headers: &HashMap<String, String>,
    query: &str,
    peer: &SocketAddr,
    inner: &Arc<Mutex<Inner>>,
    app: &AppHandle,
) -> Result<()> {
    if !share_token_ok(inner, query) {
        return respond_json(stream, 403, &json!({"message": "分享链接已失效，请刷新链接"}));
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(SHARE_TRANSFER_TIMEOUT_SECS)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(SHARE_TRANSFER_TIMEOUT_SECS)));
    let raw_name = query_get(query, "name").unwrap_or_default();
    let name = safe_file_name(&raw_name);
    if !is_chart_file(&name) {
        return respond_json(stream, 400, &json!({"message": "只接受 .pez / .zip / .json / .pec 谱面文件"}));
    }
    let size = content_length(headers).unwrap_or(0);
    if size > MAX_FILE_BYTES {
        return respond_json(stream, 413, &json!({"message": "文件超过大小上限"}));
    }
    {
        let i = lock_inner(inner);
        if i.tasks.iter().filter(|t| is_active_status(&t.status)).count() >= MAX_ACTIVE_TASKS {
            return respond_json(stream, 429, &json!({"message": "渲染队列已满，请稍后再试"}));
        }
    }
    let task_id = rand_hex(12);
    let (inbox, auto_render) = {
        let i = lock_inner(inner);
        (inbox_dir(&i.config), i.config.auto_render)
    };
    fs::create_dir_all(&inbox)?;
    let path = inbox.join(format!("{task_id}_{name}"));
    let now = now_ms();
    {
        let mut i = lock_inner(inner);
        i.tasks.push(NetTask {
            id: task_id.clone(),
            file_name: name.clone(),
            chart_path: path.to_string_lossy().to_string(),
            device_alias: "链接分享".into(),
            device_ip: peer.ip().to_string(),
            status: "receiving".into(),
            progress: 0.0,
            message: "正在接收…".into(),
            output: String::new(),
            size,
            received: 0,
            sent_back: false,
            send_back_message: String::new(),
            created_at: now,
            updated_at: now,
        });
        // 限制历史任务堆积，只保留最近 64 条
        if i.tasks.len() > 64 {
            let overflow = i.tasks.len() - 64;
            i.tasks.drain(..overflow);
        }
    }
    emit_view(inner, app);
    if let Err(e) = stream_to_file(stream, headers, &path, inner, &task_id, size, app) {
        let msg = format!("接收失败：{e:#}");
        finish_render_failed(inner, app, &task_id, msg.clone());
        return respond_json(stream, 500, &json!({"message": msg}));
    }
    set_task_status(inner, &task_id, "received", Some(100.0), Some("已接收"));
    if auto_render {
        spawn_render(inner.clone(), app.clone(), task_id.clone(), path.clone());
    } else {
        set_task_status(inner, &task_id, "queued", None, Some("等待开始渲染"));
    }
    emit_view(inner, app);
    respond_json(stream, 200, &json!({"taskId": task_id, "status": if auto_render { "rendering" } else { "queued" }}))
}

/// 返回 true 表示请求已由链接分享路由处理。
fn handle_share(
    stream: &mut TcpStream,
    method: &str,
    path: &str,
    query: &str,
    headers: &HashMap<String, String>,
    peer: &SocketAddr,
    inner: &Arc<Mutex<Inner>>,
    app: &AppHandle,
) -> Result<bool> {
    if method == "GET" && path == "/api/share/config" {
        let view = view_of(inner);
        return respond_json(stream, 200, &json!({
            "port": view.port,
            "autoRender": view.config.auto_render,
            "maxBytes": MAX_FILE_BYTES,
            "deviceAlias": view.config.alias,
        })).map(|_| true);
    }
    if method == "GET" && path == "/api/share/tasks" {
        if !share_token_ok(inner, query) {
            respond_json(stream, 403, &json!({"message": "分享链接已失效"}))?;
            return Ok(true);
        }
        let tasks: Vec<Value> = {
            let i = lock_inner(inner);
            i.tasks.iter().map(|t| json!({
                "id": t.id,
                "fileName": t.file_name,
                "status": t.status,
                "progress": t.progress,
                "message": t.message,
                "output": Path::new(&t.output).file_name().and_then(|s| s.to_str()).unwrap_or(""),
                "createdAt": t.created_at,
            })).collect()
        };
        respond_json(stream, 200, &json!({"tasks": tasks}))?;
        return Ok(true);
    }
    if method == "POST" && path == "/api/share/upload" {
        handle_share_upload(stream, headers, query, peer, inner, app)?;
        return Ok(true);
    }
    if method == "GET" && path.starts_with("/api/share/video/") {
        if !share_token_ok(inner, query) {
            respond_json(stream, 403, &json!({"message": "分享链接已失效"}))?;
            return Ok(true);
        }
        let id = path.trim_start_matches("/api/share/video/");
        let output = {
            let i = lock_inner(inner);
            i.tasks.iter().find(|t| t.id == id && t.status == "done")
                .map(|t| PathBuf::from(&t.output))
        };
        match output {
            Some(p) if p.is_file() => write_file_response(stream, &p)?,
            _ => respond_json(stream, 404, &json!({"message": "成片尚未就绪"}))?,
        }
        return Ok(true);
    }
    if method == "GET" && path.starts_with("/s/") {
        let rest = path.trim_start_matches("/s/");
        // `/s/<token>` 301 到 `/s/<token>/`，否则浏览器以 `/s/<token>` 为基址解析 `./assets/...`
        // 会请求到 `/s/assets/...` 而丢失 token；`/s/<token>/assets/...` 提供静态资源。
        let (token, asset, has_slash) = match rest.split_once('/') {
            Some((t, a)) => (t, a, true),
            None => (rest, "", false),
        };
        let expected = lock_inner(inner).share_token.clone();
        if token != expected {
            return write_response(stream, 404, "Not Found", "text/plain; charset=utf-8", b"link expired").map(|_| true);
        }
        if !has_slash {
            let mut location = format!("/s/{token}/");
            if !query.is_empty() {
                location.push('?');
                location.push_str(query);
            }
            write_redirect(stream, &location)?;
            return Ok(true);
        }
        serve_share_static(stream, asset)?;
        return Ok(true);
    }
    Ok(false)
}
