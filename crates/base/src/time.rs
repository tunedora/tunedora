use std::ops::{Add, Sub};
use std::time::Duration;

/// 컴퓨터의 고해상도 시각. 나노초이고 0이 언제인지는 정해져 있지 않다.
///
/// 미디가 들어온 때, 장치가 신호한 때, 마감을 모두 이것으로 견준다.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Qpc(pub i64);

impl Qpc {
    /// `earlier`부터 흐른 시간. 거꾸로면 0이다
    pub fn since(self, earlier: Self) -> Duration {
        Duration::from_nanos(u64::try_from(self.0 - earlier.0).unwrap_or(0))
    }

    /// 샘플 `frames`개가 흐르는 시간만큼 뒤
    pub fn plus_frames(self, frames: i64, rate: u32) -> Self {
        Self(self.0 + frames_to_nanos(frames, rate))
    }

    /// `earlier`부터 흐른 시간을 샘플로. 거꾸로면 음수다
    pub fn frames_since(self, earlier: Self, rate: u32) -> i64 {
        let frames = i128::from(self.0 - earlier.0) * i128::from(rate) / 1_000_000_000;
        i64::try_from(frames).unwrap_or(i64::MAX)
    }
}

fn frames_to_nanos(frames: i64, rate: u32) -> i64 {
    let nanos = i128::from(frames) * 1_000_000_000 / i128::from(rate.max(1));
    i64::try_from(nanos).unwrap_or(i64::MAX)
}

impl Add<Duration> for Qpc {
    type Output = Self;
    fn add(self, d: Duration) -> Self {
        Self(
            self.0
                .saturating_add(i64::try_from(d.as_nanos()).unwrap_or(i64::MAX)),
        )
    }
}

impl Sub<Duration> for Qpc {
    type Output = Self;
    fn sub(self, d: Duration) -> Self {
        Self(
            self.0
                .saturating_sub(i64::try_from(d.as_nanos()).unwrap_or(i64::MAX)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_time_agree() {
        let start = Qpc(5_000);
        let later = start.plus_frames(48_000, 48_000);
        assert_eq!(later.since(start), Duration::from_secs(1));
        assert_eq!(later.frames_since(start, 48_000), 48_000);
        assert_eq!(start.frames_since(later, 48_000), -48_000);
        assert_eq!(start.since(later), Duration::ZERO);
    }
}
