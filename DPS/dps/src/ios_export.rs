//! iOS 视频导出：用系统 ReplayKit 录制当前 Metal 画面与音频，
//! 停止后弹出系统自带的 RPPreviewViewController（可预览、保存到相册、分享）。
//!
//! 桌面端 DPR 用 `current_exe()` 拉起渲染子进程 + FFmpeg 编码；iOS 沙盒不允许
//! 启动任意子进程，也没有命令行 FFmpeg，因此改用平台原生录制框架实现等价的
//! 「游玩/预览录制成视频并导出」能力。

use crate::objc::*;
use anyhow::{anyhow, bail, Result};
use std::sync::atomic::{AtomicBool, Ordering};

static RECORDING: AtomicBool = AtomicBool::new(false);

fn recorder() -> ObjcId {
    unsafe { msg_send![class!(RPScreenRecorder), sharedRecorder] }
}

pub fn is_recording() -> bool {
    RECORDING.load(Ordering::SeqCst)
}

fn error_message(err: ObjcId) -> String {
    if err.is_null() {
        return String::new();
    }
    unsafe {
        let desc: *const NSString = msg_send![err, localizedDescription];
        if desc.is_null() {
            "未知错误".to_owned()
        } else {
            (*desc).as_str().to_owned()
        }
    }
}

pub fn start_recording() -> Result<()> {
    if RECORDING.swap(true, Ordering::SeqCst) {
        bail!("已经在录制中");
    }
    unsafe {
        let rec = recorder();
        if rec.is_null() {
            RECORDING.store(false, Ordering::SeqCst);
            bail!("此设备不支持 ReplayKit");
        }
        let available: BOOL = msg_send![rec, isAvailable];
        if available != YES {
            RECORDING.store(false, Ordering::SeqCst);
            bail!("ReplayKit 当前不可用（模拟器或系统限制）");
        }
        let block = ConcreteBlock::new(|err: ObjcId| {
            if !err.is_null() {
                RECORDING.store(false, Ordering::SeqCst);
                tracing::error!("[ios-export] start failed: {}", error_message(err));
            }
        })
        .copy();
        let _: () = msg_send![rec, startRecordingWithMicrophoneEnabled: NO handler: block];
    }
    Ok(())
}

/// 停止录制并把系统预览页（含保存到相册 / 分享）present 到指定窗口。
pub fn stop_recording(slot: usize) -> Result<()> {
    if !RECORDING.swap(false, Ordering::SeqCst) {
        bail!("当前没有正在进行的录制");
    }
    unsafe {
        let rec = recorder();
        let block = ConcreteBlock::new(move |preview: ObjcId, err: ObjcId| {
            if !err.is_null() {
                tracing::error!("[ios-export] stop failed: {}", error_message(err));
                return;
            }
            if preview.is_null() {
                return;
            }
            let ctrl = miniquad::native::ios::view_controller_for_slot(slot) as ObjcId;
            if !ctrl.is_null() {
                let _: () = msg_send![
                    ctrl,
                    presentViewController: preview
                    animated: YES
                    completion: 0 as ObjcId
                ];
            }
        })
        .copy();
        let _: () = msg_send![rec, stopRecordingWithHandler: block];
    }
    Ok(())
}

/// 切到后台/来电时系统可能自动结束录制，同步一下状态。
pub fn sync_recording_state() {
    unsafe {
        let rec = recorder();
        if rec.is_null() {
            RECORDING.store(false, Ordering::SeqCst);
            return;
        }
        let recording: BOOL = msg_send![rec, isRecording];
        if recording != YES {
            RECORDING.store(false, Ordering::SeqCst);
        }
    }
}

pub fn check_available() -> Result<()> {
    let rec = recorder();
    if rec.is_null() {
        return Err(anyhow!("此设备不支持 ReplayKit"));
    }
    let available: BOOL = unsafe { msg_send![rec, isAvailable] };
    if available != YES {
        bail!("ReplayKit 当前不可用");
    }
    Ok(())
}
