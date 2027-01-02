use std::sync::Arc;
use tunedora_base::Sample;
use tunedora_dsp::{Ramp, fade_frames};
use tunedora_engine::{EventKind, NodeEvent, RtProcessor};

const VOICES: usize = 64;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Playback {
    /// 끝까지 한 번 튼다. 손을 떼도 멈추지 않는다
    OneShot,
    /// 누르는 동안 되풀이하고, 떼면 5ms 동안 사라진다
    Loop,
}

#[derive(Copy, Clone)]
struct Voice {
    id: u32,
    /// 샘플 안의 자리
    at: f64,
    step: f64,
    gain: f32,
    level: Ramp,
}

/// 엔진만 시험할 때 쓰는 악기. 엔진은 플러그인을 모르므로 진짜 샘플러를 부를 수 없다
pub struct SamplePlayer {
    sample: Arc<Sample>,
    mode: Playback,
    /// 원래 높이로 트는 건반
    root: u8,
    rate: u32,
    voices: [Option<Voice>; VOICES],
}

impl SamplePlayer {
    pub fn new(sample: Arc<Sample>, mode: Playback, root: u8, rate: u32) -> Self {
        Self {
            sample,
            mode,
            root,
            rate,
            voices: [None; VOICES],
        }
    }

    fn on(&mut self, id: u32, key: u8, gain: f32) {
        let semitones = f64::from(key) - f64::from(self.root);
        let rate = f64::from(self.sample.rate) / f64::from(self.rate.max(1));
        let voice = Voice {
            id,
            at: 0.0,
            step: rate * (semitones / 12.0).exp2(),
            gain,
            level: Ramp::new(1.0),
        };
        // 빈 자리가 없으면 가장 오래 튼 것을 밀어낸다
        let played = |v: &Option<Voice>| v.map_or(f64::INFINITY, |v| v.at / v.step);
        let oldest =
            |a: &&mut Option<Voice>, b: &&mut Option<Voice>| played(a).total_cmp(&played(b));
        if let Some(slot) = self.voices.iter_mut().max_by(oldest) {
            *slot = Some(voice);
        }
    }

    fn render(&mut self, out: &mut [[f32; 2]]) {
        let (frames, looping) = (&self.sample.frames, self.mode == Playback::Loop);
        let length = frames.len() as f64;
        for slot in &mut self.voices {
            let Some(v) = slot else { continue };
            let mut alive = !frames.is_empty();
            for o in out.iter_mut() {
                let level = v.gain * v.level.advance();
                if !alive || v.level.settled() == Some(0.0) {
                    alive = false;
                    break;
                }
                let [l, r] = read(frames, v.at, looping);
                o[0] += l * level;
                o[1] += r * level;
                v.at += v.step;
                if v.at >= length {
                    alive = looping;
                    v.at %= length;
                }
            }
            if !alive {
                *slot = None;
            }
        }
    }
}

impl RtProcessor for SamplePlayer {
    fn process(&mut self, audio: &mut [[f32; 2]], events: &[NodeEvent]) {
        let mut from = 0;
        for e in events {
            let at = (e.at as usize).clamp(from, audio.len());
            self.render(&mut audio[from..at]);
            from = at;
            match e.kind {
                EventKind::On { key, vel } => self.on(e.id, key, vel),
                EventKind::Off { .. } if self.mode == Playback::Loop => {
                    let fade = fade_frames(self.rate);
                    let voices = self.voices.iter_mut().flatten();
                    voices
                        .filter(|v| v.id == e.id)
                        .for_each(|v| v.level.set(0.0, fade));
                }
                EventKind::Off { .. } | EventKind::Param(_) => {}
            }
        }
        self.render(&mut audio[from..]);
    }

    fn reset(&mut self) {
        self.voices = [None; VOICES];
    }
}

/// 두 샘플 사이는 곧은 선으로 잇는다. 자리가 정수면 원래 값 그대로다
fn read(frames: &[[f32; 2]], at: f64, looping: bool) -> [f32; 2] {
    let n = at as usize;
    let t = (at - n as f64) as f32;
    let a = frames.get(n).copied().unwrap_or_default();
    let next = match frames.get(n + 1) {
        Some(b) => *b,
        None if looping => frames.first().copied().unwrap_or_default(),
        None => [0.0; 2],
    };
    [a[0] + (next[0] - a[0]) * t, a[1] + (next[1] - a[1]) * t]
}
