//! 줄에 바로 놓은 소리를 튼다.

use std::sync::Arc;
use tunedora_base::Sample;
use tunedora_dsp::{Ramp, fade_frames};
use tunedora_model::ClipId;

const VOICES: usize = 256;
/// 자른 자리에서 튀지 않게 하는 길이
const EDGE: u32 = 64;

/// 어느 클립을 어디서부터 트는가. 이것이 같으면 이어서 튼다
#[derive(Clone)]
pub(crate) struct ClipSound {
    pub clip: ClipId,
    pub channel: u32,
    pub sample: Arc<Sample>,
    /// 원본에서 트는 구간
    pub from: u64,
    pub to: u64,
    pub gain: f32,
}

struct Voice {
    sound: ClipSound,
    /// 다음에 낼 샘플의 자리
    at: u64,
    /// 이번 블록에서 소리를 내기 시작하는 자리
    begins: u32,
    /// 이번 블록에서 줄이기 시작하는 자리
    releases: Option<u32>,
    /// 꺼지는 중이다
    leaving: bool,
    level: Ramp,
    gain: Ramp,
    /// 자른 끝으로 가면서 줄이는 음량
    tail: Ramp,
    /// 이번 구간에도 있어야 하는가
    wanted: bool,
}

pub(crate) struct ClipVoices {
    voices: Box<[Option<Voice>]>,
    fade: u32,
}

impl ClipVoices {
    pub fn new(rate: u32) -> Self {
        Self {
            voices: (0..VOICES).map(|_| None).collect(),
            fade: fade_frames(rate),
        }
    }

    /// 구간 하나를 맞추기 시작한다. 이어서 [`Self::want`]를 부르고 [`Self::release_unwanted`]로 끝낸다
    pub fn begin(&mut self) {
        self.voices
            .iter_mut()
            .flatten()
            .for_each(|v| v.wanted = false);
    }

    /// 블록의 `offset`에서 원본의 `at`번째 샘플을 내고 있어야 한다. 자리가 없으면 거짓
    pub fn want(&mut self, sound: &ClipSound, at: u64, offset: u32) -> bool {
        let same = |v: &Voice| {
            !v.leaving
                && v.releases.is_none()
                && v.sound.clip == sound.clip
                && v.sound.channel == sound.channel
                && Arc::ptr_eq(&v.sound.sample, &sound.sample)
                && v.at == at
                && v.begins <= offset
        };
        if let Some(v) = self.voices.iter_mut().flatten().find(|v| same(v)) {
            v.wanted = true;
            v.sound.to = sound.to;
            v.gain.set(sound.gain, self.fade);
            return true;
        }
        let Some(slot) = self.voices.iter_mut().find(|v| v.is_none()) else {
            return false;
        };
        // 소리의 진짜 처음이면 그대로 낸다. 잘라 둔 자리나 중간이면 짧게 올린다
        let rise = match at {
            0 => 0,
            at if at == sound.from => EDGE,
            _ => self.fade,
        };
        let mut level = Ramp::new(if rise == 0 { 1.0 } else { 0.0 });
        level.set(1.0, rise);
        *slot = Some(Voice {
            sound: sound.clone(),
            at,
            begins: offset,
            releases: None,
            leaving: false,
            level,
            gain: Ramp::new(sound.gain),
            tail: Ramp::new(1.0),
            wanted: true,
        });
        true
    }

    /// 이 구간에 없어야 할 것을 `offset`부터 줄인다
    pub fn release_unwanted(&mut self, offset: u32) {
        for v in self.voices.iter_mut().flatten().filter(|v| !v.wanted) {
            v.releases.get_or_insert(offset);
        }
    }

    /// 모두 `offset`부터 줄인다
    pub fn release_all(&mut self, offset: u32) {
        self.begin();
        self.release_unwanted(offset);
    }

    /// 한 채널의 소리를 `out`에 더한다. 하나라도 울렸으면 참
    pub fn render(&mut self, channel: u32, out: &mut [[f32; 2]]) -> bool {
        let mut sounded = false;
        for slot in &mut self.voices {
            let Some(v) = slot else { continue };
            if v.sound.channel == channel {
                sounded = true;
                if !v.render(out, self.fade) {
                    // 샘플은 메인이 하나 더 들고 있다. 여기서 해제되지 않는다
                    *slot = None;
                }
            }
        }
        sounded
    }

    /// 계획에서 사라진 채널의 것을 버린다. 그 채널은 이미 소리가 나지 않는다
    pub fn keep(&mut self, channels: impl Fn(u32) -> Option<u32>) {
        for slot in &mut self.voices {
            let Some(v) = slot else { continue };
            match channels(v.sound.channel) {
                Some(now) => v.sound.channel = now,
                None => *slot = None,
            }
        }
    }

    pub fn clear(&mut self) {
        self.voices.iter_mut().for_each(|v| *v = None);
    }
}

impl Voice {
    /// 더 낼 것이 남았으면 참
    fn render(&mut self, out: &mut [[f32; 2]], fade: u32) -> bool {
        let frames = &self.sound.sample.frames;
        // 끝까지 트는 소리는 제 모양대로 끝나게 둔다
        let natural = self.sound.to >= frames.len() as u64;
        let end = self.sound.to.min(frames.len() as u64);
        let first = std::mem::take(&mut self.begins) as usize;
        for (n, o) in out.iter_mut().enumerate().skip(first) {
            if self.releases.is_some_and(|r| r as usize == n) {
                self.leaving = true;
                self.level.set(0.0, fade);
            }
            let Some(frame) = frames.get(self.at as usize) else {
                return false;
            };
            // 끝을 재생 자리 바로 뒤로 당기면 줄일 틈이 모자란다. 그때는 끝을 조금 넘겨서라도 줄인다
            let ends = !natural && end.saturating_sub(self.at) <= EDGE.into();
            self.tail.set(if ends { 0.0 } else { 1.0 }, EDGE);
            let level = self.level.advance() * self.gain.advance() * self.tail.advance();
            let silent = |r: &Ramp| r.settled() == Some(0.0);
            if (self.leaving && silent(&self.level)) || silent(&self.tail) {
                return false;
            }
            o[0] += frame[0] * level;
            o[1] += frame[1] * level;
            self.at += 1;
        }
        self.releases = None;
        true
    }
}
