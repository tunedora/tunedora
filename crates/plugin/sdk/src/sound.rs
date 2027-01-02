use std::ptr::NonNull;
use std::slice;
use tunedora_abi::sample::td_sample;

/// 호스트가 빌려준 소리. 마지막 하나가 사라질 때 돌려준다.
///
/// 오디오 스레드에서 버리면 안 된다. 호스트가 그 자리에서 해제할 수 있다.
pub struct Sound(NonNull<td_sample>);

// SAFETY: 내용은 바뀌지 않고 `retain`은 어느 스레드에서나 부를 수 있다
unsafe impl Send for Sound {}
// SAFETY: 위와 같다
unsafe impl Sync for Sound {}

impl Sound {
    /// 쓸 수 없는 것이면 `None`
    ///
    /// # Safety
    ///
    /// `sample`은 `NULL`이거나 부르는 동안 살아 있는 `td_sample`이어야 한다.
    pub(crate) unsafe fn retain(sample: *const td_sample) -> Option<Self> {
        let sample = NonNull::new(sample.cast_mut())?;
        // SAFETY: 부른 쪽이 살아 있다고 약속했다
        let s = unsafe { sample.as_ref() };
        let fits = usize::try_from(s.frames).is_ok_and(|n| n <= isize::MAX as usize / 8);
        let readable = !s.data.is_null() && s.data.is_aligned();
        let rate = s.sample_rate.is_finite() && s.sample_rate > 0.0;
        if !(fits && readable && rate && s.release.is_some()) {
            return None;
        }
        // SAFETY: 살아 있는 것을 하나 더 쥔다. 놓는 것은 `Drop`이 한다
        unsafe { s.retain?(sample.as_ptr()) };
        Some(Self(sample))
    }

    fn raw(&self) -> &td_sample {
        // SAFETY: 쥐고 있는 동안은 살아 있다
        unsafe { self.0.as_ref() }
    }

    pub fn rate(&self) -> f64 {
        self.raw().sample_rate
    }

    /// 프레임마다 왼쪽과 오른쪽
    pub fn frames(&self) -> &[[f32; 2]] {
        let s = self.raw();
        // SAFETY: `retain`에서 길이와 주소를 보았고, 쥐고 있는 동안은 바뀌지 않는다
        unsafe { slice::from_raw_parts(s.data.cast(), s.frames as usize) }
    }
}

impl Clone for Sound {
    fn clone(&self) -> Self {
        if let Some(retain) = self.raw().retain {
            // SAFETY: 이미 쥐고 있으므로 살아 있다
            unsafe { retain(self.0.as_ptr()) };
        }
        Self(self.0)
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        if let Some(release) = self.raw().release {
            // SAFETY: 쥔 만큼 한 번씩만 놓는다. 그 뒤로는 만지지 않는다
            unsafe { release(self.0.as_ptr()) };
        }
    }
}
