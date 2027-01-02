/// 소리 안의 시각과 길이. 1초가 [`FLICKS_PER_SECOND`]개다.
///
/// 흔히 쓰는 샘플레이트가 모두 딱 떨어져서, 샘플 자리를 어긋남 없이 적으면서도 레이트가 다른 소리로
/// 바꿔 끼울 수 있다.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Flicks(pub u64);

/// 8k, 11.025k, 16k, 22.05k, 32k, 44.1k, 48k, 88.2k, 96k, 176.4k, 192k로 나누어떨어진다
pub const FLICKS_PER_SECOND: u64 = 705_600_000;

impl Flicks {
    pub const ZERO: Self = Self(0);

    /// `frames`번째 샘플의 시각
    pub fn from_frames(frames: u64, rate: u32) -> Self {
        let n = u128::from(frames) * u128::from(FLICKS_PER_SECOND) / u128::from(rate.max(1));
        Self(u64::try_from(n).unwrap_or(u64::MAX))
    }

    /// 이 시각에 가장 가까운 샘플
    pub fn frames(self, rate: u32) -> u64 {
        let n = u128::from(self.0) * u128::from(rate) + u128::from(FLICKS_PER_SECOND / 2);
        (n / u128::from(FLICKS_PER_SECOND)) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_survive_the_round_trip() {
        for rate in [
            8_000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000,
        ] {
            assert_eq!(FLICKS_PER_SECOND % u64::from(rate), 0);
            for frames in [0, 1, 44_099, 1 << 40] {
                assert_eq!(Flicks::from_frames(frames, rate).frames(rate), frames);
            }
        }
        // 딱 떨어지지 않는 레이트도 샘플 하나 안 어긋난다
        assert_eq!(Flicks::from_frames(123_457, 44_056).frames(44_056), 123_457);
        // 44.1k에서 자른 자리는 48k에서도 같은 때다
        assert_eq!(Flicks::from_frames(44_100, 44_100).frames(48_000), 48_000);
    }
}
