use std::time::Duration;

const BINS: usize = 256;
const LOW: f64 = 1_000.0; // 1µs
const SPAN: f64 = 13.815_510_557_964_274; // ln(1초 / 1µs)

/// 걸린 시간을 세는 고정 크기 표. 1µs에서 1초까지를 로그 간격으로 나눈 256칸이다.
///
/// 오디오 스레드는 칸을 올리기만 한다. 칸 하나의 폭은 약 6%다.
pub struct Histogram {
    bins: [u64; BINS],
    count: u64,
    max: Duration,
}

impl Default for Histogram {
    fn default() -> Self {
        Self {
            bins: [0; BINS],
            count: 0,
            max: Duration::ZERO,
        }
    }
}

impl Histogram {
    pub fn add(&mut self, d: Duration) {
        let at = ((d.as_nanos() as f64).max(LOW) / LOW).ln() / SPAN * BINS as f64;
        self.bins[(at as usize).min(BINS - 1)] += 1;
        self.count += 1;
        self.max = self.max.max(d);
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn max(&self) -> Duration {
        self.max
    }

    /// 모든 값 가운데 `q`만큼이 이보다 작거나 같다. 칸의 위쪽 끝을 돌려준다.
    /// 1초를 넘는 값은 마지막 칸에 모이므로 그때는 최댓값을 돌려준다
    pub fn quantile(&self, q: f64) -> Duration {
        let want = (self.count as f64 * q).ceil().max(1.0) as u64;
        let mut seen = 0;
        for (n, c) in self.bins.iter().enumerate() {
            seen += c;
            if seen >= want && n + 1 < BINS {
                let top = LOW * ((n + 1) as f64 / BINS as f64 * SPAN).exp();
                return Duration::from_nanos(top as u64).min(self.max);
            }
        }
        self.max
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_are_within_one_bin() {
        let mut h = Histogram::default();
        for n in 1..=1000 {
            h.add(Duration::from_micros(n));
        }
        let p50 = h.quantile(0.5).as_secs_f64() * 1e6;
        assert!((500.0..=500.0 * 1.06).contains(&p50), "{p50}");
        assert_eq!(h.quantile(1.0), Duration::from_micros(1000));
        assert_eq!((h.count(), h.max()), (1000, Duration::from_millis(1)));
    }

    #[test]
    fn ends_do_not_overflow() {
        let mut h = Histogram::default();
        h.add(Duration::ZERO);
        h.add(Duration::from_secs(60));
        assert_eq!(h.count(), 2);
        assert_eq!(h.quantile(1.0), Duration::from_secs(60));
        h.clear();
        assert_eq!((h.count(), h.quantile(0.5)), (0, Duration::ZERO));
    }
}
