//! 곡에 들어갈 수 있는 값. 명령으로 들어온 것과 파일에서 읽은 것을 같은 잣대로 본다.

use crate::{Asset, Signature};
use tunedora_base::{FLICKS_PER_SECOND, Flicks, TICKS_PER_BEAT, Ticks};

/// 곡의 끝. 여기까지면 어떤 계산도 넘치지 않는다. 124 BPM으로 석 달쯤이다
const LAST: u64 = 1 << 39;
/// 가장 긴 소리. 사흘쯤이다
const LAST_SECOND: u64 = 1 << 18;
/// 가장 짧은 패턴. 한 박의 32분의 1. 더 짧으면 되풀이하는 수가 끝없이 는다
const SHORTEST_PATTERN: u64 = TICKS_PER_BEAT / 32;
/// +12dB
const MAX_GAIN: f32 = 4.0;
const MAX_NAME: usize = 200;
const MAX_PATH: usize = 32_767;

/// 가장 큰 번호. 만들 때도 읽을 때도 지킨다. 만들 때 넘기면 저장한 곡을 다시 열지 못한다.
/// f64로 견줘도 1이 뭉개지지 않는 크기다
pub const LAST_ID: u64 = 1 << 52;

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct OutOfRange {
    pub what: &'static str,
    pub min: f64,
    pub max: f64,
    pub got: f64,
}

type Result<T = ()> = std::result::Result<T, OutOfRange>;

/// NaN도 여기서 걸린다
pub fn range(what: &'static str, got: f64, min: f64, max: f64) -> Result {
    if (min..=max).contains(&got) {
        return Ok(());
    }
    Err(OutOfRange {
        what,
        min,
        max,
        got,
    })
}

pub fn id(id: u64) -> Result {
    range("id", id as f64, 0.0, LAST_ID as f64)
}

pub fn name(name: &str) -> Result {
    let length = name.chars().count();
    range("name length", length as f64, 0.0, MAX_NAME as f64)
}

pub fn gain(gain: f32) -> Result {
    range("gain", gain.into(), 0.0, MAX_GAIN.into())
}

/// 플러그인 노브. 범위는 플러그인만 안다. 저장할 수 있는 숫자인지만 본다
pub fn param(value: f64) -> Result {
    range("param", value, f64::MIN, f64::MAX)
}

/// 한 플러그인에서 만질 수 있는 노브의 수
pub fn param_count(count: usize) -> Result {
    range("param count", count as f64, 0.0, 65_536.0)
}

pub fn pan(pan: f32) -> Result {
    range("pan", pan.into(), -1.0, 1.0)
}

/// 곡의 스윙. 0이 곧은 박, 1이 둘째 16분음표를 가장 늦춘 것이다
pub fn swing(swing: f32) -> Result {
    range("swing", swing.into(), 0.0, 1.0)
}

/// 채널이 곡의 스윙을 따르는 정도
pub fn swing_mix(mix: f32) -> Result {
    range("swing mix", mix.into(), 0.0, 2.0)
}

pub fn key(key: u8) -> Result {
    range("key", key.into(), 0.0, 127.0)
}

pub fn velocity(velocity: f32) -> Result {
    range("velocity", velocity.into(), 0.0, 1.0)
}

pub fn moment(what: &'static str, t: Ticks) -> Result {
    range(what, t.0 as f64, 0.0, LAST as f64)
}

pub fn length(what: &'static str, t: Ticks) -> Result {
    range(what, t.0 as f64, 1.0, LAST as f64)
}

pub fn pattern_length(t: Ticks) -> Result {
    let (shortest, last) = (SHORTEST_PATTERN as f64, LAST as f64);
    range("pattern length", t.0 as f64, shortest, last)
}

/// 소리에서 자른 조각. 비어 있거나 뒤집힌 것은 없다
pub fn cut(from: Flicks, to: Option<Flicks>) -> Result {
    let last = (LAST_SECOND * FLICKS_PER_SECOND) as f64;
    range("clip start", from.0 as f64, 0.0, last)?;
    match to {
        Some(to) => range("clip end", to.0 as f64, from.0 as f64 + 1.0, last),
        None => Ok(()),
    }
}

pub fn asset(a: &Asset) -> Result {
    name(&a.name)?;
    let path = a.path.chars().count();
    range("path length", path as f64, 1.0, MAX_PATH as f64)?;
    range("sample rate", a.rate.into(), 1_000.0, 1_000_000.0)?;
    range("channels", a.channels.into(), 1.0, 64.0)?;
    range("sample length", a.frames as f64, 1.0, LAST as f64)
}

pub fn signature(s: Signature) -> Result {
    range("beats in a bar", s.beats.into(), 1.0, 32.0)?;
    range("beat unit", s.unit.into(), 1.0, 32.0)?;
    if s.unit.is_power_of_two() {
        return Ok(());
    }
    Err(OutOfRange {
        what: "beat unit",
        min: 1.0,
        max: 32.0,
        got: s.unit.into(),
    })
}
