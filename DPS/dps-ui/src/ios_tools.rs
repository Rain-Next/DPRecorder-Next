//! iOS 原生工具面板（台前调度分窗口、文件导入/分享、日志）。
//!
//! iOS 沙盒不能像桌面端那样启动 `current_exe()` 子进程或调用外部 FFmpeg，
//! 因此所有 DPR 工具以原生 UIKit 面板 + Rust 库直调的方式实现：
//! 每个 UIWindowScene 的安全区右上角有一个「工具」按钮，点开是系统 Action Sheet。

use dps::objc::*;
use miniquad::native::apple::frameworks::{NSPoint, NSRect, NSSize};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Mutex,
};

/// 转谱工具的文件选择器是异步的：先记下选了哪一类，取到路径后再调 dpr-tools。
static PENDING_CONVERT_KIND: AtomicU8 = AtomicU8::new(255);

static TOOL_BUTTONS: Mutex<[usize; macroquad::MAX_IOS_SCENES]> =
    Mutex::new([0; macroquad::MAX_IOS_SCENES]);

fn ns(s: &str) -> ObjcId {
    unsafe { str_to_nsstring(s) }
}

fn define_tools_target() -> *const Class {
    use once_cell::sync::OnceCell;
    static TARGET_CLASS: OnceCell<*const Class> = OnceCell::new();
    *TARGET_CLASS.get_or_init(|| unsafe {
        let mut decl = ClassDecl::new("DprIosToolsTarget", class!(NSObject)).unwrap();
        extern "C" fn on_tap(_: &Object, _: Sel, sender: ObjcId) {
            unsafe {
                let tag: isize = msg_send![sender, tag];
                show_tools_sheet(tag.max(0) as usize);
            }
        }
        decl.add_method(sel!(onToolsTap:), on_tap as extern "C" fn(&Object, Sel, ObjcId));
        decl.register()
    })
}

static TARGET_OBJ: Mutex<usize> = Mutex::new(0);

fn target_obj() -> ObjcId {
    let mut guard = TARGET_OBJ.lock().unwrap();
    if *guard == 0 {
        unsafe {
            let cls = define_tools_target();
            let obj: ObjcId = msg_send![cls, alloc];
            let obj: ObjcId = msg_send![obj, init];
            *guard = obj as usize;
            return obj;
        }
    }
    *guard as ObjcId
}

/// 主线程：为 Scene 安装「工具」按钮并按 safeAreaInsets 定位。
pub fn sync_layout(slot: usize) {
    if slot >= macroquad::MAX_IOS_SCENES {
        return;
    }
    unsafe {
        let ctrl = miniquad::native::ios::view_controller_for_slot(slot) as ObjcId;
        if ctrl.is_null() {
            return;
        }
        let root: ObjcId = msg_send![ctrl, view];
        let bounds: NSRect = msg_send![root, bounds];
        let insets: UIEdgeInsets = msg_send![root, safeAreaInsets];
        let size = 44.0f64;
        let frame = NSRect {
            origin: NSPoint {
                x: bounds.origin.x + bounds.size.width - insets.right - size - 8.0,
                y: bounds.origin.y + insets.top + 8.0,
            },
            size: NSSize { width: size, height: size },
        };

        let mut buttons = TOOL_BUTTONS.lock().unwrap();
        let mut button = buttons[slot] as ObjcId;
        if button.is_null() {
            let btn: ObjcId = msg_send![class!(UIButton), alloc];
            let btn: ObjcId = msg_send![btn, initWithFrame: frame];
            let white: ObjcId = msg_send![class!(UIColor), whiteColor];
            let _: () = msg_send![btn, setTitle: ns("⋯") forState: 0u64];
            let _: () = msg_send![btn, setTitleColor: white forState: 0u64];
            let bg: ObjcId = msg_send![class!(UIColor), colorWithRed: 0.08f64 green: 0.08f64 blue: 0.10f64 alpha: 0.72f64];
            let _: () = msg_send![btn, setBackgroundColor: bg];
            let layer: ObjcId = msg_send![btn, layer];
            let _: () = msg_send![layer, setCornerRadius: 10.0f64];
            let _: () = msg_send![btn, setTag: slot as isize];
            let _: () = msg_send![btn, addTarget: target_obj() action: sel!(onToolsTap:) forControlEvents: 64u64];
            let _: () = msg_send![root, addSubview: btn];
            buttons[slot] = btn as usize;
            button = btn;
        }
        let cur: NSRect = msg_send![button, frame];
        if (cur.origin.x - frame.origin.x).abs() > 0.5
            || (cur.origin.y - frame.origin.y).abs() > 0.5
        {
            let _: () = msg_send![button, setFrame: frame];
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
struct UIEdgeInsets {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
}

unsafe impl Encode for UIEdgeInsets {
    fn encode() -> Encoding {
        unsafe {
            Encoding::from_str(&format!(
                "{{UIEdgeInsets={}{}{}{}}}",
                f64::encode(),
                f64::encode(),
                f64::encode(),
                f64::encode()
            ))
        }
    }
}

fn add_action(alert: ObjcId, title: &str, handler: impl Fn() + 'static) {
    unsafe {
        let block = ConcreteBlock::new(move |_: ObjcId| handler()).copy();
        let action: ObjcId = msg_send![
            class!(UIAlertAction),
            actionWithTitle: ns(title)
            style: 0u64
            handler: block
        ];
        let _: () = msg_send![alert, addAction: action];
    }
}

fn controller_for_slot(slot: usize) -> ObjcId {
    unsafe { miniquad::native::ios::view_controller_for_slot(slot) as ObjcId }
}

fn present_alert(alert: ObjcId, slot: usize) {
    unsafe {
        let ctrl = controller_for_slot(slot);
        if !ctrl.is_null() {
            let _: () = msg_send![ctrl, presentViewController: alert animated: YES completion: 0 as ObjcId];
        }
    }
}

pub fn share_path(path: &str, slot: usize) {
    unsafe {
        let url: ObjcId = msg_send![class!(NSURL), fileURLWithPath: ns(path)];
        let items: ObjcId = msg_send![class!(NSArray), arrayWithObject: url];
        let vc: ObjcId = msg_send![class!(UIActivityViewController), alloc];
        let vc: ObjcId = msg_send![vc, initWithActivityItems: items applicationActivities: nil];
        let ctrl = controller_for_slot(slot);
        if !ctrl.is_null() {
            let _: () = msg_send![ctrl, presentViewController: vc animated: YES completion: 0 as ObjcId];
        }
    }
}

fn documents_dir() -> Option<String> {
    unsafe {
        extern "C" {
            pub fn NSSearchPathForDirectoriesInDomains(
                directory: std::os::raw::c_ulong,
                domain_mask: std::os::raw::c_ulong,
                expand_tilde: bool,
            ) -> *mut NSArray<*mut NSString>;
        }
        let dirs = NSSearchPathForDirectoriesInDomains(5, 1, true) as ObjcId;
        let first: ObjcId = msg_send![dirs, firstObject];
        if first.is_null() {
            return None;
        }
        let s: &NSString = &*first;
        Some(s.as_str().to_owned())
    }
}

fn show_tools_sheet(slot: usize) {
    unsafe {
        let alert: ObjcId = msg_send![
            class!(UIAlertController),
            alertControllerWithTitle: ns("DPRecorder-Next 工具")
            message: ns("台前调度 / 文件 / 导出")
            preferredStyle: 0u64
        ];
        add_action(alert, "打开预览副窗口（台前调度）", || {
            if !miniquad::native::ios::request_secondary_scene() {
                dps::scene::show_message("此设备不支持多窗口，预览分屏需要 iPadOS 台前调度").ok();
            }
        });
        add_action(alert, "关闭预览副窗口", || {
            miniquad::native::ios::close_secondary_scene();
        });
        add_action(alert, "导入谱面 / 文件", || {
            // 复用主场景的导入 id，结果由 MainScene::update 的 take_file 直接消费。
            dps::scene::request_file("_import");
        });
        if dps::ios_export::is_recording() {
            add_action(alert, "停止录制并预览 / 导出视频", move || {
                if let Err(err) = dps::ios_export::stop_recording(slot) {
                    dps::scene::show_message(format!("停止录制失败：{err}")).error();
                }
            });
        } else {
            add_action(alert, "录制当前窗口视频", || {
                if let Err(err) = dps::ios_export::start_recording() {
                    dps::scene::show_message(format!("无法开始录制：{err}")).error();
                }
            });
        }
        if let Some(dir) = documents_dir() {
            add_action(alert, "分享 Documents 文件", move || {
                let url: ObjcId = msg_send![class!(NSURL), fileURLWithPath: ns(&dir)];
                let items: ObjcId = msg_send![class!(NSArray), arrayWithObject: url];
                let vc: ObjcId = msg_send![class!(UIActivityViewController), alloc];
                let vc: ObjcId = msg_send![vc, initWithActivityItems: items applicationActivities: nil];
                let ctrl = controller_for_slot(slot);
                if !ctrl.is_null() {
                    let _: () = msg_send![ctrl, presentViewController: vc animated: YES completion: 0 as ObjcId];
                }
            });
            add_action(alert, "分享运行日志", move || {
                let log = format!("{dir}/logs");
                let url: ObjcId = msg_send![class!(NSURL), fileURLWithPath: ns(&log)];
                let items: ObjcId = msg_send![class!(NSArray), arrayWithObject: url];
                let vc: ObjcId = msg_send![class!(UIActivityViewController), alloc];
                let vc: ObjcId = msg_send![vc, initWithActivityItems: items applicationActivities: nil];
                let ctrl = controller_for_slot(slot);
                if !ctrl.is_null() {
                    let _: () = msg_send![ctrl, presentViewController: vc animated: YES completion: 0 as ObjcId];
                }
            });
        }
        add_action(alert, "转谱工具（Berry / PJSK / Malody / Rizline）", move || {
            show_convert_kind_sheet(slot);
        });
        add_action(alert, "取消", || {});
        present_alert(alert, slot);
    }
}

fn show_convert_kind_sheet(slot: usize) {
    unsafe {
        let alert: ObjcId = msg_send![
            class!(UIAlertController),
            alertControllerWithTitle: ns("选择转谱来源")
            message: ns("复用桌面端 DPR 的纯 Rust 转谱核心")
            preferredStyle: 0u64
        ];
        let kinds = [
            (0u8, "Berry Melody (.txt)"),
            (1u8, "PJSK (.json)"),
            (2u8, "Malody (.mc)"),
            (3u8, "Rizline (.zip/.pez)"),
        ];
        for (code, title) in kinds {
            add_action(alert, title, move || {
                PENDING_CONVERT_KIND.store(code, Ordering::SeqCst);
                dps::scene::request_file("ios_tools_convert");
            });
        }
        add_action(alert, "取消", || {});
        present_alert(alert, slot);
    }
}

fn kind_of(code: u8) -> Option<dpr_tools::ToolKind> {
    match code {
        0 => Some(dpr_tools::ToolKind::Berry),
        1 => Some(dpr_tools::ToolKind::Pjsk),
        2 => Some(dpr_tools::ToolKind::Malody),
        3 => Some(dpr_tools::ToolKind::Rizline),
        _ => None,
    }
}

/// 由主循环在取到 UIDocumentPicker 结果后调用。
pub fn take_pending_convert() -> Option<(dpr_tools::ToolKind, String)> {
    let code = PENDING_CONVERT_KIND.load(Ordering::SeqCst);
    let kind = kind_of(code)?;
    let (id, path) = dps::scene::take_file()?;
    if id != "ios_tools_convert" {
        // 不是转谱选择器的结果，还回去给原来的调用方。
        dps::scene::return_file(id, path);
        return None;
    }
    PENDING_CONVERT_KIND.store(255, Ordering::SeqCst);
    Some((kind, path))
}

pub fn handle_convert_picked(kind: dpr_tools::ToolKind, path: String, slot: usize) {
    let summary = match dpr_tools::probe_summary(kind, std::path::Path::new(&path)) {
        Ok(s) => s,
        Err(err) => {
            dps::scene::show_message(format!("识别失败：{err}")).error();
            return;
        }
    };
    unsafe {
        let alert: ObjcId = msg_send![
            class!(UIAlertController),
            alertControllerWithTitle: ns(format!("{} 转谱", kind.label()).as_str())
            message: ns(&summary)
            preferredStyle: 1u64
        ];
        let out_path = path.clone();
        add_action(alert, "转换第 1 张并分享", move || {
            let home = documents_dir().unwrap_or_else(|| ".".to_owned());
            match dpr_tools::convert_default(kind, std::path::Path::new(&out_path), 0, std::path::Path::new(&home)) {
                Ok(out) => share_path(&out, slot),
                Err(err) => dps::scene::show_message(format!("转换失败：{err}")).error(),
            }
        });
        add_action(alert, "取消", || {});
        present_alert(alert, slot);
    }
}

pub fn install() {
    miniquad::native::ios::set_layout_hook(sync_layout);
}
