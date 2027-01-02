use crate::kernel::kernel;
use std::sync::{Arc, LazyLock};

/// 한쪽으로 보는 샘플 수
const REACH: usize = 16;
/// 샘플 하나를 나눈 칸. 칸 사이는 곧은 선으로 잇는다
const STEPS: usize = 512;
/// 막는 대역이 -80dB쯤이 된다
const BETA: f64 = 8.0;
/// 이보다 빠르게 틀면 접힌 소리가 조금 남는다. 한없이 넓게 보지 않으려고 둔다
const MAX_SPEED: f64 = 8.0;

static TABLE: LazyLock<Arc<[f32]>> = LazyLock::new(|| {
    let at = |n: usize| kernel(n as f64 / STEPS as f64, 1.0, REACH as f64, BETA) as f32;
    (0..=REACH * STEPS + 1).map(at).collect()
});

/// 소리를 빠르거나 느리게 읽는다. 샘플 사이의 값은 대역이 막힌 소리로 보고 구한다.
///
/// 빠르게 읽을 때는 담을 수 없는 높은 소리를 함께 걷어 낸다. 제 속도로 정수 자리를 읽으면 원래 값
/// 그대로다.
#[derive(Clone)]
pub struct Sinc {
    table: Arc<[f32]>,
}

impl Sinc {
    /// 처음 한 번은 표를 만든다. 오디오 스레드에서 부르지 않는다
    #[expect(clippy::new_without_default, reason = "공짜가 아니다")]
    pub fn new() -> Self {
        Self {
            table: Arc::clone(&TABLE),
        }
    }

    /// `frames` 밖은 무음이다
    pub fn read(&self, frames: &[[f32; 2]], at: f64, speed: f64) -> [f32; 2] {
        let (whole, part) = (at.floor(), at - at.floor());
        if part == 0.0 && speed <= 1.0 {
            return frames.get(whole as usize).copied().unwrap_or_default();
        }
        // 빠르면 그만큼 넓게 보고 높은 소리를 막는다
        let squeeze = 1.0 / speed.clamp(1.0, MAX_SPEED);
        let reach = (REACH as f64 / squeeze).ceil() as i64;
        let first = whole as i64 - reach + 1;
        let skip = first.min(0).unsigned_abs() as usize;
        let taps = (reach as usize * 2).saturating_sub(skip);
        let from = (first.max(0) as usize).min(frames.len());
        let mut sum = [0.0f32; 2];
        // 표의 칸으로 센 거리. 커널은 좌우가 같아서 크기만 본다
        let pace = (squeeze * STEPS as f64) as f32;
        let mut distance = (from as f64 - at) as f32 * pace;
        let end = self.table.len() - 2;
        for [l, r] in &frames[from..(from + taps).min(frames.len())] {
            let d = distance.abs();
            let n = (d as usize).min(end);
            let (a, b) = (self.table[n], self.table[n + 1]);
            let weight = a + (b - a) * (d - n as f32);
            sum[0] += l * weight;
            sum[1] += r * weight;
            distance += pace;
        }
        sum.map(|s| s * squeeze as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const LEN: usize = 20_000;

    /// 한 샘플에 `cycles`번 도는 소리를 `speed`로 읽고, 바라는 소리와 벌어진 만큼(dB)
    fn error(cycles: f64, speed: f64, want: impl Fn(f64) -> f64) -> f64 {
        let wave = |x: f64| (x * cycles * TAU).sin();
        let frames: Vec<[f32; 2]> = (0..LEN).map(|n| [wave(n as f64) as f32; 2]).collect();
        let (sinc, mut worst) = (Sinc::new(), 0.0f64);
        for n in 0..((LEN as f64 - 1000.0) / speed) as usize {
            let at = 500.3 + n as f64 * speed;
            let [l, r] = sinc.read(&frames, at, speed);
            assert_eq!(l, r);
            worst = worst.max((f64::from(l) - want(at)).abs());
        }
        20.0 * worst.log10()
    }

    #[test]
    fn slower_and_faster_sines_stay_clean() {
        for speed in [0.25, 0.7, 1.0, 1.06, 1.5, 2.0, 4.0] {
            // 그 속도에서 담을 수 있는 대역의 8할까지
            for part in [0.01, 0.3, 0.6, 0.8] {
                let cycles = 0.5 * part / f64::max(speed, 1.0);
                let db = error(cycles, speed, |at| (at * cycles * TAU).sin());
                assert!(db < -65.0, "{speed} {part}: {db:.1}dB");
            }
        }
    }

    #[test]
    fn what_cannot_fit_is_taken_out() {
        // 두 배로 빠르면 나이퀴스트의 절반이 넘는 소리는 접힌다
        for cycles in [0.3, 0.35, 0.45] {
            let db = error(cycles, 2.0, |_| 0.0);
            assert!(db < -65.0, "{cycles}: {db:.1}dB");
        }
    }

    #[test]
    fn own_speed_gives_the_samples_back_and_edges_are_silent() {
        let frames: Vec<[f32; 2]> = (0..50).map(|n| [n as f32 + 1.0, -1.0]).collect();
        let sinc = Sinc::new();
        for (n, f) in frames.iter().enumerate() {
            assert_eq!(sinc.read(&frames, n as f64, 1.0), *f);
        }
        assert_eq!(sinc.read(&frames, 50.0, 1.0), [0.0; 2]);
        for at in [0.5, 49.9, 50.5, 5000.5] {
            assert!(sinc.read(&frames, at, 3.0)[0].is_finite());
        }
        assert_eq!(sinc.read(&frames, 5000.5, 3.0), [0.0; 2]);
        assert_eq!(sinc.read(&[], 0.5, 100.0), [0.0; 2]);
    }
}
