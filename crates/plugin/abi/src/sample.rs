//! 호스트가 플러그인에 소리를 빌려준다.
//!
//! 샘플러가 파일을 직접 읽지 않아도 된다. 곡이 소리를 들고 있고, 플러그인은 빌려 쓴다.
//! 이 확장이 없는 호스트에서는 소리 없이 돈다.

use clap_sys::plugin::clap_plugin;
use core::ffi::{CStr, c_void};

/// `clap_plugin.get_extension`으로 묻는다. 동결하기 전에는 모양이 바뀔 수 있다
pub const TD_EXT_SAMPLE: &CStr = c"com.tunedora.sample/draft-1";

/// 빌려준 소리. 내용은 바뀌지 않는다.
///
/// 플러그인은 `retain`한 만큼 `release`한다. 그동안은 이 구조체와 `data`가 살아 있다.
#[repr(C)]
#[derive(Debug)]
pub struct td_sample {
    /// 호스트의 것
    pub ctx: *mut c_void,
    /// 프레임마다 왼쪽과 오른쪽. `frames * 2`개다
    pub data: *const f32,
    pub frames: u64,
    pub sample_rate: f64,
    /// [thread-safe]
    pub retain: Option<unsafe extern "C" fn(sample: *const td_sample)>,
    /// [main-thread] 여기서 메모리를 해제할 수 있다
    pub release: Option<unsafe extern "C" fn(sample: *const td_sample)>,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct td_plugin_sample {
    /// 소리를 놓을 수 있는 자리의 수. 바뀌지 않는다. [main-thread]
    pub count: Option<unsafe extern "C" fn(plugin: *const clap_plugin) -> u32>,
    /// 그 자리의 소리를 바꾼다. `NULL`이면 비운다. [main-thread & !active]
    pub set: Option<
        unsafe extern "C" fn(
            plugin: *const clap_plugin,
            index: u32,
            sample: *const td_sample,
        ) -> bool,
    >,
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{align_of, offset_of, size_of};

    /// 바뀌면 이미 나간 플러그인이 깨진다
    #[test]
    fn layout_does_not_move() {
        assert_eq!((size_of::<td_sample>(), align_of::<td_sample>()), (48, 8));
        assert_eq!(offset_of!(td_sample, data), 8);
        assert_eq!(offset_of!(td_sample, frames), 16);
        assert_eq!(offset_of!(td_sample, sample_rate), 24);
        assert_eq!(offset_of!(td_sample, retain), 32);
        assert_eq!(size_of::<td_plugin_sample>(), 16);
    }
}
