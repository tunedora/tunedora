use crate::ROOT;
use tunedora_dsp::{Ramp, Sinc};
use tunedora_sdk::{Note, Sound};

/// 함께 울릴 수 있는 음의 수. 넘으면 가장 오래된 것부터 줄인다
const MAX_VOICES: usize = 64;
/// 줄어드는 음이 머무는 자리
const SPARE: usize = 32;

struct Voice {
    note: Note,
    /// 소리 안의 자리
    at: f64,
    gain: f32,
    level: Ramp,
    /// 먼저 친 것이 작다
    order: u64,
}

impl Voice {
    fn is_leaving(&self) -> bool {
        self.level.target() == 0.0
    }
}

pub struct Voices {
    sound: Option<Sound>,
    sinc: Sinc,
    /// 소리의 샘플레이트를 장치의 샘플레이트로 나눈 것
    ratio: f64,
    semitones: f64,
    fade: u32,
    list: Vec<Voice>,
    started: u64,
}

impl Voices {
    pub fn new(sound: Option<Sound>, rate: f64, semitones: f64, fade: u32) -> Self {
        Self {
            ratio: sound.as_ref().map_or(1.0, |s| s.rate() / rate),
            sound,
            sinc: Sinc::new(),
            semitones,
            fade,
            list: Vec::with_capacity(MAX_VOICES + SPARE),
            started: 0,
        }
    }

    /// 울리는 음도 그 자리에서 따라간다
    pub fn set_pitch(&mut self, semitones: f64) {
        self.semitones = semitones;
    }

    pub fn start(&mut self, note: Note, gain: f32) {
        if self.sound.is_none() {
            return;
        }
        if self.list.len() == MAX_VOICES + SPARE {
            // 짧은 사이에 아주 많이 쳤다. 거의 다 줄어든 것의 자리를 쓴다
            let quiet = |v: &Voice| v.level.value() * v.gain;
            let list = self.list.iter().enumerate();
            let quietest = list.min_by(|a, b| quiet(a.1).total_cmp(&quiet(b.1)));
            if let Some((n, _)) = quietest {
                self.list.swap_remove(n);
            }
        }
        let held = self.list.iter_mut().filter(|v| !v.is_leaving());
        let (count, oldest) =
            held.fold((0, None), |(n, oldest): (usize, Option<&mut Voice>), v| {
                let older = oldest.as_ref().is_none_or(|o| v.order < o.order);
                (n + 1, if older { Some(v) } else { oldest })
            });
        if let Some(oldest) = oldest.filter(|_| count >= MAX_VOICES) {
            oldest.level.set(0.0, self.fade);
        }
        self.list.push(Voice {
            note,
            at: 0.0,
            gain,
            level: Ramp::new(1.0),
            order: self.started,
        });
        self.started += 1;
    }

    pub fn stop(&mut self, note: Note) {
        let fade = self.fade;
        let these = self.list.iter_mut().filter(|v| note.covers(&v.note));
        these.for_each(|v| v.level.set(0.0, fade));
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// 있던 소리에 더한다
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let Some(sound) = &self.sound else { return };
        let (sinc, frames) = (self.sinc, sound.frames());
        let (ratio, semitones) = (self.ratio, self.semitones);
        self.list.retain_mut(|v| {
            let key = f64::from(v.note.key) - f64::from(ROOT);
            let speed = ratio * ((key + semitones) / 12.0).exp2();
            let reader = sinc.at_speed(speed);
            for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                if v.at >= frames.len() as f64 || v.level.settled() == Some(0.0) {
                    return false;
                }
                let gain = v.gain * v.level.advance();
                let [a, b] = reader.read(frames, v.at);
                *l += a * gain;
                *r += b * gain;
                v.at += speed;
            }
            v.at < frames.len() as f64
        });
    }
}
