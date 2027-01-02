//! 소리가 다음 인서트로 가는 길. 늦추고, 튀지 않게 열고 닫는다.
//!
//! 여닫는 문은 줄의 **들어가는 쪽**에 있다. 길마다 늦추는 양이 달라도 같은 소리에서 닫고 열리므로,
//! 옛 길과 새 길이 도착하는 곳에서 저절로 맞물린다. 나오는 쪽의 음량은 늦추는 양을 바꿀 때만 쓴다.

use crate::node::MAX_BLOCK;
use tunedora_dsp::Ramp;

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

    fn len(&self) -> u64 {
        self.frames.len() as u64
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
pub(crate) struct Edge {
    pub generation: u32,
    /// 들어가는 문
    gate: Ramp,
    /// 나오는 음량
    tap: Ramp,
    line: Option<Box<DelayLine>>,
    /// 지금 늦추는 양
    delay: u32,
    /// 마지막으로 들은, 늦춰야 할 양
    target: u32,
    /// 이 길이 생긴 뒤로 지나간 샘플 수
    written: u64,
    /// 줄에서 뒤로 이만큼까지는 읽어도 된다. 줄을 막 꽂았으면 0이다
    filled: u64,
    /// 문이 닫힌 뒤로 지나간 샘플 수. 이만큼은 줄에 무음만 있다
    silent: u64,
    /// 닫으라고 한 뒤로 지나간 샘플 수
    waited: u64,
}

/// 이번 블록에 길이 할 일
pub(crate) struct Work {
    pub on: bool,
    pub delay: u32,
    /// 닫을 때, 보내는 쪽 안에 남은 소리가 다 나올 때까지 기다리는 샘플 수
    pub linger: u32,
    /// 이 길이 닿는 곳에서 마스터를 나갈 때까지의 샘플 수
    pub rest: u32,
    pub fade: u32,
}

/// 한 번도 소리가 지나간 적이 없다
const NEVER: u64 = u64::MAX / 2;

impl Default for Edge {
    fn default() -> Self {
        Self {
            generation: 0,
            gate: Ramp::new(0.0),
            tap: Ramp::new(1.0),
            line: None,
            delay: 0,
            target: 0,
            written: 0,
            filled: NEVER,
            silent: NEVER,
            waited: 0,
        }
    }
}

impl Edge {
    /// `open`이면 처음부터 열려 있다
    pub fn install(&mut self, generation: u32, line: &mut Option<Box<DelayLine>>, open: bool) {
        if self.generation != generation {
            let gate = Ramp::new(if open { 1.0 } else { 0.0 });
            let old = std::mem::take(self);
            (self.generation, self.gate) = (generation, gate);
            self.line = std::mem::replace(line, old.line);
            return;
        }
        match (&mut *line, &self.line) {
            (Some(new), Some(old)) => {
                new.take_over(old, self.written);
                self.filled = self.filled.min(old.len());
            }
            _ => self.filled = 0,
        }
        std::mem::swap(&mut self.line, line);
    }

    /// `from`을 늦춰서 `to`에 더한다. 바꾸는 일이 모두 끝났으면 참
    pub fn run(&mut self, work: &Work, from: &[[f32; 2]], to: &mut [[f32; 2]]) -> bool {
        let mut at = 0;
        while at < from.len() {
            // 무엇이 바뀌는 샘플까지만 한 번에 간다. 블록을 어떻게 잘라도 같은 자리에서 바뀐다
            let left = (from.len() - at) as u64;
            let next = left.min(self.steer(work)).max(1) as usize;
            self.flow(&from[at..at + next], &mut to[at..at + next]);
            at += next;
            if !work.on {
                self.waited += next as u64;
            }
        }
        if work.on {
            let whole = |r: &Ramp| r.settled() == Some(1.0);
            self.delay == work.delay && whole(&self.gate) && whole(&self.tap)
        } else {
            // 다음 인서트들 안에 남은 소리까지 다 나와야 끝난 것이다. 그 전에 지연을 바꾸면 두 번 들린다
            let inside = u64::from(self.delay) + u64::from(work.rest);
            self.gate.settled() == Some(0.0) && self.silent >= inside
        }
    }

    /// 할 일에 맞춰 문과 음량을 정하고, 다음에 다시 볼 때까지의 샘플 수를 돌려준다
    fn steer(&mut self, work: &Work) -> u64 {
        let mut next = u64::MAX;
        if work.on {
            self.waited = 0;
            self.gate.set(1.0, work.fade);
        } else {
            let wait = u64::from(work.linger);
            if self.waited >= wait {
                self.gate.set(0.0, work.fade);
            } else {
                next = wait - self.waited;
            }
        }
        let want = u64::from(work.delay);
        if self.target != work.delay {
            // 이미 낸 소리를 다시 읽으면 안 된다. 그 사이 다른 길로 넘어간 소리면 두 번 들린다.
            // 아직 내지 않은 것과 이제부터 들어오는 것만 쓴다
            self.target = work.delay;
            self.filled = self.filled.min(self.delay.into());
        }
        if self.delay != work.delay && work.on {
            // 늦추는 양은 소리가 나오지 않는 동안에만 바꾼다. 섞으면 빗살 같은 소리가 난다
            if self.silent >= want.max(self.delay.into()) {
                self.delay = work.delay;
            } else if self.filled < want {
                // 이미 내리던 중이었으면 도로 올린다. 찰 때까지 비어 있으면 안 된다
                self.tap.set(1.0, work.fade);
                next = next.min(want - self.filled);
            } else if self.tap.settled() == Some(0.0) {
                self.delay = work.delay;
            } else {
                self.tap.set(0.0, work.fade);
                next = next.min(self.tap.left().into());
            }
        }
        if self.delay == work.delay || !work.on {
            self.tap.set(1.0, work.fade);
        }
        next
    }

    fn flow(&mut self, from: &[[f32; 2]], to: &mut [[f32; 2]]) {
        let closed = self.gate.settled() == Some(0.0);
        match &mut self.line {
            None => {
                for (to, from) in to.iter_mut().zip(from) {
                    let gain = self.gate.advance() * self.tap.advance();
                    to[0] += from[0] * gain;
                    to[1] += from[1] * gain;
                }
            }
            Some(line) => {
                let mask = line.mask();
                let mut n = self.written as usize;
                for (to, from) in to.iter_mut().zip(from) {
                    let gate = self.gate.advance();
                    line.frames[n & mask] = [from[0] * gate, from[1] * gate];
                    let gain = self.tap.advance();
                    let [l, r] = line.frames[n.wrapping_sub(self.delay as usize) & mask];
                    to[0] += l * gain;
                    to[1] += r * gain;
                    n = n.wrapping_add(1);
                }
            }
        }
        let frames = from.len() as u64;
        self.written += frames;
        self.filled = (self.filled + frames).min(NEVER);
        self.silent = if closed {
            (self.silent + frames).min(NEVER)
        } else {
            0
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Work = Work {
        on: true,
        delay: 0,
        linger: 0,
        rest: 0,
        fade: 10,
    };

    fn run(e: &mut Edge, work: &Work, from: &[f32]) -> (Vec<f32>, bool) {
        let from: Vec<[f32; 2]> = from.iter().map(|s| [*s; 2]).collect();
        let mut to = vec![[0.0; 2]; from.len()];
        let done = e.run(work, &from, &mut to);
        (to.iter().map(|o| o[0]).collect(), done)
    }

    fn edge(delay: u32, open: bool) -> Edge {
        let mut e = Edge::default();
        e.install(1, &mut Some(DelayLine::for_delay(delay)), open);
        e
    }

    #[test]
    fn delays_by_exactly_what_was_asked() {
        for delay in [1, 7, 100, 1024] {
            let mut e = edge(delay, true);
            let input: Vec<f32> = (1..=3000).map(|n| n as f32).collect();
            let mut out = Vec::new();
            for block in input.chunks(333) {
                out.extend(run(&mut e, &Work { delay, ..ON }, block).0);
            }
            let delay = delay as usize;
            assert!(out[..delay].iter().all(|s| *s == 0.0));
            assert_eq!(out[delay..], input[..3000 - delay]);
        }
    }

    /// 늦추는 양이 다른 두 길 사이를 옮겨도 도착하는 곳에서는 내내 같다
    #[test]
    fn two_ways_of_different_length_hand_over_without_a_dent() {
        for (a, b) in [(0, 500), (500, 0), (70, 3000)] {
            let (mut old, mut new) = (edge(a, true), edge(b, false));
            let way = |on, delay| Work { on, delay, ..ON };
            for _ in 0..40 {
                run(&mut old, &way(true, a), &[1.0; 100]);
            }
            let mut out = Vec::new();
            for _ in 0..60 {
                let x = run(&mut old, &way(false, a), &[1.0; 100]).0;
                let y = run(&mut new, &way(true, b), &[1.0; 100]).0;
                out.push((x, y));
            }
            // 뒤에서 남은 만큼 더 늦는 것과 같다
            let (x, y): (Vec<_>, Vec<_>) = out.into_iter().unzip();
            let (x, y) = (x.concat(), y.concat());
            let most = a.max(b) as usize;
            for n in most..3000 {
                let sum = x[n - (most - a as usize)] + y[n - (most - b as usize)];
                assert!((sum - 1.0).abs() < 1e-5, "{a} {b} {n}: {sum}");
            }
        }
    }

    #[test]
    fn closing_waits_for_what_is_left_inside() {
        let mut e = edge(0, true);
        run(&mut e, &ON, &[1.0; 50]);
        let close = Work {
            on: false,
            linger: 70,
            ..ON
        };
        let (a, done) = run(&mut e, &close, &[1.0; 50]);
        assert!(!done && a.iter().all(|s| *s == 1.0));
        let (b, done) = run(&mut e, &close, &[1.0; 50]);
        assert!(done && b[..20].iter().all(|s| *s == 1.0));
        assert!(b[30..].iter().all(|s| *s == 0.0));
    }

    /// 줄이 새것이어서 담긴 것이 없으면, 다 찰 때까지 옛 자리를 그대로 읽는다
    #[test]
    fn a_longer_delay_waits_until_there_is_something_to_read() {
        let mut e = Edge::default();
        e.install(1, &mut None, true);
        run(&mut e, &ON, &[1.0; 50]);
        e.install(1, &mut Some(DelayLine::for_delay(300)), false);
        let late = Work { delay: 300, ..ON };
        let (out, _) = run(&mut e, &late, &[1.0; 400]);
        let dent = out.iter().filter(|s| **s < 1.0).count();
        assert!(out[..300].iter().all(|s| *s == 1.0));
        // 10샘플 동안 줄이고 10샘플 동안 올린다
        assert!((18..=20).contains(&dent), "{dent}");
        assert!(run(&mut e, &late, &[1.0; 50]).1);
    }

    #[test]
    fn a_longer_line_keeps_what_was_in_the_old_one() {
        let mut e = edge(100, true);
        let way = Work { delay: 100, ..ON };
        let input: Vec<f32> = (1..=2000).map(|n| n as f32).collect();
        run(&mut e, &way, &input[..1000]);
        e.install(1, &mut Some(DelayLine::for_delay(5000)), false);
        assert_eq!(run(&mut e, &way, &input[1000..]).0, input[900..1900]);
    }
}
