//! 곡의 소리를 플러그인에 빌려준다. 복사하지 않는다.

use std::ffi::c_void;
use std::sync::Arc;
use tunedora_abi::sample::td_sample;
use tunedora_base::Sample;

/// `raw`가 맨 앞이라 플러그인이 받은 주소가 곧 이것의 주소다
#[repr(C)]
pub(crate) struct Lent {
    raw: td_sample,
    sound: Arc<Sample>,
}

// SAFETY: 만든 뒤로 바뀌지 않는다. `raw`는 같이 든 `sound`를 가리킨다
unsafe impl Send for Lent {}
// SAFETY: 위와 같다
unsafe impl Sync for Lent {}

impl Lent {
    /// 돌려받은 것을 버려도 플러그인이 쥔 동안은 살아 있다
    pub fn new(sound: Arc<Sample>) -> Arc<Self> {
        Arc::new(Self {
            raw: td_sample {
                ctx: std::ptr::null_mut::<c_void>(),
                data: sound.frames.as_ptr().cast(),
                frames: sound.frames.len() as u64,
                sample_rate: f64::from(sound.rate),
                retain: Some(retain),
                release: Some(release),
            },
            sound,
        })
    }

    pub fn raw(this: &Arc<Self>) -> *const td_sample {
        debug_assert_eq!(this.raw.data, this.sound.frames.as_ptr().cast());
        Arc::as_ptr(this).cast()
    }
}

unsafe extern "C" fn retain(sample: *const td_sample) {
    // SAFETY: `Lent::raw`가 준 주소이고, 부르는 쪽이 살아 있는 동안 부른다
    unsafe { Arc::increment_strong_count(sample.cast::<Lent>()) };
}

unsafe extern "C" fn release(sample: *const td_sample) {
    // SAFETY: `retain`한 만큼만 부른다
    unsafe { Arc::decrement_strong_count(sample.cast::<Lent>()) };
}
