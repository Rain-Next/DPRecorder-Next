//! iOS implementation, originally a mix between sokol_app's objective C code and
//! Makepad's platform implementation.
//!
//! Rendering uses wgpu's Metal backend through a `UIView` backed by
//! `CAMetalLayer`; a `CADisplayLink` drives the event loop.
//!
//! iPadOS 台前调度（Stage Manager）：`UIApplicationSceneManifest` 开启多 Scene，
//! 每个 `UIWindowScene` 拥有独立 `UIWindow` / `QuadMetalView` / `GraphicsContext`
//! 和独立的 NSThread + NSRunLoop + CADisplayLink。这样 dps/dps-ui 里所有
//! `thread_local!` 状态（纹理、字体图集、UI 音频、上下文）天然按窗口隔离，
//! 无需大改引擎单例；主/副窗口在 Rust 侧做进程内时刻同步。
//!
//! iPhone 刘海 / 灵动岛 / Home Indicator：Metal 视图被约束在根控制器的
//! `safeAreaInsets` 内，窗口背景为黑色；渲染与触摸坐标都是安全区局部坐标。

use {
    crate::{
        conf::Conf,
        event::{EventHandler, TouchPhase},
        fs,
        native::{
            apple::{
                apple_util::{self, *},
                frameworks::{self, *},
            },
            NativeDisplayData,
        },
        Context, GraphicsContext,
    },
    raw_window_handle::{
        RawDisplayHandle, RawWindowHandle, UiKitDisplayHandle, UiKitWindowHandle,
    },
    std::{
        ffi::c_void,
        sync::{Arc, Mutex},
    },
};

/// 与 `macroquad::MAX_IOS_SCENES` 保持一致：0 = 游玩主窗口，1 = 预览副窗口。
pub const MAX_IOS_SCENES: usize = 4;
pub const SCENE_ROLE_KEY: &str = "dpr_scene_role";

pub static VIEW_CTRL_OBJ: Mutex<usize> = Mutex::new(0);
static VIEWS: Mutex<[usize; MAX_IOS_SCENES]> = Mutex::new([0; MAX_IOS_SCENES]);
static VIEW_CTRLS: Mutex<[usize; MAX_IOS_SCENES]> = Mutex::new([0; MAX_IOS_SCENES]);
static PAYLOADS: Mutex<[usize; MAX_IOS_SCENES]> = Mutex::new([0; MAX_IOS_SCENES]);
static SAFE_SIZES: Mutex<[(i32, i32); MAX_IOS_SCENES]> = Mutex::new([(0, 0); MAX_IOS_SCENES]);
static RUNNING: Mutex<[bool; MAX_IOS_SCENES]> = Mutex::new([false; MAX_IOS_SCENES]);
static THREADS: Mutex<[usize; MAX_IOS_SCENES]> = Mutex::new([0; MAX_IOS_SCENES]);
static SESSION_SLOTS: Mutex<std::collections::HashMap<usize, usize>> =
    Mutex::new(std::collections::HashMap::new());
static TOUCH_QUEUES: Mutex<[Vec<QueuedTouch>; MAX_IOS_SCENES]> =
    Mutex::new([Vec::new(), Vec::new(), Vec::new(), Vec::new()]);
static PAUSE_RESUME_LISTENER: Mutex<Option<fn(bool)>> = Mutex::new(None);
static SET_ACTIVE_SCENE: Mutex<Option<fn(usize)>> = Mutex::new(None);
static SCENE_REMOVER: Mutex<Option<fn(usize)>> = Mutex::new(None);
static LAYOUT_HOOK: Mutex<Option<fn(usize)>> = Mutex::new(None);
std::thread_local! {
    static CURRENT_SLOT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

extern "C" {
    fn CFRunLoopGetCurrent() -> *mut c_void;
    fn CFRunLoopStop(rl: *mut c_void);
}

#[derive(Clone, Copy)]
struct QueuedTouch {
    phase: TouchPhase,
    id: u64,
    x: f32,
    y: f32,
    timestamp: f64,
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

struct IosDisplay {
    data: NativeDisplayData,
    scale: f64,
    slot: usize,
}

impl crate::native::NativeDisplay for IosDisplay {
    fn screen_size(&self) -> (f32, f32) {
        (self.data.screen_width as _, self.data.screen_height as _)
    }
    fn dpi_scale(&self) -> f32 {
        self.data.dpi_scale
    }
    fn high_dpi(&self) -> bool {
        self.data.high_dpi
    }
    fn order_quit(&mut self) {
        self.data.quit_ordered = true;
    }
    fn request_quit(&mut self) {
        self.data.quit_requested = true;
    }
    fn cancel_quit(&mut self) {
        self.data.quit_requested = false;
    }

    fn set_cursor_grab(&mut self, _grab: bool) {}
    fn show_mouse(&mut self, _show: bool) {}
    fn set_mouse_cursor(&mut self, _cursor: crate::CursorIcon) {}
    fn set_window_size(&mut self, _new_width: u32, _new_height: u32) {}
    fn set_fullscreen(&mut self, _fullscreen: bool) {}
    fn clipboard_get(&mut self) -> Option<String> {
        unsafe {
            let pasteboard: ObjcId = msg_send![class!(UIPasteboard), generalPasteboard];
            let string: ObjcId = msg_send![pasteboard, string];
            if string.is_null() {
                return None;
            }
            let ptr: *const std::os::raw::c_char = msg_send![string, UTF8String];
            if ptr.is_null() {
                return None;
            }
            Some(std::ffi::CStr::from_ptr(ptr).to_string_lossy().into_owned())
        }
    }
    fn clipboard_set(&mut self, data: &str) {
        unsafe {
            let pasteboard: ObjcId = msg_send![class!(UIPasteboard), generalPasteboard];
            let string = apple_util::str_to_nsstring(data);
            let _: () = msg_send![pasteboard, setString: string];
        }
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn set_pause_resume_listener(&mut self, listener: fn(bool)) {
        *PAUSE_RESUME_LISTENER.lock().unwrap() = Some(listener);
    }
}

struct WindowPayload {
    display: IosDisplay,
    context: Option<GraphicsContext>,
    event_handler: Option<Box<dyn EventHandler>>,
    f: Option<Arc<dyn Fn(usize, &mut crate::Context) -> Box<dyn EventHandler>>>,
}
impl WindowPayload {
    pub fn context(&mut self) -> Option<(&mut Context, &mut dyn EventHandler)> {
        let a = self.context.as_mut()?;
        let event_handler = self.event_handler.as_deref_mut()?;
        Some((a.with_display(&mut self.display), event_handler))
    }
}

fn activate_scene(slot: usize) {
    CURRENT_SLOT.with(|it| it.set(slot));
    if let Some(func) = *SET_ACTIVE_SCENE.lock().unwrap() {
        func(slot);
    }
}

/// 仅在主线程调用：按 root 的 safeAreaInsets 把 Metal 视图缩到安全区，
/// 记录物理像素尺寸供渲染线程做 resize_event。
unsafe fn update_safe_area(slot: usize) {
    let ctrl = VIEW_CTRLS.lock().unwrap()[slot] as ObjcId;
    let view = VIEWS.lock().unwrap()[slot] as ObjcId;
    if ctrl.is_null() || view.is_null() {
        return;
    }
    let root: ObjcId = msg_send![ctrl, view];
    let bounds: NSRect = msg_send![root, bounds];
    let insets: UIEdgeInsets = msg_send![root, safeAreaInsets];
    let x = bounds.origin.x + insets.left;
    let y = bounds.origin.y + insets.top;
    let w = (bounds.size.width - insets.left - insets.right).max(1.);
    let h = (bounds.size.height - insets.top - insets.bottom).max(1.);
    let cur: NSRect = msg_send![view, frame];
    if (cur.origin.x - x).abs() > 0.01
        || (cur.origin.y - y).abs() > 0.01
        || (cur.size.width - w).abs() > 0.01
        || (cur.size.height - h).abs() > 0.01
    {
        let safe = NSRect {
            origin: NSPoint { x, y },
            size: frameworks::NSSize { width: w, height: h },
        };
        let _: () = msg_send![view, setFrame: safe];
    }
    let scale = {
        let payload = PAYLOADS.lock().unwrap()[slot] as *mut WindowPayload;
        if payload.is_null() {
            1.0
        } else {
            (*payload).display.scale
        }
    };
    SAFE_SIZES.lock().unwrap()[slot] = ((w * scale) as i32, (h * scale) as i32);
    if let Some(hook) = *LAYOUT_HOOK.lock().unwrap() {
        hook(slot);
    }
}

unsafe fn setup_context(payload: &mut WindowPayload, view: ObjcId) {
    let slot = payload.display.slot;
    activate_scene(slot);
    let view_ptr = view as *mut c_void;
    let raw_window = RawWindowHandle::UiKit(UiKitWindowHandle::new(
        std::ptr::NonNull::new(view_ptr).unwrap(),
    ));
    let raw_display = RawDisplayHandle::UiKit(UiKitDisplayHandle::new());
    let width = payload.display.data.screen_width.max(1) as u32;
    let height = payload.display.data.screen_height.max(1) as u32;
    payload.context = Some(GraphicsContext::new_wgpu(
        Some(raw_display),
        Some(raw_window),
        width,
        height,
    ));
    let f = payload.f.take().unwrap();
    payload.event_handler = Some(f(
        slot,
        payload
            .context
            .as_mut()
            .unwrap()
            .with_display(&mut payload.display),
    ));
}

pub fn define_metal_view() -> *const Class {
    let superclass = class!(UIView);
    let mut decl = ClassDecl::new("QuadMetalView", superclass).unwrap();

    extern "C" fn layer_class(_: &Class, _: Sel) -> *const Class {
        class!(CAMetalLayer) as *const Class
    }

    fn push_touches(this: &Object, touches: ObjcId, phase: TouchPhase) {
        let slot = unsafe { *this.get_ivar("scene_slot") };
        let scale = unsafe {
            let payload = PAYLOADS.lock().unwrap()[slot] as *mut WindowPayload;
            if payload.is_null() { 1.0 } else { (*payload).display.scale }
        };
        unsafe {
            let enumerator: ObjcId = msg_send![touches, objectEnumerator];
            let mut ios_touch: ObjcId;
            while {
                ios_touch = msg_send![enumerator, nextObject];
                ios_touch != nil
            } {
                let pos: NSPoint = msg_send![ios_touch, locationInView: this];
                let timestamp: f64 = msg_send![ios_touch, timestamp];
                TOUCH_QUEUES.lock().unwrap()[slot].push(QueuedTouch {
                    phase,
                    id: ios_touch as u64,
                    x: (pos.x * scale) as f32,
                    y: (pos.y * scale) as f32,
                    timestamp,
                });
            }
        }
    }

    extern "C" fn touches_began(this: &Object, _: Sel, touches: ObjcId, _: ObjcId) {
        push_touches(this, touches, TouchPhase::Started);
    }
    extern "C" fn touches_moved(this: &Object, _: Sel, touches: ObjcId, _: ObjcId) {
        push_touches(this, touches, TouchPhase::Moved);
    }
    extern "C" fn touches_ended(this: &Object, _: Sel, touches: ObjcId, _: ObjcId) {
        push_touches(this, touches, TouchPhase::Ended);
    }
    extern "C" fn touches_cancelled(this: &Object, _: Sel, touches: ObjcId, _: ObjcId) {
        push_touches(this, touches, TouchPhase::Cancelled);
    }

    unsafe {
        decl.add_class_method(
            sel!(layerClass),
            layer_class as extern "C" fn(&Class, Sel) -> *const Class,
        );
        decl.add_method(sel!(isOpaque), yes as extern "C" fn(&Object, Sel) -> BOOL);
        decl.add_method(
            sel!(touchesBegan: withEvent:),
            touches_began as extern "C" fn(&Object, Sel, ObjcId, ObjcId),
        );
        decl.add_method(
            sel!(touchesMoved: withEvent:),
            touches_moved as extern "C" fn(&Object, Sel, ObjcId, ObjcId),
        );
        decl.add_method(
            sel!(touchesEnded: withEvent:),
            touches_ended as extern "C" fn(&Object, Sel, ObjcId, ObjcId),
        );
        decl.add_method(
            sel!(touchesCancelled: withEvent:),
            touches_cancelled as extern "C" fn(&Object, Sel, ObjcId, ObjcId),
        );
    }

    decl.add_ivar::<usize>("scene_slot");
    return decl.register();
}

pub fn define_view_controller() -> *const Class {
    let superclass = class!(UIViewController);
    let mut decl = ClassDecl::new("QuadViewController", superclass).unwrap();
    extern "C" fn gesture(_: &Object, _: Sel) -> i32 {
        15
    }
    unsafe {
        decl.add_method(
            sel!(prefersStatusBarHidden),
            yes as extern "C" fn(&Object, Sel) -> BOOL,
        );
        decl.add_method(
            sel!(preferredScreenEdgesDeferringSystemGestures),
            gesture as extern "C" fn(&Object, Sel) -> i32,
        );
    }
    return decl.register();
}

/// 主线程轻量 CADisplayLink：每帧同步安全区尺寸与旋转 / 台前调度缩放。
fn define_layout_ticker() -> *const Class {
    let superclass = class!(NSObject);
    let mut decl = ClassDecl::new("QuadLayoutTicker", superclass).unwrap();
    extern "C" fn tick(this: &Object, _: Sel, _: ObjcId) {
        let slot = unsafe { *this.get_ivar("scene_slot") };
        unsafe { update_safe_area(slot) };
    }
    unsafe {
        decl.add_method(
            sel!(tick:),
            tick as extern "C" fn(&Object, Sel, ObjcId),
        );
    }
    decl.add_ivar::<usize>("scene_slot");
    return decl.register();
}

/// 每个 Scene 专属渲染线程：持有独立 NSRunLoop + CADisplayLink，
/// 因此 Rust 的 thread_local! 与 macroquad 槽位都按窗口隔离。
fn define_scene_runner() -> *const Class {
    let superclass = class!(NSObject);
    let mut decl = ClassDecl::new("QuadSceneRunner", superclass).unwrap();

    extern "C" fn run_scene(this: &Object, _: Sel) {
        let slot = unsafe { *this.get_ivar("scene_slot") };
        activate_scene(slot);
        unsafe {
            let pool: ObjcId = msg_send![class!(NSAutoreleasePool), alloc];
            let pool: ObjcId = msg_send![pool, init];
            let view = VIEWS.lock().unwrap()[slot] as ObjcId;
            let payload = PAYLOADS.lock().unwrap()[slot] as *mut WindowPayload;
            if !payload.is_null() && (*payload).event_handler.is_none() {
                setup_context(&mut *payload, view);
            }
            THREADS.lock().unwrap()[slot] =
                msg_send![class!(NSThread), currentThread] as usize;
            let link: ObjcId = msg_send![
                class!(CADisplayLink),
                displayLinkWithTarget: this as *const Object as ObjcId
                selector: sel!(drawFrame:)
            ];
            let _: () = msg_send![link, setPreferredFramesPerSecond: 120];
            let run_loop: ObjcId = msg_send![class!(NSRunLoop), currentRunLoop];
            let _: () = msg_send![
                link,
                addToRunLoop: run_loop
                forMode: frameworks::NSRunLoopCommonModes
            ];
            let _: () = msg_send![run_loop, run];
            let _: () = msg_send![pool, release];
            // 渲染线程退出后才释放 payload，避免 Scene 断开时的 use-after-free。
            if let Some(remover) = *SCENE_REMOVER.lock().unwrap() {
                remover(slot);
            }
            let ptr = PAYLOADS.lock().unwrap()[slot];
            if ptr != 0 {
                drop(Box::from_raw(ptr as *mut WindowPayload));
                PAYLOADS.lock().unwrap()[slot] = 0;
            }
        }
    }

    extern "C" fn draw_frame(this: &Object, _: Sel, link: ObjcId) {
        let slot = unsafe { *this.get_ivar("scene_slot") };
        activate_scene(slot);
        if !RUNNING.lock().unwrap()[slot] {
            unsafe {
                let _: () = msg_send![link, invalidate];
                CFRunLoopStop(CFRunLoopGetCurrent());
            }
            return;
        }
        unsafe {
            let payload = PAYLOADS.lock().unwrap()[slot] as *mut WindowPayload;
            if payload.is_null() {
                return;
            }
            let payload = &mut *payload;
            let (screen_width, screen_height) = SAFE_SIZES.lock().unwrap()[slot];
            if screen_width > 0
                && screen_height > 0
                && (payload.display.data.screen_width != screen_width
                    || payload.display.data.screen_height != screen_height)
            {
                payload.display.data.screen_width = screen_width;
                payload.display.data.screen_height = screen_height;
                if let Some((context, event_handler)) = payload.context() {
                    event_handler.resize_event(context, screen_width as _, screen_height as _);
                }
            }
            let touches: Vec<QueuedTouch> = std::mem::take(&mut TOUCH_QUEUES.lock().unwrap()[slot]);
            if let Some((context, event_handler)) = payload.context() {
                for touch in touches {
                    event_handler.touch_event(
                        context,
                        touch.phase,
                        touch.id,
                        touch.x,
                        touch.y,
                        touch.timestamp,
                    );
                }
                event_handler.update(context);
                event_handler.draw(context);
            }
        }
    }

    unsafe {
        decl.add_method(sel!(runScene), run_scene as extern "C" fn(&Object, Sel));
        decl.add_method(
            sel!(drawFrame:),
            draw_frame as extern "C" fn(&Object, Sel, ObjcId),
        );
    }
    decl.add_ivar::<usize>("scene_slot");
    return decl.register();
}

/// 为一个 UIScene 建立独立的 window / metal view / 渲染线程 / 主线程安全区同步。
unsafe fn attach_scene(
    scene: ObjcId,
    session: ObjcId,
    f: &Arc<dyn Fn(usize, &mut crate::Context) -> Box<dyn EventHandler>>,
) -> usize {
    let slot = (0..MAX_IOS_SCENES)
        .find(|s| PAYLOADS.lock().unwrap()[*s] == 0)
        .unwrap_or(1);

    let window_obj: ObjcId = msg_send![class!(UIWindow), alloc];
    let window_obj: ObjcId = msg_send![window_obj, initWithWindowScene: scene];
    let window_rect: NSRect = msg_send![window_obj, bounds];
    let main_screen: ObjcId = msg_send![class!(UIScreen), mainScreen];
    let screen_scale: f64 = msg_send![main_screen, scale];

    let container: ObjcId = msg_send![class!(UIView), alloc];
    let container: ObjcId = msg_send![container, initWithFrame: window_rect];
    let black: ObjcId = msg_send![class!(UIColor), blackColor];
    let _: () = msg_send![container, setBackgroundColor: black];

    let insets: UIEdgeInsets = msg_send![container, safeAreaInsets];
    let safe_rect = NSRect {
        origin: NSPoint {
            x: window_rect.origin.x + insets.left,
            y: window_rect.origin.y + insets.top,
        },
        size: frameworks::NSSize {
            width: (window_rect.size.width - insets.left - insets.right).max(1.),
            height: (window_rect.size.height - insets.top - insets.bottom).max(1.),
        },
    };
    let (screen_width, screen_height) = (
        (safe_rect.size.width * screen_scale) as i32,
        (safe_rect.size.height * screen_scale) as i32,
    );

    let payload = Box::new(WindowPayload {
        display: IosDisplay {
            data: NativeDisplayData {
                screen_width,
                screen_height,
                // iOS 始终按原生像素渲染：屏幕尺寸与触摸坐标都已经是物理像素，
                // 坐标缩放必须是 1.0，不能再乘一次 UIScreen.scale。
                dpi_scale: 1.0,
                high_dpi: true,
                ..Default::default()
            },
            scale: screen_scale,
            slot,
        },
        f: Some(f.clone()),
        event_handler: None,
        context: None,
    });
    let payload_ptr = Box::into_raw(payload) as *mut c_void;
    PAYLOADS.lock().unwrap()[slot] = payload_ptr as usize;
    SAFE_SIZES.lock().unwrap()[slot] = (screen_width, screen_height);
    RUNNING.lock().unwrap()[slot] = true;

    let view_obj: ObjcId = msg_send![define_metal_view(), alloc];
    let view_obj: ObjcId = msg_send![view_obj, initWithFrame: safe_rect];
    (*view_obj).set_ivar("scene_slot", slot);
    VIEWS.lock().unwrap()[slot] = view_obj as usize;

    let _: () = msg_send![view_obj, setContentScaleFactor: screen_scale];
    let _: () = msg_send![view_obj, setUserInteractionEnabled: YES];
    let _: () = msg_send![view_obj, setMultipleTouchEnabled: YES];
    let _: () = msg_send![view_obj, setOpaque: YES];
    let layer: ObjcId = msg_send![view_obj, layer];
    let _: () = msg_send![layer, setContentsScale: screen_scale];
    let _: () = msg_send![container, addSubview: view_obj];

    let view_ctrl_obj: ObjcId = msg_send![define_view_controller(), alloc];
    let view_ctrl_obj: ObjcId = msg_send![view_ctrl_obj, init];
    let _: () = msg_send![view_ctrl_obj, setView: container];
    let _: () = msg_send![window_obj, setRootViewController: view_ctrl_obj];
    let _: () = msg_send![window_obj, makeKeyAndVisible];
    let _: () = msg_send![
        view_ctrl_obj,
        setNeedsUpdateOfScreenEdgesDeferringSystemGestures
    ];
    VIEW_CTRLS.lock().unwrap()[slot] = view_ctrl_obj as usize;
    if !session.is_null() {
        SESSION_SLOTS.lock().unwrap().insert(session as usize, slot);
    }
    if slot == 0 {
        *VIEW_CTRL_OBJ.lock().unwrap() = view_ctrl_obj as usize;
    }

    // 主线程安全区同步（刘海、灵动岛、Home Indicator、台前调度缩放）。
    let ticker: ObjcId = msg_send![define_layout_ticker(), alloc];
    let ticker: ObjcId = msg_send![ticker, init];
    (*ticker).set_ivar("scene_slot", slot);
    let layout_link: ObjcId = msg_send![
        class!(CADisplayLink),
        displayLinkWithTarget: ticker
        selector: sel!(tick:)
    ];
    let main_loop: ObjcId = msg_send![class!(NSRunLoop), mainRunLoop];
    let _: () = msg_send![
        layout_link,
        addToRunLoop: main_loop
        forMode: frameworks::NSRunLoopCommonModes
    ];

    // 渲染线程：拥有自己的 RunLoop 与 CADisplayLink。
    let runner: ObjcId = msg_send![define_scene_runner(), alloc];
    let runner: ObjcId = msg_send![runner, init];
    (*runner).set_ivar("scene_slot", slot);
    let _: () = msg_send![
        class!(NSThread),
        detachNewThreadSelector: sel!(runScene)
        toTarget: runner
        withObject: nil
    ];
    slot
}

pub fn define_scene_delegate() -> *const Class {
    let superclass = class!(NSObject);
    let mut decl = ClassDecl::new("QuadSceneDelegate", superclass).unwrap();

    extern "C" fn will_connect_to_session(
        _: &Object,
        _: Sel,
        scene: ObjcId,
        session: ObjcId,
        _: ObjcId,
    ) {
        unsafe {
            let args = &*std::ptr::addr_of!(RUN_ARGS);
            attach_scene(scene, session, &args.as_ref().unwrap().0);
        }
    }

    extern "C" fn did_disconnect(_: &Object, _: Sel, scene: ObjcId) {
        unsafe {
            let session: ObjcId = msg_send![scene, session];
            if let Some(slot) = SESSION_SLOTS.lock().unwrap().remove(&(session as usize)) {
                // 只停这个 Scene 的渲染线程；上下文由该线程在退出时释放。
                RUNNING.lock().unwrap()[slot] = false;
                let thread = THREADS.lock().unwrap()[slot] as ObjcId;
                if !thread.is_null() {
                    let _: () = msg_send![thread, cancel];
                }
                VIEW_CTRLS.lock().unwrap()[slot] = 0;
                VIEWS.lock().unwrap()[slot] = 0;
                TOUCH_QUEUES.lock().unwrap()[slot].clear();
            }
        }
    }

    extern "C" fn did_become_active(_: &Object, _: Sel, _: ObjcId) {
        if let Some(func) = *PAUSE_RESUME_LISTENER.lock().unwrap() {
            func(false);
        }
    }

    extern "C" fn will_resign_active(_: &Object, _: Sel, _: ObjcId) {
        if let Some(func) = *PAUSE_RESUME_LISTENER.lock().unwrap() {
            func(true);
        }
    }

    unsafe {
        decl.add_method(
            sel!(scene: willConnectToSession: options:),
            will_connect_to_session
                as extern "C" fn(&Object, Sel, ObjcId, ObjcId, ObjcId),
        );
        decl.add_method(
            sel!(sceneDidDisconnect:),
            did_disconnect as extern "C" fn(&Object, Sel, ObjcId),
        );
        decl.add_method(
            sel!(sceneDidBecomeActive:),
            did_become_active as extern "C" fn(&Object, Sel, ObjcId),
        );
        decl.add_method(
            sel!(sceneWillResignActive:),
            will_resign_active as extern "C" fn(&Object, Sel, ObjcId),
        );
    }
    return decl.register();
}

pub fn define_app_delegate() -> *const Class {
    let superclass = class!(NSObject);
    let mut decl = ClassDecl::new("NSAppDelegate", superclass).unwrap();

    extern "C" fn did_finish_launching_with_options(
        _: &Object,
        _: Sel,
        _: ObjcId,
        _: ObjcId,
    ) -> BOOL {
        // Scene manifest 生效时，UIKit 会紧接着调用
        // `application:configurationForConnectingSceneSession:options:`。
        YES
    }

    extern "C" fn configuration_for_connecting_scene_session(
        _: &Object,
        _: Sel,
        _: ObjcId,
        _: ObjcId,
        options: ObjcId,
    ) -> ObjcId {
        unsafe {
            let role: ObjcId = msg_send![options, sceneSessionRole];
            let config: ObjcId = msg_send![class!(UISceneConfiguration), alloc];
            let config: ObjcId = msg_send![
                config,
                initWithName: apple_util::str_to_nsstring("Default Configuration")
                sessionRole: role
            ];
            let _: () = msg_send![config, setDelegateClass: define_scene_delegate()];
            let _: () = msg_send![config, autorelease];
            config
        }
    }

    extern "C" fn did_discard_scene_sessions(_: &Object, _: Sel, _: ObjcId, _: ObjcId) {}

    unsafe {
        decl.add_method(
            sel!(application: didFinishLaunchingWithOptions:),
            did_finish_launching_with_options
                as extern "C" fn(&Object, Sel, ObjcId, ObjcId) -> BOOL,
        );
        decl.add_method(
            sel!(application: configurationForConnectingSceneSession: options:),
            configuration_for_connecting_scene_session
                as extern "C" fn(&Object, Sel, ObjcId, ObjcId, ObjcId) -> ObjcId,
        );
        decl.add_method(
            sel!(application: didDiscardSceneSessions:),
            did_discard_scene_sessions as extern "C" fn(&Object, Sel, ObjcId, ObjcId),
        );
    }

    return decl.register();
}

/// 当前渲染线程所属的 Scene 槽位（0 = 游玩主窗口，1 = 预览副窗口）。
pub fn current_scene_slot() -> usize {
    CURRENT_SLOT.with(|it| it.get())
}

/// 在 iPadOS 台前调度里请求打开「预览副窗口」；iPhone 上系统不支持多 Scene，返回 false。
pub fn request_secondary_scene() -> bool {
    unsafe {
        let app: ObjcId = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return false;
        }
        let activity: ObjcId = msg_send![class!(NSUserActivity), alloc];
        let activity: ObjcId = msg_send![
            activity,
            initWithActivityType: apple_util::str_to_nsstring("app.DPRecorder.Next.preview")
        ];
        let dict: ObjcId = msg_send![
            class!(NSDictionary),
            dictionaryWithObject: apple_util::str_to_nsstring("secondary")
            forKey: apple_util::str_to_nsstring(SCENE_ROLE_KEY)
        ];
        let _: () = msg_send![activity, setUserInfo: dict];
        let ok: BOOL = msg_send![
            app,
            requestSceneSessionActivation: nil
            userActivity: activity
            options: nil
            errorHandler: 0 as ObjcId
        ];
        ok == YES
    }
}

/// 关掉预览副窗口（由主窗口的「关闭分屏」触发）。
pub fn close_secondary_scene() {
    unsafe {
        let app: ObjcId = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return;
        }
        let sessions: ObjcId = msg_send![app, openSessions];
        let count: usize = msg_send![sessions, count];
        for i in 0..count {
            let session: ObjcId = msg_send![sessions, objectAtIndex: i];
            let activity: ObjcId = msg_send![session, userActivity];
            if activity.is_null() {
                continue;
            }
            let info: ObjcId = msg_send![activity, userInfo];
            if info.is_null() {
                continue;
            }
            let value: ObjcId =
                msg_send![info, objectForKey: apple_util::str_to_nsstring(SCENE_ROLE_KEY)];
            if value.is_null() {
                continue;
            }
            if apple_util::nsstring_to_string(value) == "secondary" {
                let _: () = msg_send![
                    app,
                    requestSceneSessionDestruction: session
                    options: nil
                    errorHandler: 0 as ObjcId
                ];
            }
        }
    }
}

pub fn set_scene_activator(func: fn(usize)) {
    *SET_ACTIVE_SCENE.lock().unwrap() = Some(func);
}

pub fn set_scene_remover(func: fn(usize)) {
    *SCENE_REMOVER.lock().unwrap() = Some(func);
}

/// 主线程安全区变化时回调，供原生工具按钮重排。
pub fn set_layout_hook(func: fn(usize)) {
    *LAYOUT_HOOK.lock().unwrap() = Some(func);
}

pub fn view_controller_for_slot(slot: usize) -> usize {
    VIEW_CTRLS.lock().unwrap()[slot]
}

pub fn load_file<F: Fn(crate::fs::Response) + 'static>(path: &str, on_loaded: F) {
    // macroquad 的 `set_pc_assets_folder("assets")` 会把资源路径拼成
    // `assets/font.ttf` 这样的相对路径；NSBundle.pathForResource 不认识带 `/`
    // 的路径，导致中文/字体等所有资源在 iOS 上全部加载失败。这里改为相对
    // main bundle 的 resourcePath 拼接，能覆盖任意层级的子目录。
    let relative = path.trim_start_matches("./");
    let path_obj = std::path::Path::new(relative);
    let safe = !relative.is_empty()
        && !path_obj.is_absolute()
        && path_obj
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !safe {
        on_loaded(Err(fs::Error::IOSAssetNoSuchFile));
        return;
    }

    unsafe {
        let main_bundle: ObjcId = msg_send![class!(NSBundle), mainBundle];
        let resource_path: ObjcId = msg_send![main_bundle, resourcePath];
        if resource_path.is_null() {
            on_loaded(Err(fs::Error::IOSAssetNoSuchFile));
            return;
        }
        let relative = apple_util::str_to_nsstring(relative);
        let file_path: ObjcId = msg_send![resource_path, stringByAppendingPathComponent: relative];
        if file_path.is_null() {
            on_loaded(Err(fs::Error::IOSAssetNoSuchFile));
            return;
        }
        let file_data: ObjcId = msg_send![class!(NSData), dataWithContentsOfFile: file_path];
        if file_data.is_null() {
            on_loaded(Err(fs::Error::IOSAssetNoSuchFile));
            return;
        }
        let bytes: *mut u8 = msg_send![file_data, bytes];
        if bytes.is_null() {
            on_loaded(Err(fs::Error::IOSAssetNoData));
            return;
        }
        let length: usize = msg_send![file_data, length];
        let slice = std::slice::from_raw_parts(bytes, length);
        on_loaded(Ok(slice.to_vec()))
    }
}

// this is the way to pass argument to UiApplicationMain
static mut RUN_ARGS: Option<(
    Arc<dyn Fn(usize, &mut crate::Context) -> Box<dyn EventHandler>>,
    Conf,
)> = None;

pub unsafe fn run<F>(conf: Conf, f: F)
where
    F: 'static + FnOnce(&mut crate::Context) -> Box<dyn EventHandler>,
{
    let f = Mutex::new(Some(f));
    run_multi(
        conf,
        move |_slot, ctx| {
            let mut guard = f.lock().unwrap();
            guard.take().unwrap()(ctx)
        },
    );
}

/// 多 Scene 入口：`f(slot, ctx)` 在每次 UIWindowScene 连接时调用一次。
pub unsafe fn run_multi<F>(conf: Conf, f: F)
where
    F: 'static + Fn(usize, &mut Context) -> Box<dyn EventHandler>,
{
    RUN_ARGS = Some((Arc::new(f), conf));

    std::panic::set_hook(Box::new(|info| {
        let nsstring = apple_util::str_to_nsstring(&format!("{:?}", info));
        let _: () = frameworks::NSLog(nsstring);
    }));

    let argc = 1;
    let mut argv = b"Miniquad\0" as *const u8 as *mut i8;

    let class: ObjcId = msg_send!(define_app_delegate(), class);
    let class_string = frameworks::NSStringFromClass(class as _);

    UIApplicationMain(argc, &mut argv, nil, class_string);
}
