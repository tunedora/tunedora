//! 박자에서 샘플 자리를 구한다.

/// 2^7·3^2·5·7. 3, 5, 7, 9잇단이 모두 딱 떨어지고, 한 박이 96, 480, 960, 1920칸인 파일을
/// 반올림 없이 옮길 수 있다
pub const TICKS_PER_BEAT: u64 = 40_320;

/// 1분에 몇 박인지. 1000분의 1 단위라 계산이 정수로 떨어진다
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Tempo(u32);

impl Tempo {
    /// 10에서 999까지만 받는다
    pub fn from_bpm(bpm: f64) -> Option<Self> {
        (10.0..=999.0)
            .contains(&bpm)
            .then(|| Self((bpm * 1000.0).round() as u32))
    }

    pub fn bpm(self) -> f64 {
        f64::from(self.0) / 1000.0
    }
}

#[derive(Copy, Clone, Debug)]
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
        let den = u128::from(self.tempo.0) * u128::from(TICKS_PER_BEAT);
        ((num + den / 2) / den) as u64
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
}
