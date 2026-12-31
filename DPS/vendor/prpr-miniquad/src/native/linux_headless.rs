//! Linux 无显示环境（纯命令行）渲染后端。
//!
//! 用 EGL（Mesa surfaceless 平台 + 1×1 pbuffer）建 GLES2 上下文，不加载 libX11 / libXi，
//! 不读 `DISPLAY` / `WAYLAND_DISPLAY`，也不需要窗口。引擎把整帧画到 FBO 上再由
//! `glReadPixels` 读回（`render.rs`），所以没有默认帧缓冲也能正常导出。
//! 仅用于 `conf.headless`（CLI `--render` / 逐帧导出 / GUI 派生的渲染子进程）。

use crate::{
    conf::Conf,
    event::EventHandler,
    native::{egl, gl, NativeDisplay, NativeDisplayData},
    Context,
};
use std::ffi::CString;

struct HeadlessDisplay {
    data: NativeDisplayData,
}

impl HeadlessDisplay {
    fn new(width: i32, height: i32) -> Self {
        let mut data = NativeDisplayData::default();
        data.screen_width = width.max(1);
        data.screen_height = height.max(1);
        Self { data }
    }
}

impl NativeDisplay for HeadlessDisplay {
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
    fn show_mouse(&mut self, _shown: bool) {}
    fn set_mouse_cursor(&mut self, _cursor_icon: crate::CursorIcon) {}
    fn set_window_size(&mut self, new_width: u32, new_height: u32) {
        self.data.screen_width = new_width as i32;
        self.data.screen_height = new_height as i32;
    }
    fn set_fullscreen(&mut self, _fullscreen: bool) {}
    fn clipboard_get(&mut self) -> Option<String> {
        None
    }
    fn clipboard_set(&mut self, _data: &str) {}
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// 尝试用 EGL 无窗口上下文跑事件循环。成功返回 `Some(())`；
/// 没有 libEGL / 驱动不支持 surfaceless 时返回 `None`，由调用方回退到 X11 / Wayland。
pub fn run<F>(conf: &Conf, f: &mut Option<F>) -> Option<()>
where
    F: 'static + FnOnce(&mut Context) -> Box<dyn EventHandler>,
{
    unsafe {
        let mut egl_lib = egl::LibEgl::try_load()?;
        let (context_handle, _config, egl_display, egl_surface) =
            egl::create_headless_egl_context(&mut egl_lib, conf.platform.framebuffer_alpha).ok()?;

        gl::load_gl_funcs(|proc| {
            let name = CString::new(proc).unwrap();
            egl_lib
                .eglGetProcAddress
                .expect("non-null function pointer")(name.as_ptr() as _)
        });

        let mut display = HeadlessDisplay::new(conf.window_width, conf.window_height);
        let mut context = Context::new(gl::is_gl2());
        let mut data = (f.take().unwrap())(context.with_display(&mut display));

        while !display.data.quit_ordered {
            data.update(context.with_display(&mut display));
            data.draw(context.with_display(&mut display));
            std::thread::yield_now();
        }

        let _ = (egl_lib.eglMakeCurrent.unwrap())(egl_display, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        if !egl_surface.is_null() {
            let _ = (egl_lib.eglDestroySurface.unwrap())(egl_display, egl_surface);
        }
        let _ = (egl_lib.eglDestroyContext.unwrap())(egl_display, context_handle);
        let _ = (egl_lib.eglTerminate.unwrap())(egl_display);
    }
    Some(())
}
