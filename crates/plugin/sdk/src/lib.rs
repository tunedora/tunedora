#![doc = include_str!("../README.md")]
//!
//! ```
//! use tunedora_sdk::{Info, Kind, Param, Plugin, Processor, Setup, Unit};
//!
//! struct Gain(f32);
//!
//! impl Plugin for Gain {
//!     const INFO: Info = Info {
//!         id: c"com.example.gain",
//!         name: c"Gain",
//!         vendor: c"Example",
//!         version: c"1.0.0",
//!         about: c"Makes it louder or quieter",
//!         kind: Kind::Effect,
//!     };
//!     const PARAMS: &'static [Param] = &[Param {
//!         id: 1,
//!         name: "Gain",
//!         unit: Unit::Db,
//!         min: -60.0,
//!         max: 12.0,
//!         default: 0.0,
//!     }];
//!
//!     fn new(setup: &Setup) -> Self {
//!         Gain(10f64.powf(setup.value(1) / 20.0) as f32)
//!     }
//! }
//!
//! impl Processor for Gain {
//!     fn param(&mut self, _id: u32, value: f64) {
//!         self.0 = 10f64.powf(value / 20.0) as f32;
//!     }
//!
//!     fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
//!         left.iter_mut().chain(right).for_each(|s| *s *= self.0);
//!     }
//!
//!     fn reset(&mut self) {}
//! }
//!
//! tunedora_sdk::export!(Gain);
//! ```

mod audio;
mod entry;
mod extensions;
mod instance;
mod param;
mod sound;
mod state;

pub use entry::entry;
pub use param::{Param, Unit};
pub use sound::Sound;
pub use tunedora_abi as abi;

use std::ffi::CStr;

pub struct Info {
    /// 점으로 나눈 이름. 한 번 배포하면 바꾸지 않는다
    pub id: &'static CStr,
    pub name: &'static CStr,
    pub vendor: &'static CStr,
    pub version: &'static CStr,
    pub about: &'static CStr,
    pub kind: Kind,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 노트를 받아 소리를 낸다
    Instrument,
    /// 들어온 소리를 바꾼다
    Effect,
}

/// 플러그인 하나. 소리를 내기 시작할 때마다 새로 만든다
pub trait Plugin: Processor + Sized {
    const INFO: Info;
    /// 호스트에 보이는 차례대로 적는다. 배포한 `id`는 뜻을 바꾸거나 다른 것에 다시 쓰지 않는다
    const PARAMS: &'static [Param];
    /// 호스트가 소리를 빌려줄 자리의 수
    const SOUNDS: usize = 0;

    /// 여기서는 할당해도 된다
    fn new(setup: &Setup) -> Self;
}

/// 오디오 스레드에서 도는 부분. 할당하거나 기다리거나 파일을 읽으면 안 된다.
///
/// 시각은 생각하지 않아도 된다. 블록을 사건마다 잘라서 차례로 부른다.
pub trait Processor: Send + 'static {
    /// 노브가 바뀌었다
    fn param(&mut self, id: u32, value: f64);

    fn note_on(&mut self, _note: Note, _vel: f32) {}

    /// 손을 뗐다. 한 번에 여러 음을 가리킬 수 있어서 [`Note::covers`]로 견준다
    fn note_off(&mut self, _note: Note) {}

    /// 바로 그친다. 튀지 않을 만큼만 빨리 줄인다
    fn choke(&mut self, _note: Note) {}

    /// 악기에는 무음이 들어온다. 이펙트는 들어온 소리를 그 자리에서 바꾼다. 두 길이는 같다
    fn render(&mut self, left: &mut [f32], right: &mut [f32]);

    /// 울리던 것을 모두 잊는다. 노브는 그대로 둔다
    fn reset(&mut self);

    /// 다음 사건까지 낼 소리가 없나. 호스트가 그동안 부르지 않을 수 있다
    fn is_silent(&self) -> bool {
        false
    }
}

/// 소리를 내기 시작할 때의 조건
pub struct Setup<'a> {
    pub rate: f64,
    /// 한 번에 만드는 가장 긴 길이
    pub max_frames: usize,
    pub(crate) values: &'a dyn Fn(u32) -> f64,
    pub(crate) sounds: &'a [Option<Sound>],
}

impl Setup<'_> {
    /// 지금의 노브 값. 없는 `id`면 0이다
    pub fn value(&self, id: u32) -> f64 {
        (self.values)(id)
    }

    /// 호스트가 빌려준 소리
    pub fn sound(&self, index: usize) -> Option<Sound> {
        self.sounds.get(index)?.clone()
    }
}

/// 음 하나 또는 여럿. 음수인 칸은 아무것이나 가리킨다
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: i32,
    pub channel: i16,
    pub key: i16,
}

impl Note {
    pub fn covers(&self, other: &Note) -> bool {
        let same = |a: i32, b: i32| a < 0 || b < 0 || a == b;
        same(self.id, other.id)
            && same(self.channel.into(), other.channel.into())
            && same(self.key.into(), other.key.into())
    }
}
