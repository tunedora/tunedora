//! 박자에서 샘플 자리를 구한다.

pub use tunedora_base::{TICKS_PER_BEAT, Tempo};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BeatClock {
    pub rate: u32,
    pub tempo: Tempo,
}

impl BeatClock {
    /// 곡의 처음부터 `tick`까지의 샘플 수. 가장 가까운 샘플로 맞춘다.
    ///
    /// 앞의 박에 더해 가지 않고 늘 처음부터 센다. 그래서 오래 틀어도 밀리지 않는다.
    pub fn sample_at(&self, tick: u64) -> u64 {
        let num = u128::from(tick) * u128::from(self.rate) * 60_000;
        let den = u128::from(self.tempo.milli()) * u128::from(TICKS_PER_BEAT);
        ((num + den / 2) / den) as u64
    }

    /// 이만큼 떨어진 두 틱은 늘 다른 샘플에 놓인다
    pub fn ticks_in_sample(&self) -> u64 {
        let den = u128::from(self.tempo.milli()) * u128::from(TICKS_PER_BEAT);
        den.div_ceil(u128::from(self.rate.max(1)) * 60_000) as u64
    }

    /// `sample_at`이 `sample`이거나 그 뒤인 첫 틱.
    ///
    /// 이것으로 블록을 나누면 어느 틱도 두 번 나오거나 빠지지 않는다.
    pub fn first_tick(&self, sample: u64) -> u64 {
        let num = u128::from(self.rate) * 60_000;
        let den = u128::from(self.tempo.milli()) * u128::from(TICKS_PER_BEAT);
        let t = (u128::from(sample) * den).saturating_sub(den / 2);
        t.div_ceil(num) as u64
    }
}

/// 둘째 16분음표를 늦춘다. 8분음표마다 되풀이한다.
///
/// 앞뒤를 고르게 늘이고 줄이므로 노트의 차례가 바뀌지 않는다.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Swing {
    /// 8분음표 안에서 둘째 16분음표가 놓이는 자리
    middle: u64,
}

const PAIR: u64 = TICKS_PER_BEAT / 2;
const HALF: u64 = PAIR / 2;

impl Swing {
    /// 0이면 곧은 박, 1이면 둘째 16분음표가 8분음표의 4분의 3에 놓인다
    pub fn new(amount: f32) -> Self {
        let late = f64::from(amount.clamp(0.0, 1.0)) * (HALF / 2) as f64;
        Self {
            middle: HALF + late.round() as u64,
        }
    }

    /// 적힌 틱이 실제로 울리는 틱
    pub fn play(self, tick: u64) -> u64 {
        let (pair, at) = (tick / PAIR * PAIR, tick % PAIR);
        pair + if at < HALF {
            at * self.middle / HALF
        } else {
            self.middle + (at - HALF) * (PAIR - self.middle) / HALF
        }
    }

    /// `play`가 `played`이거나 그 뒤인 첫 틱
    pub fn first(self, played: u64) -> u64 {
        let (pair, at) = (played / PAIR * PAIR, played % PAIR);
        pair + if at <= self.middle {
            (at * HALF).div_ceil(self.middle)
        } else {
            HALF + ((at - self.middle) * HALF).div_ceil(PAIR - self.middle)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(rate: u32, bpm: f64) -> BeatClock {
        let tempo = Tempo::from_bpm(bpm).unwrap();
        BeatClock { rate, tempo }
    }

    #[test]
    fn even_tempo_lands_on_whole_samples() {
        let c = clock(48_000, 120.0);
        for beat in 0..1000 {
            assert_eq!(c.sample_at(beat * TICKS_PER_BEAT), beat * 24_000);
        }
    }

    #[test]
    fn uneven_tempo_never_drifts() {
        // 48kHz에서 124 BPM 한 박은 23225.806…샘플이다
        for (rate, bpm) in [(48_000, 124.0), (44_100, 127.5), (48_000, 90.333)] {
            let c = clock(rate, bpm);
            let bpm = c.tempo.bpm();
            for beat in [1, 7, 1000, 1_000_000u64] {
                let exact = beat as f64 * f64::from(rate) * 60.0 / bpm;
                let got = c.sample_at(beat * TICKS_PER_BEAT) as f64;
                assert!((got - exact).abs() <= 0.51, "{rate} {bpm} {beat}");
            }
        }
    }

    #[test]
    fn tempo_has_bounds() {
        assert_eq!(Tempo::from_bpm(0.0), None);
        assert_eq!(Tempo::from_bpm(f64::NAN), None);
        assert_eq!(Tempo::from_bpm(124.0).unwrap().bpm(), 124.0);
    }

    #[test]
    fn every_tick_belongs_to_one_block() {
        for (rate, bpm) in [
            (48_000, 124.0),
            (44_100, 127.534),
            (192_000, 10.0),
            (8_000, 999.0),
        ] {
            let c = clock(rate, bpm);
            for sample in (0..50_000).chain(1 << 40..(1 << 40) + 5000) {
                let t = c.first_tick(sample);
                assert!(c.sample_at(t) >= sample, "{rate} {bpm} {sample}");
                assert!(
                    t == 0 || c.sample_at(t - 1) < sample,
                    "{rate} {bpm} {sample}"
                );
            }
        }
    }

    #[test]
    fn swing_keeps_the_order_and_can_be_undone() {
        for amount in [0.0, 0.1, 0.33, 0.667, 1.0] {
            let s = Swing::new(amount);
            let mut last = 0;
            for t in 0..PAIR * 2 + 5 {
                let played = s.play(t);
                assert!(played >= last);
                last = played;
            }
            for played in 0..PAIR * 2 + 5 {
                let t = s.first(played);
                assert!(s.play(t) >= played, "{amount} {played}");
                assert!(t == 0 || s.play(t - 1) < played, "{amount} {played}");
            }
            // 8분음표의 첫 박은 움직이지 않는다
            assert_eq!(s.play(PAIR * 7), PAIR * 7);
        }
        assert!((0..PAIR).all(|t| Swing::new(0.0).play(t) == t));
        // 셋잇단 느낌
        assert_eq!(Swing::new(2.0 / 3.0).play(HALF), PAIR * 2 / 3);
        assert_eq!(Swing::new(1.0).play(HALF), PAIR * 3 / 4);
    }
}
