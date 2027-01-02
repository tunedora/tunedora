use crate::kernel::kernel;
use std::sync::LazyLock;

/// 제 속도에서 한쪽으로 보는 샘플 수
const REACH: usize = 16;
/// 샘플 하나를 나눈 칸. 칸 사이는 곧은 선으로 잇는다
const PHASES: usize = 128;
/// 막는 대역이 -80dB쯤이 된다
const BETA: f64 = 8.0;
/// 한 옥타브를 이만큼 나눠 표를 만든다. 대역을 많아야 9% 더 걷어 낸다
const PER_OCTAVE: usize = 8;
/// 세 옥타브. 이보다 빠르게 틀면 접힌 소리가 조금 남는다. 한없이 넓게 보지 않으려고 둔다
const OCTAVES: usize = 3;
/// 한 번에 셈하는 샘플 수
const LANES: usize = 8;
const MAX_TAPS: usize = (REACH * 2) << OCTAVES;

/// 속도 하나에 쓰는 계수
struct Band {
    /// 샘플 하나를 구하는 데 보는 수
    taps: usize,
    /// 칸마다 `taps`개씩. 마지막 칸은 다음 샘플의 첫 칸과 같다
    rows: Box<[f32]>,
}

static BANDS: LazyLock<Box<[Band]>> = LazyLock::new(|| {
    (0..=OCTAVES * PER_OCTAVE)
        .map(|n| Band::new((n as f64 / PER_OCTAVE as f64).exp2()))
        .collect()
});

impl Band {
    fn new(speed: f64) -> Self {
        let squeeze = 1.0 / speed;
        let reach = (REACH as f64 * speed).ceil() as usize;
        let reach = reach.next_multiple_of(LANES / 2).min(MAX_TAPS / 2);
        let (taps, wide) = (reach * 2, REACH as f64 * speed);
        let weight = |phase: usize, tap: usize| {
            let x = tap as f64 - (reach - 1) as f64 - phase as f64 / PHASES as f64;
            (kernel(x, squeeze, wide, BETA) * squeeze) as f32
        };
        let rows = (0..=PHASES).flat_map(|p| (0..taps).map(move |t| (p, t)));
        Self {
            taps,
            rows: rows.map(|(p, t)| weight(p, t)).collect(),
        }
    }
}

/// 소리를 빠르거나 느리게 읽는다. 샘플 사이의 값은 대역이 막힌 소리로 보고 구한다.
///
/// 빠르게 읽을 때는 담을 수 없는 높은 소리를 함께 걷어 낸다. 제 속도로 정수 자리를 읽으면 원래 값
/// 그대로다.
#[derive(Copy, Clone)]
pub struct Sinc(&'static [Band]);

impl Sinc {
    /// 프로그램에서 처음 한 번은 표를 만든다. 오디오 스레드에서 부르지 않는다
    #[expect(clippy::new_without_default, reason = "공짜가 아니다")]
    pub fn new() -> Self {
        Self(&BANDS)
    }

    /// 한 샘플에 `speed`만큼 나아가며 읽는다
    pub fn at_speed(self, speed: f64) -> Reader {
        let n = (speed.max(1.0).log2() * PER_OCTAVE as f64 - 1e-9).ceil() as usize;
        Reader {
            band: &self.0[n.min(self.0.len() - 1)],
            as_is: speed <= 1.0,
        }
    }
}

#[derive(Copy, Clone)]
pub struct Reader {
    band: &'static Band,
    /// 정수 자리에서는 셈하지 않아도 된다
    as_is: bool,
}

impl Reader {
    /// `frames` 밖은 무음이다
    pub fn read(&self, frames: &[[f32; 2]], at: f64) -> [f32; 2] {
        let (whole, part) = (at.floor(), at - at.floor());
        if part == 0.0 && self.as_is {
            return frames.get(whole as usize).copied().unwrap_or_default();
        }
        let taps = self.band.taps;
        let first = whole as i64 - (taps as i64 / 2 - 1);
        let inside = usize::try_from(first)
            .ok()
            .and_then(|n| frames.get(n..n.checked_add(taps)?));
        let place = part * PHASES as f64;
        let row = (place as usize).min(PHASES - 1);
        let (now, next) = self.band.rows[row * taps..(row + 2) * taps].split_at(taps);
        let t = (place - row as f64) as f32;
        if let Some(near) = inside {
            return weigh(near, now, next, t);
        }
        // 앞이나 뒤로 넘친다. 넘친 곳을 무음으로 채워서 셈한다
        let mut padded = [[0.0; 2]; MAX_TAPS];
        for (n, p) in padded[..taps].iter_mut().enumerate() {
            let n = usize::try_from(first + n as i64).ok();
            *p = n.and_then(|n| frames.get(n)).copied().unwrap_or_default();
        }
        weigh(&padded[..taps], now, next, t)
    }
}

/// 두 칸의 계수를 `t`만큼 섞어 곱하고 더한다. 한 번에 여러 샘플씩 셈하도록 늘어놓았다
fn weigh(frames: &[[f32; 2]], now: &[f32], next: &[f32], t: f32) -> [f32; 2] {
    let (frames, _) = frames.as_chunks::<LANES>();
    let (now, _) = now.as_chunks::<LANES>();
    let (next, _) = next.as_chunks::<LANES>();
    let (mut left, mut right) = ([0.0f32; LANES], [0.0f32; LANES]);
    for ((f, a), b) in frames.iter().zip(now).zip(next) {
        for n in 0..LANES {
            let weight = a[n] + (b[n] - a[n]) * t;
            left[n] += f[n][0] * weight;
            right[n] += f[n][1] * weight;
        }
    }
    [left.iter().sum(), right.iter().sum()]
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
        let (sinc, mut worst) = (Sinc::new().at_speed(speed), 0.0f64);
        for n in 0..((LEN as f64 - 1000.0) / speed) as usize {
            let at = 500.3 + n as f64 * speed;
            let [l, r] = sinc.read(&frames, at);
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
        let (sinc, fast) = (Sinc::new().at_speed(1.0), Sinc::new().at_speed(3.0));
        for (n, f) in frames.iter().enumerate() {
            assert_eq!(sinc.read(&frames, n as f64), *f);
        }
        assert_eq!(sinc.read(&frames, 50.0), [0.0; 2]);
        for at in [0.5, 49.9, 50.5, 5000.5] {
            assert!(fast.read(&frames, at)[0].is_finite());
        }
        assert_eq!(fast.read(&frames, 5000.5), [0.0; 2]);
        assert_eq!(Sinc::new().at_speed(100.0).read(&[], 0.5), [0.0; 2]);
    }
}
