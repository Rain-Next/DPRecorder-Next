use crate::{ffi, AVCodecParamsRef, AVCodecRef, AVRational, Result};

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct AVStreamRef(*const ffi::AVStream);
// `Video` 被放进 `Box<dyn VideoSource>`（trait 要求 Send），其中的 `AVStreamRef`
// 只是一份只读的流描述符引用；所有 libav 调用都在单线程内串行，补上 Send 让桌面端
// （macOS/Linux/Windows 同一套代码）都能把 Video 当 VideoSource 用。
unsafe impl Send for AVStreamRef {}
impl AVStreamRef {
    pub fn index(&self) -> i32 {
        #[allow(clippy::unnecessary_cast)]
        unsafe {
            (*self.0).index as i32
        }
    }

    pub fn frame_rate(&self) -> AVRational {
        unsafe { (*self.0).r_frame_rate.into() }
    }

    pub fn time_base(&self) -> AVRational {
        unsafe { (*self.0).time_base.into() }
    }

    pub fn codec_type(&self) -> ffi::AVMediaType {
        unsafe { (*(*self.0).codecpar).codec_type }
    }

    pub fn duration(&self) -> i64 {
        unsafe { (*self.0).duration }
    }

    pub fn is_video(&self) -> bool {
        self.codec_type() == 0
    }

    pub fn is_audio(&self) -> bool {
        self.codec_type() == 1
    }

    pub fn codec_params(&self) -> AVCodecParamsRef {
        AVCodecParamsRef(unsafe { (*self.0).codecpar })
    }

    pub fn find_decoder(&self) -> Result<AVCodecRef> {
        AVCodecRef::find_decoder(self.codec_params().codec_id())
    }
}
