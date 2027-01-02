//! 시험용 재생 노드. WAV 하나를 빠르거나 느리게 틀어 음높이를 바꾸는 것이 전부다.
//!
//! 샘플러가 아니다. 진짜 샘플러가 생기면(plan.md의 2.5) 지운다.

use std::sync::Arc;
use tunedora_base::Sample;

const VOICES: usize = 64;
const FADE_SECONDS: f32 = 0.005;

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
    /// 사라지는 중이면 1에서 0으로 줄어든다
    fade: Option<f32>,
}

pub struct Player {
    sample: Arc<Sample>,
    mode: Playback,
    /// 원래 높이로 트는 건반
    root: u8,
    rate: u32,
    voices: [Option<Voice>; VOICES],
}

impl Player {
    pub fn new(sample: Arc<Sample>, mode: Playback, root: u8, rate: u32) -> Self {
        Self {
            sample,
            mode,
            root,
            rate,
            voices: [None; VOICES],
        }
    }

    /// 장치가 바뀌었을 때. 울리던 것은 그친다
    pub fn set_rate(&mut self, rate: u32) {
        self.rate = rate;
        self.voices = [None; VOICES];
    }

    pub fn on(&mut self, id: u32, key: u8, gain: f32) {
        let semitones = f64::from(key) - f64::from(self.root);
        let voice = Voice {
            id,
            at: 0.0,
            step: f64::from(self.sample.rate) / f64::from(self.rate.max(1))
                * (semitones / 12.0).exp2(),
            gain,
            fade: None,
        };
        // 빈 자리가 없으면 가장 오래 튼 것을 밀어낸다
        let played = |v: &Option<Voice>| v.map_or(f64::INFINITY, |v| v.at / v.step);
        if let Some(slot) = self
            .voices
            .iter_mut()
            .max_by(|a, b| played(a).total_cmp(&played(b)))
        {
            *slot = Some(voice);
        }
    }

    /// 손을 뗐다
    pub fn off(&mut self, id: u32) {
        if self.mode == Playback::Loop {
            self.fade(|v| v.id == id);
        }
    }

    /// 튀지 않게 5ms 동안 줄여서 모두 그친다
    pub fn hush(&mut self) {
        self.fade(|_| true);
    }

    fn fade(&mut self, want: impl Fn(&Voice) -> bool) {
        for v in self.voices.iter_mut().flatten() {
            if want(v) && v.fade.is_none() {
                v.fade = Some(1.0);
            }
        }
    }

    /// `out`에 더한다
    pub fn render(&mut self, out: &mut [[f32; 2]]) {
        let drop = 1.0 / (FADE_SECONDS * self.rate as f32).max(1.0);
        let (frames, looping) = (&self.sample.frames, self.mode == Playback::Loop);
        for slot in &mut self.voices {
            let Some(v) = slot else { continue };
            let mut alive = !frames.is_empty();
            for o in out.iter_mut() {
                if !alive {
                    break;
                }
                let level = v.gain * v.fade.unwrap_or(1.0);
                let [l, r] = read(frames, v.at, looping);
                o[0] += l * level;
                o[1] += r * level;
                v.at += v.step;
                if v.at >= frames.len() as f64 {
                    if looping {
                        v.at %= frames.len() as f64;
                    } else {
                        alive = false;
                    }
                }
                if let Some(f) = &mut v.fade {
                    *f -= drop;
                    alive &= *f > 0.0;
                }
            }
            if !alive {
                *slot = None;
            }
        }
    }

    #[cfg(test)]
    pub fn sounding(&self) -> usize {
        self.voices.iter().flatten().count()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(rate: u32, len: usize) -> Arc<Sample> {
        let frames = (0..len).map(|n| [n as f32 + 1.0; 2]).collect();
        Arc::new(Sample { rate, frames })
    }

    #[test]
    fn own_key_plays_the_sample_as_is() {
        let mut p = Player::new(ramp(48_000, 100), Playback::OneShot, 60, 48_000);
        p.on(0, 60, 1.0);
        let mut out = [[0.0; 2]; 100];
        p.render(&mut out);
        assert!(out.iter().enumerate().all(|(n, o)| o[0] == n as f32 + 1.0));
        assert_eq!(p.sounding(), 0);
    }

    #[test]
    fn octave_up_takes_half_the_time_and_rate_is_matched() {
        let count = |sample_rate, key| {
            let mut p = Player::new(ramp(sample_rate, 1000), Playback::OneShot, 60, 48_000);
            p.on(0, key, 1.0);
            let mut n = 0;
            while p.sounding() > 0 {
                p.render(&mut [[0.0; 2]; 1]);
                n += 1;
            }
            n
        };
        assert_eq!(count(48_000, 72), 500);
        assert_eq!(count(24_000, 60), 2000);
    }

    #[test]
    fn loop_rings_until_released() {
        let mut p = Player::new(ramp(48_000, 64), Playback::Loop, 60, 48_000);
        p.on(7, 60, 1.0);
        let mut out = [[0.0; 2]; 1024];
        p.render(&mut out);
        assert_eq!(p.sounding(), 1);
        p.off(8);
        p.render(&mut out);
        assert_eq!(p.sounding(), 1);
        p.off(7);
        p.render(&mut out); // 5ms는 240샘플이다
        assert_eq!(p.sounding(), 0);
    }

    #[test]
    fn never_more_voices_than_slots() {
        let mut p = Player::new(ramp(48_000, 64), Playback::Loop, 60, 48_000);
        for id in 0..200 {
            p.on(id, 60, 1.0);
            p.render(&mut [[0.0; 2]; 3]);
        }
        assert_eq!(p.sounding(), VOICES);
        p.hush();
        p.render(&mut [[0.0; 2]; 512]);
        assert_eq!(p.sounding(), 0);
    }
}
