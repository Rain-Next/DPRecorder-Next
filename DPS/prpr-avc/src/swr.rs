use crate::{ffi, handle, AudioStreamFormat, Error, OwnedPtr, Result};
use std::ptr::null_mut;

// 旧版 swr_alloc_set_opts（u64 声道掩码参数）在 FFmpeg 5.1 起废弃、新版静态库里已移除，
// 只剩 swr_alloc_set_opts2；这里直接把新版接口声明在调用处，用 AVChannelLayout 代替掩码。
extern "C" {
    fn av_channel_layout_default(ch_layout: *mut ffi::AVChannelLayout, nb_channels: ::std::os::raw::c_int);
    fn av_channel_layout_from_mask(ch_layout: *mut ffi::AVChannelLayout, mask: u64) -> ::std::os::raw::c_int;
    fn av_channel_layout_uninit(ch_layout: *mut ffi::AVChannelLayout);
    fn swr_alloc_set_opts2(
        ps: *mut *mut ffi::SwrContext,
        out_ch_layout: *const ffi::AVChannelLayout,
        out_sample_fmt: ffi::AVSampleFormat,
        out_sample_rate: ::std::os::raw::c_int,
        in_ch_layout: *const ffi::AVChannelLayout,
        in_sample_fmt: ffi::AVSampleFormat,
        in_sample_rate: ::std::os::raw::c_int,
        log_offset: ::std::os::raw::c_int,
        log_ctx: *mut ::std::os::raw::c_void,
    ) -> ::std::os::raw::c_int;
}

pub struct SwrContext(OwnedPtr<ffi::SwrContext>);
impl SwrContext {
    pub fn new(in_format: &AudioStreamFormat, out_format: &AudioStreamFormat) -> Result<Self> {
        unsafe {
            let mut out_layout: ffi::AVChannelLayout = std::mem::zeroed();
            let mut in_layout: ffi::AVChannelLayout = std::mem::zeroed();
            if av_channel_layout_from_mask(&mut out_layout, out_format.channel_layout) < 0 {
                av_channel_layout_default(&mut out_layout, out_format.channels);
            }
            if in_format.channel_layout == 0
                || av_channel_layout_from_mask(&mut in_layout, in_format.channel_layout) < 0
            {
                av_channel_layout_default(&mut in_layout, in_format.channels);
            }
            let mut ctx: *mut ffi::SwrContext = null_mut();
            let code = swr_alloc_set_opts2(
                &mut ctx,
                &out_layout,
                out_format.sample_fmt,
                out_format.sample_rate,
                &in_layout,
                in_format.sample_fmt,
                in_format.sample_rate,
                0,
                null_mut(),
            );
            av_channel_layout_uninit(&mut out_layout);
            av_channel_layout_uninit(&mut in_layout);
            if code < 0 {
                return Err(Error::from_error_code(code));
            }
            OwnedPtr::new(ctx).map(Self).ok_or(Error::AllocationFailed)
        }
    }

    pub fn init(&mut self) -> Result<()> {
        unsafe { handle(ffi::swr_init(self.0.as_mut())) }
    }

    pub fn get_delay(&self, base: i32) -> i64 {
        unsafe { ffi::swr_get_delay(self.0.as_ref(), base) }
    }

    pub fn convert(&mut self, in_frame: &[*const u8; 8], in_count: i32, mut out_frame: *mut u8, out_count: i32) -> Result<usize> {
        unsafe {
            let old_out_frame = out_frame;
            let res = ffi::swr_convert(self.0.as_mut(), &mut out_frame as *mut *mut _, out_count, in_frame.as_ptr(), in_count);
            assert_eq!(old_out_frame, out_frame, "reallocation ocurred");

            if res < 0 {
                Err(Error::from_error_code(res))
            } else {
                Ok(res as usize)
            }
        }
    }
}

unsafe impl Send for SwrContext {}
unsafe impl Sync for SwrContext {}

impl Drop for SwrContext {
    fn drop(&mut self) {
        unsafe { ffi::swr_free(self.0.as_self_mut()) }
    }
}
