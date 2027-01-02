use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};
use windows::core::w;

/// 이 스레드를 실시간 오디오 스레드로 만든다. 사라지면 되돌린다.
///
/// 아주 작은 수의 계산이 수십 배 느려지는 것을 막으려고 그런 수를 0으로 다루게 하고(FTZ, DAZ),
/// Windows의 `Pro Audio` 종류(MMCSS)에 등록한다.
pub struct RealtimeThread {
    mmcss: Option<HANDLE>,
    csr: u32,
}

const FTZ_DAZ: u32 = 0x8040;

impl RealtimeThread {
    pub fn enter() -> Self {
        let mut task = 0;
        // SAFETY: 널로 끝나는 상수 문자열과 살아 있는 지역 변수를 넘긴다.
        let mmcss = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) }.ok();
        let csr = read_csr();
        write_csr(csr | FTZ_DAZ);
        Self { mmcss, csr }
    }

    /// 거짓이면 보통 우선순위로 돈다. 그때 잰 값은 합격 판정에 쓰지 않는다
    pub fn has_priority(&self) -> bool {
        self.mmcss.is_some()
    }
}

impl Drop for RealtimeThread {
    fn drop(&mut self) {
        write_csr(self.csr);
        if let Some(task) = self.mmcss {
            // SAFETY: `HANDLE`은 Send가 아니라서 등록한 그 스레드에서만 여기에 온다.
            let _ = unsafe { AvRevertMmThreadCharacteristics(task) };
        }
    }
}

fn read_csr() -> u32 {
    let mut csr = 0u32;
    // SAFETY: MXCSR을 지역 변수에 적을 뿐이다. x86-64에는 늘 있다.
    unsafe {
        std::arch::asm!("stmxcsr [{}]", in(reg) &mut csr, options(nostack, preserves_flags));
    }
    csr
}

fn write_csr(csr: u32) {
    // SAFETY: 읽은 값에 FTZ와 DAZ만 더하거나 읽은 값을 그대로 되돌린다. 예외 가리개는 바꾸지 않는다.
    unsafe {
        std::arch::asm!("ldmxcsr [{}]", in(reg) &csr, options(nostack, readonly, preserves_flags));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hint::black_box;

    #[test]
    fn tiny_numbers_become_zero_and_come_back() {
        let tiny = black_box(f32::MIN_POSITIVE);
        let half = || black_box(tiny) * black_box(0.5);
        assert!(half() > 0.0);
        let rt = RealtimeThread::enter();
        assert_eq!(half(), 0.0);
        drop(rt);
        assert!(half() > 0.0);
    }
}
