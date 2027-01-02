#![doc = include_str!("../README.md")]

mod voices;

use tunedora_dsp::{Ramp, fade_frames};
use tunedora_sdk::{Info, Kind, Note, Param, Plugin, Processor, Setup, Unit};
use voices::Voices;

/// 배포한 번호는 바꾸지 않는다
pub const VOLUME: u32 = 1;
pub const PITCH: u32 = 2;

/// 이 건반에서 원래 높이로 난다
pub const ROOT: i16 = 60;

/// 소리 하나를 건반마다 다른 높이로 튼다. 손을 떼도 끝까지 튼다
pub struct Sampler {
    voices: Voices,
    volume: Ramp,
    fade: u32,
}

tunedora_sdk::export!(Sampler);

impl Plugin for Sampler {
    const INFO: Info = Info {
        id: c"com.tunedora.sampler",
        name: c"Sampler",
        vendor: c"Tunedora",
        version: c"0.1.0",
        about: c"Plays one sample across the keyboard",
        kind: Kind::Instrument,
    };

    const PARAMS: &'static [Param] = &[
        Param {
            id: VOLUME,
            name: "Volume",
            unit: Unit::Db,
            min: -60.0,
            max: 12.0,
            default: 0.0,
        },
        Param {
            id: PITCH,
            name: "Pitch",
            unit: Unit::Semitones,
            min: -48.0,
            max: 48.0,
            default: 0.0,
        },
    ];

    const SOUNDS: usize = 1;

    fn new(setup: &Setup) -> Self {
        let fade = fade_frames(setup.rate as u32);
        Self {
            voices: Voices::new(setup.sound(0), setup.rate, setup.value(PITCH), fade),
            volume: Ramp::new(gain(setup.value(VOLUME))),
            fade,
        }
    }
}

impl Processor for Sampler {
    fn param(&mut self, id: u32, value: f64) {
        match id {
            VOLUME => self.volume.set(gain(value), self.fade),
            PITCH => self.voices.set_pitch(value),
            _ => {}
        }
    }

    fn note_on(&mut self, note: Note, vel: f32) {
        if self.voices.is_empty() {
            // 아무것도 울리지 않을 때 돌린 것은 미끄러질 까닭이 없다. 첫머리가 달라지면 안 된다
            self.volume = Ramp::new(self.volume.target());
        }
        self.voices.start(note, vel);
    }

    fn choke(&mut self, note: Note) {
        self.voices.stop(note);
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.voices.render(left, right);
        if self.volume.settled() == Some(1.0) {
            return;
        }
        for (l, r) in left.iter_mut().zip(right) {
            let gain = self.volume.advance();
            *l *= gain;
            *r *= gain;
        }
    }

    fn reset(&mut self) {
        self.voices.clear();
    }

    fn is_silent(&self) -> bool {
        self.voices.is_empty()
    }
}

fn gain(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}
