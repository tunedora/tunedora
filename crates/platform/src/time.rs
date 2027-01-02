use std::sync::OnceLock;
use tunedora_base::Qpc;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

fn frequency() -> i64 {
    static FREQUENCY: OnceLock<i64> = OnceLock::new();
    *FREQUENCY.get_or_init(|| {
        let mut hz = 0;
        // SAFETY: 살아 있는 지역 변수에 쓴다. Windows XP 뒤로는 실패하지 않는다.
        let _ = unsafe { QueryPerformanceFrequency(&mut hz) };
        hz.max(1)
    })
}

/// 지금 시각. 오디오 스레드가 처음 부르기 전에 다른 곳에서 한 번 불러 둔다
pub fn now() -> Qpc {
    let mut ticks = 0;
    // SAFETY: 살아 있는 지역 변수에 쓴다. Windows XP 뒤로는 실패하지 않는다.
    let _ = unsafe { QueryPerformanceCounter(&mut ticks) };
    let nanos = i128::from(ticks) * 1_000_000_000 / i128::from(frequency());
    Qpc(i64::try_from(nanos).unwrap_or(i64::MAX))
}
