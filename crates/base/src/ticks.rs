/// 곡 안의 시각과 길이. 한 박이 [`TICKS_PER_BEAT`]개다
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ticks(pub u64);

/// 2^7·3^2·5·7. 3, 5, 7, 9잇단이 모두 딱 떨어지고, 한 박이 96, 480, 960, 1920칸인 파일을
/// 반올림 없이 옮길 수 있다
pub const TICKS_PER_BEAT: u64 = 40_320;

impl Ticks {
    pub const ZERO: Self = Self(0);

    pub const fn beats(n: u64) -> Self {
        Self(n * TICKS_PER_BEAT)
    }
}

/// 1분에 몇 박인지. 1000분의 1 단위라 계산이 정수로 떨어진다
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Tempo(u32);

impl Tempo {
    /// 새 곡의 빠르기
    pub const HOUSE: Self = Self(124_000);

    /// 10에서 999까지만 받는다
    pub fn from_bpm(bpm: f64) -> Option<Self> {
        (10.0..=999.0)
            .contains(&bpm)
            .then(|| Self((bpm * 1000.0).round() as u32))
    }

    /// 1000을 곱한 값
    pub fn milli(self) -> u32 {
        self.0
    }

    pub fn bpm(self) -> f64 {
        f64::from(self.0) / 1000.0
    }
}
