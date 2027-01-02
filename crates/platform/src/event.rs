use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_EVENT, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
use windows::core::{PCWSTR, Result};

/// 스스로 꺼지는 Windows 이벤트
pub struct Event(HANDLE);

// SAFETY: 이벤트 핸들은 프로세스 안의 어느 스레드에서나 켜고 기다려도 된다.
unsafe impl Send for Event {}
// SAFETY: 위와 같다. 커널이 동시 접근을 맡는다.
unsafe impl Sync for Event {}

impl Event {
    pub fn new() -> Result<Self> {
        // SAFETY: 이름도 보안 속성도 주지 않는다.
        unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.map(Self)
    }

    pub fn set(&self) {
        // SAFETY: `self`가 살아 있는 동안 핸들은 유효하다.
        let _ = unsafe { SetEvent(self.0) };
    }

    pub(crate) fn handle(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: 이 핸들의 주인은 `self` 하나다.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// 먼저 켜진 것의 번호. 함께 켜져 있으면 앞의 것이다. 기한이 지나면 `None`
pub fn wait_any<const N: usize>(events: [&Event; N], limit: Duration) -> Result<Option<usize>> {
    let handles = events.map(|e| e.0);
    let ms = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX - 1);
    // SAFETY: 기다리는 동안 `events`가 빌려져 있어 핸들이 닫히지 않는다.
    match unsafe { WaitForMultipleObjects(&handles, false, ms) } {
        WAIT_TIMEOUT => Ok(None),
        WAIT_EVENT(n) if (n.wrapping_sub(WAIT_OBJECT_0.0) as usize) < N => {
            Ok(Some((n - WAIT_OBJECT_0.0) as usize))
        }
        _ => Err(windows::core::Error::from_thread()),
    }
}
