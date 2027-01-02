//! 소리가 다음 인서트로 가는 길. 늦추고, 튀지 않게 열고 닫는다.

use crate::node::MAX_BLOCK;
use crate::ramp::Ramp;

/// 지난 소리를 담아 두는 고리
pub(crate) struct DelayLine {
    frames: Box<[[f32; 2]]>,
}

impl DelayLine {
    /// `delay`만큼 늦출 수 있는 줄
    pub fn for_delay(delay: u32) -> Box<Self> {
        let size = (delay as usize + MAX_BLOCK).next_power_of_two();
        Box::new(Self {
            frames: vec![[0.0; 2]; size].into(),
        })
    }

    fn mask(&self) -> usize {
        self.frames.len() - 1
    }

    /// 짧은 줄에 담긴 것을 옮긴다. 둘 다 지금까지 `written`개를 썼다
    fn take_over(&mut self, old: &Self, written: u64) {
        let (new_mask, old_mask) = (self.mask(), old.mask());
        for back in 1..=old.frames.len().min(self.frames.len()) {
            let n = (written as usize).wrapping_sub(back);
            self.frames[n & new_mask] = old.frames[n & old_mask];
        }
    }
}

/// 오디오 스레드가 소유한다
#[derive(Default)]
pub(crate) struct Edge {
    pub generation: u32,
    gain: Ramp,
    line: Option<Box<DelayLine>>,
    /// 지금 늦추는 양
    delay: u32,
    /// 이 길이 생긴 뒤로 지나간 샘플 수
    written: u64,
    /// 줄이 차서 열기 시작했다
    pub open: bool,
}

/// 이번 블록에 길이 할 일
pub(crate) struct Work {
    pub on: bool,
    pub delay: u32,
    /// 닫기를 기다려야 하면 거짓
    pub may_close: bool,
    pub fade: u32,
}

impl Edge {
    pub fn install(&mut self, generation: u32, line: &mut Option<Box<DelayLine>>, open: bool) {
        if self.generation != generation {
            std::mem::swap(&mut self.line, line);
            self.generation = generation;
            self.gain = Ramp::new(if open { 1.0 } else { 0.0 });
            (self.delay, self.written, self.open) = (0, 0, open);
            return;
        }
        if let (Some(new), Some(old)) = (&mut *line, &self.line) {
            new.take_over(old, self.written);
        }
        std::mem::swap(&mut self.line, line);
    }

    /// `from`을 늦춰서 `to`에 더한다. 바꾸는 일이 모두 끝났으면 참
    pub fn run(&mut self, work: &Work, from: &[[f32; 2]], to: &mut [[f32; 2]]) -> bool {
        // 늦추는 양은 소리가 완전히 닫힌 동안에만 바꾼다. 섞으면 빗살 같은 소리가 난다
        if self.delay != work.delay && (self.gain.settled() == Some(0.0) || self.written == 0) {
            self.delay = work.delay;
        }
        let right = self.delay == work.delay;
        let full = self.written >= u64::from(work.delay);
        let close = !right || (!work.on && work.may_close);
        if close {
            self.gain.set(0.0, work.fade);
        } else if work.on && full {
            self.gain.set(1.0, work.fade);
        }
        self.open = work.on && right && full;

        match &mut self.line {
            None => {
                for (to, from) in to.iter_mut().zip(from) {
                    let gain = self.gain.advance();
                    to[0] += from[0] * gain;
                    to[1] += from[1] * gain;
                }
            }
            Some(line) => {
                let mask = line.mask();
                let mut n = self.written as usize;
                for (to, from) in to.iter_mut().zip(from) {
                    line.frames[n & mask] = *from;
                    let gain = self.gain.advance();
                    let [l, r] = line.frames[n.wrapping_sub(self.delay as usize) & mask];
                    to[0] += l * gain;
                    to[1] += r * gain;
                    n = n.wrapping_add(1);
                }
            }
        }
        self.written += from.len() as u64;
        right && self.gain.settled() == Some(if work.on { 1.0 } else { 0.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(e: &mut Edge, on: bool, delay: u32, from: &[f32]) -> (Vec<f32>, bool) {
        let from: Vec<[f32; 2]> = from.iter().map(|s| [*s; 2]).collect();
        let mut to = vec![[0.0; 2]; from.len()];
        let work = Work {
            on,
            delay,
            may_close: true,
            fade: 10,
        };
        let done = e.run(&work, &from, &mut to);
        (to.iter().map(|o| o[0]).collect(), done)
    }

    #[test]
    fn delays_by_exactly_what_was_asked() {
        for delay in [1, 7, 100, 1024] {
            let mut e = Edge::default();
            e.install(1, &mut Some(DelayLine::for_delay(delay)), true);
            let input: Vec<f32> = (1..=3000).map(|n| n as f32).collect();
            let mut out = Vec::new();
            for block in input.chunks(333) {
                out.extend(run(&mut e, true, delay, block).0);
            }
            let delay = delay as usize;
            assert!(out[..delay].iter().all(|s| *s == 0.0));
            assert_eq!(out[delay..], input[..3000 - delay]);
        }
    }

    #[test]
    fn a_new_way_opens_only_when_its_line_is_full() {
        let mut e = Edge::default();
        e.install(1, &mut Some(DelayLine::for_delay(100)), false);
        assert!(
            run(&mut e, true, 100, &[1.0; 100])
                .0
                .iter()
                .all(|s| *s == 0.0)
        );
        assert!(!e.open);
        let (out, done) = run(&mut e, true, 100, &[1.0; 20]);
        assert!(done && e.open);
        assert!((out[0] - 0.1).abs() < 1e-6 && out[9..].iter().all(|s| *s == 1.0));
    }

    #[test]
    fn changing_the_delay_goes_through_silence() {
        let mut e = Edge::default();
        e.install(1, &mut Some(DelayLine::for_delay(0)), true);
        run(&mut e, true, 0, &[1.0; 50]);
        // 더 긴 줄을 꽂아도 담긴 것은 이어진다
        e.install(1, &mut Some(DelayLine::for_delay(2000)), false);
        let (out, done) = run(&mut e, true, 30, &[1.0; 50]);
        assert!(!done && out[9..].iter().all(|s| *s == 0.0));
        let (out, done) = run(&mut e, true, 30, &[1.0; 50]);
        assert!(done && out[9..].iter().all(|s| *s == 1.0));
    }
}
