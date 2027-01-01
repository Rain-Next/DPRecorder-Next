//! iOS implementation, originally a mix between sokol_app's objective C code and
//! Makepad's platform implementation.
//!
//! Rendering uses wgpu's Metal backend through a `UIView` backed by
//! `CAMetalLayer`; a `CADisplayLink` drives the event loop on the main thread.
//!
use {
    crate::{
        conf::Conf,
        event::{EventHandler, MouseButton},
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
    std::{ffi::c_void, sync::Mutex},
};

pub static VIEW_CTRL_OBJ: Mutex<usize> = Mutex::new(0);
static DISPLAY_LINK_OBJ: Mutex<usize> = Mutex::new(0);
static PAUSE_RESUME_LISTENER: Mutex<Option<fn(bool)>> = Mutex::new(None);

struct IosDisplay {
    data: NativeDisplayData,
    scale: f64,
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
    f: Option<Box<dyn 'static + FnOnce(&mut crate::Context) -> Box<dyn EventHandler>>>,
}
impl WindowPayload {
    pub fn context(&mut self) -> Option<(&mut Context, &mut dyn EventHandler)> {
        let a = self.context.as_mut()?;
        let event_handler = self.event_handler.as_deref_mut()?;

        Some((a.with_display(&mut self.display), event_handler))
    }
}

fn get_window_payload(this: &Object) -> &mut WindowPayload {
    unsafe {
        let ptr: *mut c_void = *this.get_ivar("display_ptr");
        &mut *(ptr as *mut WindowPayload)
    }
}

unsafe fn setup_context(payload: &mut WindowPayload, view: ObjcId) {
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
    payload.event_handler = Some(f(payload
        .context
        .as_mut()
        .unwrap()
        .with_display(&mut payload.display)));
}

pub fn define_metal_view() -> *const Class {
    let superclass = class!(UIView);
    let mut decl = ClassDecl::new("QuadMetalView", superclass).unwrap();

    use crate::event::TouchPhase;

    extern "C" fn layer_class(_: &Class, _: Sel) -> *const Class {
        class!(CAMetalLayer) as *const Class
    }

    extern "C" fn draw_frame(this: &Object, _: Sel, _: ObjcId) {
        let payload = get_window_payload(this);
        unsafe {
            if payload.event_handler.is_none() {
                setup_context(payload, this as *const Object as ObjcId);
            }

            let bounds: NSRect = msg_send![this, bounds];
            let screen_width = (bounds.size.width * payload.display.scale) as i32;
            let screen_height = (bounds.size.height * payload.display.scale) as i32;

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

            if let Some((context, event_handler)) = payload.context() {
                event_handler.update(context);
                event_handler.draw(context);
            }
        }
    }

    fn process_event(this: &Object, touches: ObjcId, phase: TouchPhase) {
        unsafe {
            let payload = get_window_payload(this);

            let enumerator: ObjcId = msg_send![touches, objectEnumerator];

            let mut ios_touch: ObjcId;

            while {
                ios_touch = msg_send![enumerator, nextObject];
                ios_touch != nil
            } {
                let mut ios_pos: NSPoint = msg_send![ios_touch, locationInView: this];

                ios_pos.x *= payload.display.scale;
                ios_pos.y *= payload.display.scale;
                if let Some((context, event_handler)) = payload.context() {
                    let timestamp: f64 = msg_send![ios_touch, timestamp];
                    event_handler.touch_event(
                        context,
                        phase,
                        ios_touch as _,
                        ios_pos.x as _,
                        ios_pos.y as _,
                        timestamp,
                    );
                }
            }
        }
    }

    extern "C" fn touches_began(this: &Object, _: Sel, touches: ObjcId, _: ObjcId) {
        process_event(this, touches, TouchPhase::Started);
    }

    extern "C" fn touches_moved(this: &Object, _: Sel, touches: ObjcId, _: ObjcId) {
        process_event(this, touches, TouchPhase::Moved);
    }

    extern "C" fn touches_ended(this: &Object, _: Sel, touches: ObjcId, _: ObjcId) {
        process_event(this, touches, TouchPhase::Ended);
    }

    extern "C" fn touches_cancelled(this: &Object, _: Sel, touches: ObjcId, _: ObjcId) {
        process_event(this, touches, TouchPhase::Cancelled);
    }

    unsafe {
        decl.add_class_method(
            sel!(layerClass),
            layer_class as extern "C" fn(&Class, Sel) -> *const Class,
        );
        decl.add_method(
            sel!(drawFrame:),
            draw_frame as extern "C" fn(&Object, Sel, ObjcId),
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

    decl.add_ivar::<*mut c_void>("display_ptr");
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

pub fn define_app_delegate() -> *const Class {
    let superclass = class!(NSObject);
    let mut decl = ClassDecl::new("NSAppDelegate", superclass).unwrap();

    extern "C" fn did_finish_launching_with_options(
        _: &Object,
        _: Sel,
        _: ObjcId,
        _: ObjcId,
    ) -> BOOL {
        unsafe {
            let (f, _conf) = RUN_ARGS.take().unwrap();

            let main_screen: ObjcId = msg_send![class!(UIScreen), mainScreen];
            let screen_rect: NSRect = msg_send![main_screen, bounds];
            let screen_scale: f64 = msg_send![main_screen, scale];

            let (screen_width, screen_height) = (
                (screen_rect.size.width * screen_scale) as i32,
                (screen_rect.size.height * screen_scale) as i32,
            );

            let window_obj: ObjcId = msg_send![class!(UIWindow), alloc];
            let window_obj: ObjcId = msg_send![window_obj, initWithFrame: screen_rect];

            let payload = Box::new(WindowPayload {
                display: IosDisplay {
                    data: NativeDisplayData {
                        screen_width,
                        screen_height,
                        // iOS 始终按原生像素渲染：屏幕尺寸与触摸坐标都已经是物理像素，
                        // 所以坐标缩放必须是 1.0（与 Android 后端一致），不能再乘一次
                        // UIScreen.scale，否则会出现二次放大。
                        dpi_scale: 1.0,
                        high_dpi: true,
                        ..Default::default()
                    },
                    scale: screen_scale,
                },
                f: Some(Box::new(f)),
                event_handler: None,
                context: None,
            });
            let payload_ptr = Box::into_raw(payload) as *mut c_void;

            let view_obj: ObjcId = msg_send![define_metal_view(), alloc];
            let view_obj: ObjcId = msg_send![view_obj, initWithFrame: screen_rect];
            (*view_obj).set_ivar("display_ptr", payload_ptr);

            let _: () = msg_send![view_obj, setContentScaleFactor: screen_scale];
            let _: () = msg_send![view_obj, setUserInteractionEnabled: YES];
            let _: () = msg_send![view_obj, setMultipleTouchEnabled: YES];
            let _: () = msg_send![view_obj, setOpaque: YES];
            // layerClass 返回 CAMetalLayer；同步 contentsScale，保证 drawableSize
            // 与 screen_width/screen_height（像素）一致。
            let layer: ObjcId = msg_send![view_obj, layer];
            let _: () = msg_send![layer, setContentsScale: screen_scale];

            let _: () = msg_send![window_obj, addSubview: view_obj];

            let view_ctrl_obj: ObjcId = msg_send![define_view_controller(), alloc];
            let view_ctrl_obj: ObjcId = msg_send![view_ctrl_obj, init];

            let _: () = msg_send![view_ctrl_obj, setView: view_obj];
            let _: () = msg_send![window_obj, setRootViewController: view_ctrl_obj];
            let _: () = msg_send![
                view_ctrl_obj,
                setNeedsUpdateOfScreenEdgesDeferringSystemGestures
            ];

            *VIEW_CTRL_OBJ.lock().unwrap() = view_ctrl_obj as _;

            // CADisplayLink 替代 GLKViewController 的每帧回调，在主线程驱动
            // wgpu/Metal 绘制与 present。
            let display_link: ObjcId = msg_send![
                class!(CADisplayLink),
                displayLinkWithTarget: view_obj
                selector: sel!(drawFrame:)
            ];
            let _: () = msg_send![display_link, setPreferredFramesPerSecond: 120];
            let run_loop: ObjcId = msg_send![class!(NSRunLoop), mainRunLoop];
            let _: () = msg_send![
                display_link,
                addToRunLoop: run_loop
                forMode: frameworks::NSRunLoopCommonModes
            ];
            *DISPLAY_LINK_OBJ.lock().unwrap() = display_link as _;

            let _: () = msg_send![window_obj, makeKeyAndVisible];
        }
        YES
    }

    extern "C" fn applicationWillResignActive(this: &Object, _: Sel, _: ObjcId) {
        // 先让引擎同步暂停音频/时间轴，再停 CADisplayLink；否则后台没有帧循环，
        // 暂停消息要拖到回前台才消费，期间 BGM 还会继续响。
        if let Some(func) = *PAUSE_RESUME_LISTENER.lock().unwrap() {
            func(true);
        }
        unsafe {
            let link = *DISPLAY_LINK_OBJ.lock().unwrap() as ObjcId;
            if !link.is_null() {
                let _: () = msg_send![link, setPaused: YES];
            }
        }
    }

    extern "C" fn applicationDidBecomeActive(this: &Object, _: Sel, _: ObjcId) {
        unsafe {
            let link = *DISPLAY_LINK_OBJ.lock().unwrap() as ObjcId;
            if !link.is_null() {
                let _: () = msg_send![link, setPreferredFramesPerSecond: 120];
                let _: () = msg_send![link, setPaused: NO];
            }
        }
        // 恢复显示链路之后再恢复引擎，第一帧就能在正确的时间基上继续。
        if let Some(func) = *PAUSE_RESUME_LISTENER.lock().unwrap() {
            func(false);
        }
    }

    unsafe {
        decl.add_method(
            sel!(application: didFinishLaunchingWithOptions:),
            did_finish_launching_with_options
                as extern "C" fn(&Object, Sel, ObjcId, ObjcId) -> BOOL,
        );
        decl.add_method(
            sel!(applicationWillResignActive:),
            applicationWillResignActive as extern "C" fn(&Object, Sel, ObjcId),
        );
        decl.add_method(
            sel!(applicationDidBecomeActive:),
            applicationDidBecomeActive as extern "C" fn(&Object, Sel, ObjcId),
        );
    }

    return decl.register();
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
// this static will be used exactly once, to .take() the "run" arguments
static mut RUN_ARGS: Option<(
    Box<dyn FnOnce(&mut crate::Context) -> Box<dyn EventHandler>>,
    Conf,
)> = None;

pub unsafe fn run<F>(conf: Conf, f: F)
where
    F: 'static + FnOnce(&mut crate::Context) -> Box<dyn EventHandler>,
{
    RUN_ARGS = Some((Box::new(f), conf));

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
