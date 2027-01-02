//! 离线视频导出：离屏 FBO 逐帧渲染 + glReadPixels + RGBA→NV12 + JNI 回调。
//!
//! **大小核多线程管线**：
//! - GL 线程只做「渲染 → glReadPixels → 投递」，并按角色钉在最高频核心；
//! - 多个转换 worker 各钉一颗大核，并行把整帧 RGBA → NV12（不再嵌套 rayon，
//!   避免与噪域栅格化抢同一个线程池）；
//! - 独立的编码线程钉在小核上，按帧序把 NV12 经 JNI 交给编码器（优先 FFmpeg 子进程，
//!   缺 ffmpeg 时兜底 MediaCodec），让「颜色转换」与「编码器阻塞 / 拷贝」完全重叠。
//!
//! 帧乱序完成、有序交付：转换结果按 seq 放进 BTreeMap，编码线程只取 `next_seq`，
//! 因此 PTS 与帧序严格不变；有界通道 + 复用缓冲池保证显存/内存不会随帧数涨。
//! 队列满时**阻塞等待**而不是丢帧：编码（尤其 FFmpeg/libx264 软件编码）慢于渲染时，
//! 背压传回 GL 线程，宁可导出慢也不丢帧、不让成片比音乐短。
//!
//! 输出格式是 **NV12**（Y 平面 + 交错的 UV），不是 I420：Android 的 MediaCodec
//! 配 `COLOR_FormatYUV420Flexible` 之后绝大多数编码器要的就是半平面布局，
//! 直接给交错数据，Kotlin 那边就能整行 `put` 进输入 Image，省掉一次逐像素重排。
//!
//! 坐标系：glReadPixels 的原点在左下角，视频要左上角 → 逐行翻转在转换里顺手做掉。

use crate::to_jstring_with;
use dps::core::sched::{self, Role};
use std::collections::BTreeMap;
use std::os::raw::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;

use macroquad::texture::{render_target, RenderTarget};

// ─────────────────────────── 管线结构 ───────────────────────────

/// 送进转换 worker 的一帧任务。
struct ConvertJob {
    rgba: Vec<u8>,
    seq: u32,
    total: u32,
    width: u32,
    height: u32,
}

/// 已经转换好、等待按序送进编码器的帧。
struct ReadyFrame {
    yuv: Vec<u8>,
    seq: u32,
    total: u32,
}

/// 有序交付队列 + NV12 缓冲池。
///
/// `frames` 的值保留 `Option<ReadyFrame>` 结构以兼容编码线程按 `next_seq` 严格取帧；
/// 正常流程不再主动丢帧，队列满时由 worker 在条件变量上等待编码线程消费。
struct OrderedFrames {
    frames: BTreeMap<u32, Option<ReadyFrame>>,
    yuv_pool: Vec<Vec<u8>>,
    /// 已在队列里等待编码的 NV12 帧总字节数，用于给高分辨率/高帧率导出设内存硬上限。
    ready_bytes: usize,
    /// 下一个该交给编码器的帧号；只有它到位（真帧或墓碑）才会前进。
    next_seq: u32,
}

/// 一次导出的全部参数。生命周期覆盖整段视频。
pub struct ExportState {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub total_frames: u32,
    /// 已渲染并提交读回的帧数（下一帧的 0-based 帧号）。
    pub frame: u32,
    /// 已投递给转换 worker 的帧数；读回流水线允许它落后 `frame` 1~3 帧。
    emitted: u32,
    /// 离屏渲染目标，分辨率 = `width × height`。
    pub target: RenderTarget,
    /// 空闲 RGBA 缓冲，避免反复分配几十 MB。
    idle_rgba: Option<Vec<u8>>,
    /// 因编码/转换跟不上而主动丢弃的帧数。
    dropped: Arc<AtomicU64>,
    /// 就绪队列（与转换 worker / 编码线程共享）。GL 线程整帧投递失败时也要往里写墓碑。
    ready: Arc<(Mutex<OrderedFrames>, Condvar)>,
    /// 投递转换任务的通道（有界，满时丢帧而不阻塞渲染线程）。
    job_tx: Option<mpsc::SyncSender<ConvertJob>>,
    /// 转换 worker 归还的空 RGBA 缓冲池：1080p 一帧 8MB，每帧新建会把吞吐吃掉一大半。
    buf_rx: mpsc::Receiver<Vec<u8>>,
    /// 全部后台线程句柄（N 个转换 worker + 1 个编码线程），`finish` 时依次 join。
    workers: Vec<thread::JoinHandle<()>>,
}

impl ExportState {
    pub fn new(width: u32, height: u32, fps: f64, total_frames: u32) -> Self {
        // 宽高对齐到偶数：I420 的色度平面是半分辨率，奇数尺寸要向下取整。
        let width = width & !1;
        let height = height & !1;
        let target = render_target(width, height);
        let yuv_len = (width * height * 3 / 2) as usize;

        let topo = sched::topology();
        // 大核够多才拆多个转换 worker；只有 1 个大核时保留单 worker + rayon 帧内并行。
        let worker_count = topo.convert_workers();
        let use_rayon_in_worker = worker_count <= 1;
        let cores: Vec<usize> = topo.cores_for(Role::Compute).map(|c| c.to_vec()).unwrap_or_default();
        crate::log_error(&format!(
            "export sched: {} | convert_workers={} | in_worker_rayon={}",
            topo.summary(),
            worker_count,
            use_rayon_in_worker
        ));

        // 有界通道：最多在途 `worker_count * 2` 帧（4K 一帧 RGBA 33MB，每多一格就是
        // 33MB 常驻）。通道满时**丢帧**，绝不阻塞 GL 渲染线程 —— 这是与旧背压版本
        // 最关键的区别：旧版让 worker 等编码，背压传到渲染线程，表现为「渲染突然变慢」。
        let (job_tx, job_rx) = mpsc::sync_channel::<ConvertJob>((worker_count * 2).max(4));
        let (buf_tx, buf_rx) = mpsc::sync_channel::<Vec<u8>>((worker_count * 2).max(4));
        let jobs = Arc::new(Mutex::new(job_rx));
        // 转换通常快于 MediaCodec 编码（4K@240fps 下差距尤其大）。ready 队列设「帧数 +
        // 字节数」双上限，满时直接丢弃新帧而不是等待编码线程：内存有硬上限，渲染速度
        // 不受编码器拖累；PTS 由帧号 `seq / fps` 决定，跳帧不会让视频比音乐短。
        let ready_budget = 48 * 1024 * 1024;
        let max_ready_frames = (worker_count * 2 + 2).max(6);
        let ready = Arc::new((
            Mutex::new(OrderedFrames {
                frames: BTreeMap::new(),
                yuv_pool: Vec::new(),
                ready_bytes: 0,
                next_seq: 0,
            }),
            Condvar::new(),
        ));
        let remaining = Arc::new(AtomicUsize::new(worker_count));
        let conv_us = Arc::new(AtomicU64::new(0));
        let conv_frames = Arc::new(AtomicU64::new(0));
        let dropped = Arc::new(AtomicU64::new(0));
        let mut workers = Vec::with_capacity(worker_count + 1);

        for i in 0..worker_count {
            let jobs = Arc::clone(&jobs);
            let ready = Arc::clone(&ready);
            let remaining = Arc::clone(&remaining);
            let conv_us = Arc::clone(&conv_us);
            let conv_frames = Arc::clone(&conv_frames);
            let buf_tx = buf_tx.clone();
            let core = cores.get(i % cores.len().max(1)).copied();
            workers.push(
                thread::Builder::new()
                    .name(format!("dpr-export-convert-{i}"))
                    .spawn(move || {
                        // 每颗 worker 钉一颗独立大核；失败则退回大核组掩码。
                        if let Some(core) = core {
                            sched::pin_core(core);
                        } else {
                            sched::pin_current(Role::Compute);
                        }
                        loop {
                            // 持锁阻塞 recv：worker 数很少（<=4），且天然只唤醒一个线程。
                            let job = jobs.lock().unwrap().recv().ok();
                            let Some(ConvertJob { rgba, seq, total, width, height }) = job else { break };
                            let mut yuv = {
                                let mut q = ready.0.lock().unwrap();
                                // 就绪队列满时等待编码线程消费，而不是丢帧：
                                // FFmpeg 软件编码可能慢于 GL 渲染，丢帧会让成片音画错位/缺帧。
                                // 背压通过「ready 满 → worker 等 → job 通道满 → GL 线程等」
                                // 自然传回渲染线程，离线导出只变慢，不丢帧。
                                // 注意：正在等 `next_seq` 的那一帧永远允许入队，否则会死锁——
                                // 队列满时全是更大的乱序帧，编码线程等 next_seq，而持有
                                // next_seq 的 worker 又在这里等它们被消费，双方永久互等。
                                while seq != q.next_seq
                                    && (q.frames.len() >= max_ready_frames
                                        || (!q.frames.is_empty()
                                            && q.ready_bytes + yuv_len > ready_budget))
                                {
                                    q = ready.1.wait(q).unwrap();
                                }
                                q.yuv_pool.pop().unwrap_or_else(|| vec![0u8; yuv_len])
                            };
                            let t0 = std::time::Instant::now();
                            if use_rayon_in_worker {
                                rgba_to_nv12_flipped_parallel(&rgba, &mut yuv, width, height);
                            } else {
                                rgba_to_nv12_flipped_serial(&rgba, &mut yuv, width, height);
                            }
                            let dt_us = t0.elapsed().as_micros() as u64;
                            conv_us.fetch_add(dt_us, Ordering::Relaxed);
                            conv_frames.fetch_add(1, Ordering::Relaxed);
                            {
                                let mut q = ready.0.lock().unwrap();
                                q.ready_bytes += yuv.len();
                                q.frames.insert(seq, Some(ReadyFrame { yuv, seq, total }));
                                ready.1.notify_all();
                            }
                            // 缓冲归还给 GL 线程循环使用，避免每帧 8MB 的分配/释放。
                            // 必须用 try_send：导出结束时 GL 线程不再取缓冲，容量满时阻塞会
                            // 让 worker 卡在 send 上，finish() 的 join 就永远等不到返回。
                            let _ = buf_tx.try_send(rgba);
                        }
                        // 最后一个 worker 退出时唤醒编码线程排空剩余帧。
                        // 必须持 ready 锁再 notify，否则编码线程可能刚好错过唤醒而永久 wait。
                        if remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                            let _q = ready.0.lock().unwrap();
                            ready.1.notify_all();
                        }
                    })
                    .expect("spawn export convert worker"),
            );
        }

        // 独立的 JNI / 编码线程：只按帧序从 ready 队列取帧，避免编码器等待拖慢转换。
        let ready_enc = Arc::clone(&ready);
        let remaining_enc = Arc::clone(&remaining);
        let conv_us_enc = Arc::clone(&conv_us);
        let conv_frames_enc = Arc::clone(&conv_frames);
        let dropped_enc = Arc::clone(&dropped);
        let pool_cap = (worker_count + 2).max(4);
        workers.push(
            thread::Builder::new()
                .name("dpr-export-encode".into())
                .spawn(move || {
                    // 本线程每帧都会 attach JNI；退出时由 RAII guard detach，
                    // 避免反复导出累积线程 / ART 报 native thread exited without detaching（R08）。
                    let _detach = JniDetachGuard;
                    sched::pin_current(Role::Io);
                    let (lock, cv) = &*ready_enc;
                    let (mut enc_ms, mut last_conv_us, mut last_conv_frames, mut stat) = (0f64, 0u64, 0u64, 0u32);
                    loop {
                        let frame = {
                            let mut q = lock.lock().unwrap();
                            loop {
                                // 严格按 next_seq 取帧：多个转换 worker 并行，seq N+1 完全可能
                                // 比 N 先完成；以前"取当前最小 key"会把 N+1 先送进编码器，
                                // 紧接着再送 N，PTS 倒序（编码器 / MediaMuxer 行为不可控）。
                                // 丢掉的帧（worker 或 GL 线程）会写入 None 墓碑，next_seq
                                // 遇到墓碑直接跨过去，既保序又不会被空洞卡死。
                                let want = q.next_seq;
                                match q.frames.remove(&want) {
                                    Some(Some(f)) => {
                                        q.next_seq = want + 1;
                                        q.ready_bytes = q.ready_bytes.saturating_sub(f.yuv.len());
                                        break Some(f);
                                    }
                                    Some(None) => {
                                        q.next_seq = want + 1;
                                        continue;
                                    }
                                    None => {}
                                }
                                // 所有 worker 都已退出：兜底跳过任何没有墓碑的缺口
                                // （理论上不会发生），把还在队列里的帧按序排空。
                                if remaining_enc.load(Ordering::Acquire) == 0 {
                                    if let Some((&k, _)) = q.frames.iter().next() {
                                        q.next_seq = k;
                                        continue;
                                    }
                                    break None;
                                }
                                q = cv.wait(q).unwrap();
                            }
                        };
                        let Some(ReadyFrame { yuv, seq, total }) = frame else { break };
                        let t0 = std::time::Instant::now();
                        export_frame_to_java(&yuv, seq, total);
                        enc_ms += t0.elapsed().as_secs_f64() * 1000.;
                        {
                            let mut q = lock.lock().unwrap();
                            if q.yuv_pool.len() < pool_cap {
                                q.yuv_pool.push(yuv);
                            }
                            cv.notify_all();
                        }
                        stat += 1;
                        // 排空尾帧期间不再打性能统计，免得 export done 之后还刷「convert 0.0ms」。
                        if stat % 120 == 0 && remaining_enc.load(Ordering::Acquire) > 0 {
                            let c_us = conv_us_enc.load(Ordering::Relaxed).saturating_sub(last_conv_us);
                            let c_n = conv_frames_enc.load(Ordering::Relaxed).saturating_sub(last_conv_frames);
                            // 转换是多线程并行的，这里报的是「总 CPU 时间 / 帧」，不是墙钟耗时。
                            crate::log_error(&format!(
                                "export worker: convert {:.1}ms | jni+encode {:.1}ms (per frame) | dropped={}",
                                if c_n > 0 { c_us as f64 / c_n as f64 / 1000. } else { 0. },
                                enc_ms / 120.,
                                dropped_enc.load(Ordering::Relaxed),
                            ));
                            last_conv_us = conv_us_enc.load(Ordering::Relaxed);
                            last_conv_frames = conv_frames_enc.load(Ordering::Relaxed);
                            enc_ms = 0.;
                        }
                    }
                })
                .expect("spawn export encode thread"),
        );

        Self {
            width,
            height,
            fps,
            total_frames,
            frame: 0,
            emitted: 0,
            target,
            idle_rgba: None,
            dropped,
            ready,
            job_tx: Some(job_tx),
            buf_rx,
            workers,
        }
    }

    /// 当前帧的谱面时间（秒）。
    pub fn frame_time(&self) -> f64 {
        self.frame as f64 / self.fps.max(1.0)
    }

    fn take_rgba_buffer(&mut self) -> Vec<u8> {
        self.idle_rgba.take().unwrap_or_else(|| {
            self.buf_rx.try_recv().unwrap_or_else(|_| {
                vec![0u8; (self.width * self.height * 4) as usize]
            })
        })
    }

    fn emit_rgba(&mut self, rgba: Vec<u8>) {
        let seq = self.emitted;
        if let Some(tx) = &self.job_tx {
            // 阻塞发送：在途帧满时等转换 worker 取走任务；整条管线满时最终会等编码器，
            // 避免软件编码慢时静默丢帧。通道断开只在导出收尾发生，此时丢弃即可。
            let _ = tx.send(ConvertJob {
                rgba,
                seq,
                total: self.total_frames,
                width: self.width,
                height: self.height,
            });
        }
        self.emitted += 1;
    }

    /// 提交本帧的异步读回，并把已完成的在途帧按序投给转换 worker。
    /// 返回 `true` 表示渲染或读回还有帧未处理完。
    pub fn capture_frame(&mut self) -> bool {
        let (w, h) = (self.width as i32, self.height as i32);
        let id = internal_id(self.target);
        let ctx = unsafe { macroquad::window::get_internal_gl() }.quad_context;
        // 只提交 GPU -> CPU 拷贝，不等 GPU 排空：渲染线程立刻可以去画下一帧。
        // 行序与 GL 读回一致：第 0 行是画面底行。
        ctx.submit_render_target_readback(id, 0, 0, w, h);
        self.frame += 1;

        // 首帧预热：等一次让流水线灌满，之后稳态只做非阻塞 poll。
        if self.emitted == 0 {
            let mut buf = self.take_rgba_buffer();
            if ctx.wait_ready_readback_into(&mut buf) {
                self.emit_rgba(buf);
            } else {
                self.idle_rgba = Some(buf);
            }
        }
        loop {
            if self.emitted >= self.frame {
                break;
            }
            let mut buf = self.take_rgba_buffer();
            if !ctx.take_ready_readback_into(&mut buf) {
                self.idle_rgba = Some(buf);
                break;
            }
            self.emit_rgba(buf);
        }
        // 所有帧已渲染提交：排空读回流水线，保证 total_frames 帧全部入队后 finish()。
        if self.frame >= self.total_frames {
            while self.emitted < self.total_frames {
                let mut buf = self.take_rgba_buffer();
                if !ctx.wait_ready_readback_into(&mut buf) {
                    self.idle_rgba = Some(buf);
                    break;
                }
                self.emit_rgba(buf);
            }
        }
        self.frame < self.total_frames || self.emitted < self.total_frames
    }

    /// 等全部转换与编码线程处理完队列里的帧（导出结束 / 取消时调用）。
    pub fn finish(&mut self) {
        self.job_tx = None; // 关闭通道 → worker 的 recv 返回 Err → 自然退出 → 编码线程排空
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for ExportState {
    fn drop(&mut self) {
        self.finish();
    }
}

/// 把交错 f32 立体声采样写成 16-bit PCM 的 wav（导出时的打击音轨）。
///
/// 走 16-bit 而不是 f32：一条 4 分钟的片子 f32 单声道要 ~90MB，手机上没必要 ——
/// 打击音本身是短促的采样，16-bit 完全够。文件直接交给 ffmpeg 混音（见 `AudioMux`）。
pub fn write_pcm16_wav(path: &str, samples: &[f32], sample_rate: u32) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let channels: u16 = 2;
    let bits: u16 = 16;
    let data_len = (samples.len() * 2) as u32;
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data_len).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?; // fmt 块长度
    f.write_all(&1u16.to_le_bytes())?; // PCM
    f.write_all(&channels.to_le_bytes())?;
    f.write_all(&sample_rate.to_le_bytes())?;
    f.write_all(&(sample_rate * channels as u32 * (bits as u32 / 8)).to_le_bytes())?; // 字节率
    f.write_all(&(channels * bits / 8).to_le_bytes())?; // 块对齐
    f.write_all(&bits.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_len.to_le_bytes())?;
    let mut buf: Vec<u8> = Vec::with_capacity(8192);
    for s in samples {
        let v = (s.clamp(-1., 1.) * 32767.) as i16;
        buf.extend_from_slice(&v.to_le_bytes());
        if buf.len() >= 8192 {
            f.write_all(&buf)?;
            buf.clear();
        }
    }
    f.write_all(&buf)?;
    f.flush()
}

/// 拿到 RenderTarget 底层 FBO 的 GL id。
fn internal_id(target: RenderTarget) -> u32 {
    target.render_pass.gl_internal_id(unsafe { macroquad::window::get_internal_gl() }.quad_context)
}

// ─────────────────────────── 颜色转换（并行） ───────────────────────────

/// 一行 RGBA → 一行 Y（BT.601 全范围）的标量实现。
///
/// 定点写法 `(77R + 150G + 29B + 128) >> 8`：三项之和最大 `255 × 256 = 65280`，
/// 加 128 仍然塞得进 u16，所以整条链能在 u16 里跑完，不用转 f32；
/// 和浮点 `round(0.299R + 0.587G + 0.114B)` 的差最多 1 个色阶。
///
/// aarch64 上它同时是 NEON 版本的对照实现（见 [`check_neon`]）。
#[inline]
unsafe fn y_row_scalar(src: *const u8, dst: *mut u8, w: usize) {
    for col in 0..w {
        let p = src.add(col * 4);
        let (r, g, b) = (*p as u32, *p.add(1) as u32, *p.add(2) as u32);
        *dst.add(col) = ((77 * r + 150 * g + 29 * b + 128) >> 8) as u8;
    }
}

/// NEON 可用性：0 = 还没验过，1 = 通过（走 NEON），2 = 不一致（永久退回标量）。
#[cfg(target_arch = "aarch64")]
static NEON_OK: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn y_row(src: *const u8, dst: *mut u8, w: usize) {
    let mut state = NEON_OK.load(std::sync::atomic::Ordering::Relaxed);
    if state == 0 {
        state = check_neon();
    }
    if state == 1 {
        neon::y_row(src, dst, w);
    } else {
        y_row_scalar(src, dst, w);
    }
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
unsafe fn y_row(src: *const u8, dst: *mut u8, w: usize) {
    y_row_scalar(src, dst, w);
}

/// 第一次用 NEON 之前，拿 16 个像素和标量实现逐字节对一遍。
///
/// 指令语义（`vld4q_u8` 的解交错顺序、`vget_low/high` 与 `vcombine` 的配对）
/// 一旦理解错，成片会是整体变色 / 像素错行 —— 而这种错很难靠读代码发现。
/// 自检只要几微秒，换来的是「最差也只是慢，不会出一片绿」。
#[cfg(target_arch = "aarch64")]
fn check_neon() -> u8 {
    use std::sync::atomic::Ordering;
    let mut src = [0u8; 16 * 4];
    for i in 0..16usize {
        src[i * 4] = (i * 17) as u8;
        src[i * 4 + 1] = (255 - i * 13) as u8;
        src[i * 4 + 2] = (i * 7 + 9) as u8;
        src[i * 4 + 3] = 255;
    }
    let mut simd = [0u8; 16];
    let mut scalar = [0u8; 16];
    unsafe {
        neon::y_row(src.as_ptr(), simd.as_mut_ptr(), 16);
        y_row_scalar(src.as_ptr(), scalar.as_mut_ptr(), 16);
    }
    let ok = simd == scalar;
    NEON_OK.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
    if !ok {
        crate::log_error(&format!(
            "NEON y_row self-check FAILED (simd={simd:?} scalar={scalar:?})，本次导出退回标量转换"
        ));
    }
    if ok {
        1
    } else {
        2
    }
}

#[cfg(target_arch = "aarch64")]
mod neon {
    use core::arch::aarch64::*;

    /// 8 个像素的 Y（u16 中间值，还没右移）。
    #[inline]
    unsafe fn eight(r: uint8x8_t, g: uint8x8_t, b: uint8x8_t, bias: uint16x8_t) -> uint16x8_t {
        let acc = vaddq_u16(
            vaddq_u16(vmulq_n_u16(vmovl_u8(r), 77), vmulq_n_u16(vmovl_u8(g), 150)),
            vaddq_u16(vmulq_n_u16(vmovl_u8(b), 29), bias),
        );
        vshrq_n_u16::<8>(acc)
    }

    pub unsafe fn y_row(src: *const u8, dst: *mut u8, w: usize) {
        let bias = vdupq_n_u16(128);
        let mut col = 0usize;
        // 一次 16 像素：`vld4q_u8` 把 64 字节直接拆成 R/G/B/A 四个 u8x16。
        while col + 16 <= w {
            let px = vld4q_u8(src.add(col * 4));
            let lo = eight(vget_low_u8(px.0), vget_low_u8(px.1), vget_low_u8(px.2), bias);
            let hi = eight(vget_high_u8(px.0), vget_high_u8(px.1), vget_high_u8(px.2), bias);
            vst1q_u8(dst.add(col), vcombine_u8(vmovn_u16(lo), vmovn_u16(hi)));
            col += 16;
        }
        while col < w {
            let p = src.add(col * 4);
            let (r, g, b) = (*p as u32, *p.add(1) as u32, *p.add(2) as u32);
            *dst.add(col) = ((77 * r + 150 * g + 29 * b + 128) >> 8) as u8;
            col += 1;
        }
    }
}

/// 转换一对相邻的输出行（`row` 与 `row+1`）及其对应的一行交错 UV。
///
/// NV12 布局：Y 平面 `w*h` 字节，后面是交错的色度 `U,V,U,V…`（`w*h/2` 字节）。
/// 色度 2×2 下采样取均值，转换公式用 BT.601 全范围。
/// 串行与并行两条路径共用这一个实现，保证成片逐字节一致。
unsafe fn convert_2rows(rgba: *const u8, yuv: *mut u8, w: usize, h: usize, y_size: usize, row: usize) {
    // GL 读回的第 0 行是画面最底行 → 翻转成视频的顶行优先。
    let src0 = (h - 1 - row) * w * 4;
    let src1 = (h - 2 - row) * w * 4;
    let dst0 = row * w;
    let dst1 = (row + 1) * w;
    // 先把这两行的 Y 整行算完（aarch64 上是 NEON，一次 16 像素）。
    // 亮度占全部像素，是这趟转换最重的一段；单独成一行还能顺序写，
    // 比和色度挤在同一个 2×2 循环里更 cache 友好。色度用量化前的浮点 Y
    // 参与计算，避免 8-bit 回读误差。
    y_row(rgba.add(src0), yuv.add(dst0), w);
    y_row(rgba.add(src1), yuv.add(dst1), w);
    let uv_base = y_size + (row / 2) * w;

    for col in (0..w).step_by(2) {
        // 四个像素：上排两个、下排两个（源里是相邻两行同一列区间）
        let p00 = src0 + col * 4;
        let p01 = p00 + 4;
        let p10 = src1 + col * 4;
        let p11 = p10 + 4;

        // 色度用量化前的浮点 Y（与 y_row 同一系数），避免从 8-bit Y 平面回读
        // 带来的暗部 / 高饱和边缘色度误差（R31）。
        let yf = |p: usize| unsafe {
            (77.0 * *rgba.add(p) as f32
                + 150.0 * *rgba.add(p + 1) as f32
                + 29.0 * *rgba.add(p + 2) as f32
                + 128.0) / 256.0
        };
        let (r00, r01, r10, r11) = (
            *rgba.add(p00) as f32,
            *rgba.add(p01) as f32,
            *rgba.add(p10) as f32,
            *rgba.add(p11) as f32,
        );
        let (b00, b01, b10, b11) = (
            *rgba.add(p00 + 2) as f32,
            *rgba.add(p01 + 2) as f32,
            *rgba.add(p10 + 2) as f32,
            *rgba.add(p11 + 2) as f32,
        );
        let (y00, y01, y10, y11) = (yf(p00), yf(p01), yf(p10), yf(p11));

        // 2×2 下采样取均值，BT.601 全范围（和原来的公式同一个常数）
        let u = ((b00 - y00) + (b01 - y01) + (b10 - y10) + (b11 - y11))
            * (0.564 / 4.)
            + 128.;
        let v = ((r00 - y00) + (r01 - y01) + (r10 - y10) + (r11 - y11))
            * (0.713 / 4.)
            + 128.;
        let uv_col = col; // 交错：U 在 col、V 在 col+1
        *yuv.add(uv_base + uv_col) = u.round().clamp(0., 255.) as u8;
        *yuv.add(uv_base + uv_col + 1) = v.round().clamp(0., 255.) as u8;
    }
}

/// 单线程整帧转换：多 worker 管线里每个 worker 各转一帧时使用，避免嵌套 rayon 抢池。
fn rgba_to_nv12_flipped_serial(rgba: &[u8], yuv: &mut [u8], w: u32, h: u32) {
    let (w, h) = (w as usize, h as usize);
    let y_size = w * h;
    unsafe {
        let src = rgba.as_ptr();
        let dst = yuv.as_mut_ptr();
        let mut row = 0;
        while row + 1 < h {
            convert_2rows(src, dst, w, h, y_size, row);
            row += 2;
        }
        if row < h {
            y_row(src.add((h - 1 - row) * w * 4), dst.add(row * w), w);
        }
    }
}

/// RGBA（GL 读回，行序自下而上）→ NV12（行序自上而下），按 2 行块交给 rayon 并行。
/// 只在「单转换 worker」（核心数少）时使用；并行度取大核池大小而非全机核心数。
fn rgba_to_nv12_flipped_parallel(rgba: &[u8], yuv: &mut [u8], w: u32, h: u32) {
    let (w, h) = (w as usize, h as usize);
    let num_threads = rayon::current_num_threads().max(1);
    // 按 2 行一组分块，保证 2×2 色度块不跨线程。
    let total_pairs = h / 2;
    let pairs_per_thread = (total_pairs + num_threads - 1) / num_threads;
    let rows_per_chunk = (pairs_per_thread * 2).max(2);

    // 各线程写入的行范围不重叠：Y 平面按行独立，色度按 2 行块独立。
    // 用 usize 传指针地址绕开 `*const u8: !Send` 的限制。
    let rgba_addr = rgba.as_ptr() as usize;
    let yuv_addr = yuv.as_mut_ptr() as usize;

    // 复用 rayon 全局线程池；原先每帧 thread::scope + spawn 最多 8 条 OS 线程（R22）。
    rayon::scope(|s| {
        for chunk_start in (0..h).step_by(rows_per_chunk) {
            let chunk_end = (chunk_start + rows_per_chunk).min(h);
            s.spawn(move |_| {
                let rgba = rgba_addr as *const u8;
                let yuv = yuv_addr as *mut u8;
                let mut row = chunk_start;
                while row + 1 < chunk_end {
                    unsafe { convert_2rows(rgba, yuv, w, h, w * h, row) };
                    row += 2;
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_and_parallel_match() {
        let (w, h) = (32usize, 16usize);
        let mut rgba = vec![0u8; w * h * 4];
        for i in 0..rgba.len() {
            rgba[i] = ((i * 37 + i / 4 * 11) % 251) as u8;
        }
        let mut a = vec![0u8; w * h * 3 / 2];
        let mut b = vec![0u8; w * h * 3 / 2];
        rgba_to_nv12_flipped_serial(&rgba, &mut a, w as u32, h as u32);
        rgba_to_nv12_flipped_parallel(&rgba, &mut b, w as u32, h as u32);
        assert_eq!(a, b);
    }
}

// ─────────────────────────── JNI 回调 ───────────────────────────

/// 导出转换线程退出时 detach 当前线程，配对每次 `attach_jni_env()`。
struct JniDetachGuard;

impl Drop for JniDetachGuard {
    fn drop(&mut self) {
        unsafe {
            let vm = ndk_context::android_context().vm() as *mut ndk_sys::JavaVM;
            if !vm.is_null() {
                if let Some(detach) = (**vm).DetachCurrentThread {
                    detach(vm);
                }
            }
        }
    }
}

/// 一次导出的帧数据送到 Kotlin：`onExportFrame(ByteBuffer yuv, int frame, int total)`。
fn export_frame_to_java(yuv: &[u8], frame: u32, total: u32) {
    unsafe {
        let env = miniquad::native::attach_jni_env();
        if env.is_null() {
            return;
        }
        let ctx = ndk_context::android_context().context();
        if ctx.is_null() {
            return;
        }
        let class = ((**env).GetObjectClass.unwrap())(env, ctx as jobject);
        if class.is_null() {
            return;
        }
        let mid = ((**env).GetMethodID.unwrap())(
            env,
            class,
            b"onExportFrame\0".as_ptr() as _,
            b"(Ljava/nio/ByteBuffer;II)V\0".as_ptr() as _,
        );
        if mid.is_null() {
            ((**env).DeleteLocalRef.unwrap())(env, class);
            return;
        }
        // 零拷贝：把 Rust 的 NV12 缓冲包成 DirectByteBuffer 直接交给 Java/MediaCodec，
        // 不再每帧 NewByteArray(12.4MB) + SetByteArrayRegion 复制一份。
        // 只要 onExportFrame 在返回前同步消费完（VideoEncoder.feedFrame 正是如此），
        // Rust 侧在这之后把 yuv 归还缓冲池就是安全的。
        let buf = ((**env).NewDirectByteBuffer.unwrap())(
            env,
            yuv.as_ptr() as *mut c_void,
            yuv.len() as i64,
        );
        if buf.is_null() {
            ((**env).DeleteLocalRef.unwrap())(env, class);
            return;
        }
        ((**env).CallVoidMethod.unwrap())(env, ctx as jobject, mid, buf, frame as jint, total as jint);
        // Java 侧万一抛了异常：不能把 pending exception 留在这条复用的编码线程上，
        // 否则下一次 JNI 调用会直接 JNI DETECTED ERROR；清掉并记日志，按丢帧继续。
        if let Some(check) = (**env).ExceptionCheck {
            if check(env) != 0 {
                crate::log_error("onExportFrame threw on Java side (frame dropped)");
                crate::clear_exception(env);
            }
        }
        ((**env).DeleteLocalRef.unwrap())(env, buf);
        ((**env).DeleteLocalRef.unwrap())(env, class);
    }
}

/// 导出结束 / 出错 → `onExportDone(String reason)`，reason 为空串表示正常完成。
pub fn export_done_to_java(reason: &str) {
    unsafe {
        let env = miniquad::native::attach_jni_env();
        if env.is_null() {
            return;
        }
        let ctx = ndk_context::android_context().context();
        if ctx.is_null() {
            return;
        }
        let class = ((**env).GetObjectClass.unwrap())(env, ctx as jobject);
        if class.is_null() {
            return;
        }
        let mid = ((**env).GetMethodID.unwrap())(
            env,
            class,
            b"onExportDone\0".as_ptr() as _,
            b"(Ljava/lang/String;)V\0".as_ptr() as _,
        );
        if mid.is_null() {
            ((**env).DeleteLocalRef.unwrap())(env, class);
            return;
        }
        let s = to_jstring_with(env, reason);
        ((**env).CallVoidMethod.unwrap())(env, ctx as jobject, mid, s);
        if let Some(check) = (**env).ExceptionCheck {
            if check(env) != 0 {
                crate::log_error("onExportDone threw on Java side");
                crate::clear_exception(env);
            }
        }
        ((**env).DeleteLocalRef.unwrap())(env, s as jobject);
        ((**env).DeleteLocalRef.unwrap())(env, class);
    }
}

use ndk_sys::{jint, jobject};
