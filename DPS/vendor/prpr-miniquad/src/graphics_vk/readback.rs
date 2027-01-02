//! Pipelined GPU -> CPU texture readback.
//!
//! The previous implementation allocated a fresh MAP_READ buffer, submitted a
//! copy and called `device.poll(Maintain::Wait)` for every frame. Waiting for
//! the whole queue to drain serialises rendering and readback and destroys the
//! export pipeline (especially after replacing the GL 5-PBO rotation).
//!
//! Here a small ring of reusable staging buffers is kept in flight. Submitting
//! frame N returns immediately; the CPU picks up the oldest completed frame
//! with `device.poll(Maintain::Poll)` (never `Wait`), so the GPU can already be
//! rendering frame N+1 while the CPU converts frame N-1. Completed buffers stay
//! mapped until `take_ready_into` copies them into the caller's recycled RGBA
//! vector, so steady-state export performs zero per-frame heap allocations.

use super::align256;
use std::collections::VecDeque;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

struct Slot {
    buffer: wgpu::Buffer,
    size: u64,
}

struct Pending {
    buffer: wgpu::Buffer,
    size: u64,
    width: u32,
    height: u32,
    padded: u32,
    rx: mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
}

enum ReadyFrame {
    Mapped(Pending),
    Zeros(usize),
}

pub(crate) struct ReadbackRing {
    free: Vec<Slot>,
    pending: VecDeque<Pending>,
    /// Completed frames in submission order. Mapped buffers stay mapped until
    /// consumed so extraction can write straight into a caller-owned Vec.
    ready: VecDeque<ReadyFrame>,
    max_in_flight: usize,
}

impl ReadbackRing {
    pub fn new(max_in_flight: usize) -> Self {
        Self {
            free: Vec::new(),
            pending: VecDeque::new(),
            ready: VecDeque::new(),
            max_in_flight: max_in_flight.max(1),
        }
    }

    fn acquire(&mut self, device: &wgpu::Device, size: u64) -> Slot {
        // Best fit among reusable buffers to avoid pinning a huge 4K buffer
        // for a small snapshot.
        let mut best: Option<usize> = None;
        for (i, slot) in self.free.iter().enumerate() {
            if slot.size >= size && best.map(|b| slot.size < self.free[b].size).unwrap_or(true) {
                best = Some(i);
            }
        }
        if let Some(i) = best {
            return self.free.remove(i);
        }
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dpr-vk-readback-ring"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Slot { buffer, size }
    }

    fn recycle(&mut self, buffer: wgpu::Buffer, size: u64) {
        if self.free.len() < self.max_in_flight + 1 {
            self.free.push(Slot { buffer, size });
        }
    }

    /// Drain every completed map_async callback without blocking, preserving
    /// strict submission order (the encoding side relies on frame order).
    fn collect(&mut self, device: &wgpu::Device) {
        device.poll(wgpu::Maintain::Poll);
        loop {
            let status = match self.pending.front() {
                Some(p) => p.rx.try_recv(),
                None => break,
            };
            match status {
                Ok(Ok(())) => {
                    let p = self.pending.pop_front().unwrap();
                    self.ready.push_back(ReadyFrame::Mapped(p));
                }
                Ok(Err(err)) => {
                    eprintln!("[wgpu] readback map failed: {err:?}");
                    // Do not recycle a buffer whose map failed; it may be in an
                    // undefined mapped state.
                    let p = self.pending.pop_front().unwrap();
                    self.ready.push_back(ReadyFrame::Zeros((p.width * p.height * 4) as usize));
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let p = self.pending.pop_front().unwrap();
                    self.ready.push_back(ReadyFrame::Zeros((p.width * p.height * 4) as usize));
                }
            }
        }
    }

    /// Non-blocking: copies the oldest completed frame into `out` if ready.
    pub fn take_ready_into(&mut self, device: &wgpu::Device, out: &mut Vec<u8>) -> bool {
        self.collect(device);
        let Some(frame) = self.ready.pop_front() else { return false; };
        match frame {
            ReadyFrame::Mapped(p) => {
                extract_rgba_into(&p.buffer, p.width, p.height, p.padded, out);
                p.buffer.unmap();
                self.recycle(p.buffer, p.size);
            }
            ReadyFrame::Zeros(len) => {
                out.clear();
                out.resize(len, 0);
            }
        }
        true
    }

    /// Non-blocking convenience wrapper for callers without a reusable buffer.
    pub fn take_ready(&mut self, device: &wgpu::Device) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        if self.take_ready_into(device, &mut out) { Some(out) } else { None }
    }

    /// Wait for the oldest in-flight readback only, then return its frame.
    /// Used for pipeline warm-up and end-of-export drain, never in steady state.
    pub fn wait_ready_into(&mut self, device: &wgpu::Device, out: &mut Vec<u8>) -> bool {
        if self.take_ready_into(device, out) {
            return true;
        }
        let start = Instant::now();
        while self.pending.front().is_some() {
            // Poll rather than Maintain::Wait: Wait would stall on unrelated
            // in-flight render passes instead of just this readback.
            device.poll(wgpu::Maintain::Poll);
            if self.take_ready_into(device, out) {
                return true;
            }
            if start.elapsed() > Duration::from_millis(8) {
                break;
            }
            thread::yield_now();
        }
        // Fallback for a genuinely stuck driver: device must be polled for the
        // map_async callback to fire, so a bounded full wait is the only option.
        if self.pending.front().is_some() {
            device.poll(wgpu::Maintain::Wait);
        }
        self.take_ready_into(device, out)
    }

    pub fn wait_ready(&mut self, device: &wgpu::Device) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        if self.wait_ready_into(device, &mut out) { Some(out) } else { None }
    }

    /// Submit one texture readback; returns immediately after queue.submit.
    pub fn submit(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> bool {
        self.collect(device);
        let (x, y, w, h) = if x >= 0 && y >= 0 && w > 0 && h > 0 {
            (x as u32, y as u32, w as u32, h as u32)
        } else {
            self.ready.push_back(ReadyFrame::Zeros(0));
            return false;
        };
        let padded = align256(w as usize * 4) as u32;
        let size = padded as u64 * h as u64;
        if self.pending.len() >= self.max_in_flight {
            let mut scratch = Vec::new();
            let _ = self.wait_ready_into(device, &mut scratch);
        }
        let slot = self.acquire(device, size);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("dpr-vk-readback-enc"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::ImageCopyTexture {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::ImageCopyBuffer {
                buffer: &slot.buffer,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit(Some(encoder.finish()));
        let (tx, rx) = mpsc::channel();
        slot.buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        self.pending.push_back(Pending {
            buffer: slot.buffer,
            size: slot.size,
            width: w,
            height: h,
            padded,
            rx,
        });
        true
    }
}

fn extract_rgba_into(buffer: &wgpu::Buffer, width: u32, height: u32, padded: u32, out: &mut Vec<u8>) {
    let row_bytes = width as usize * 4;
    let padded = padded as usize;
    out.clear();
    out.resize(row_bytes * height as usize, 0);
    let view = buffer.slice(..).get_mapped_range();
    if padded == row_bytes {
        out.copy_from_slice(&view[..]);
    } else {
        for y in 0..height as usize {
            let src = y * padded;
            out[y * row_bytes..(y + 1) * row_bytes]
                .copy_from_slice(&view[src..src + row_bytes]);
        }
    }
}
