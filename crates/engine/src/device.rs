//! 장치가 달라고 할 때마다 블록을 만들어 주는 루프. 장치가 무엇인지는 `OutputPort` 뒤에 있다.

use crate::core::{BlockTime, EngineCore};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;
use tunedora_base::Qpc;
use tunedora_base::rt::RtScope;

/// 장치가 이만큼 조용하면 사라진 것으로 본다
pub const WAIT_LIMIT: Duration = Duration::from_millis(500);

pub trait OutputPort {
    fn rate(&self) -> u32;
    fn channels(&self) -> usize;
    /// 한 번에 달라고 하는 샘플 수
    fn period(&self) -> u32;
    fn now(&self) -> Qpc;
    fn wait(&mut self, limit: Duration) -> Result<Wake, Lost>;
    /// 아직 가져가지 않은 샘플 수
    fn padding(&mut self) -> Result<u32, Lost>;
    fn clock(&mut self) -> Option<StreamClock>;
    fn write(&mut self, frames: u32, fill: &mut dyn FnMut(&mut [f32])) -> Result<(), Lost>;
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Wake {
    Ready,
    Stop,
    TimedOut,
}

/// 장치를 잃었다. 숫자는 운영체제의 오류 번호다
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Lost(pub i32);

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct StreamClock {
    /// `at`까지 들린 샘플 수
    pub played: f64,
    pub at: Qpc,
    /// 지금까지 쓴 샘플 수
    pub written: u64,
}

/// 루프가 끝난 까닭
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    Stopped,
    TimedOut,
    Lost(Lost),
}

/// 멈추라고 할 때까지 돈다. 안에서는 할당하지도 락을 잡지도 않는다
pub fn run(port: &mut impl OutputPort, core: &mut EngineCore) -> Exit {
    let _rt = RtScope::enter();
    let exit = turn(port, core).unwrap_or_else(Exit::Lost);
    core.rest();
    exit
}

fn turn(port: &mut impl OutputPort, core: &mut EngineCore) -> Result<Exit, Lost> {
    let (rate, period, channels) = (port.rate(), port.period(), port.channels());
    let mut signal = SignalClock::new(period, rate);
    let mut gaps = GapWatch::new(rate);
    loop {
        match port.wait(WAIT_LIMIT)? {
            Wake::Stop => return Ok(Exit::Stopped),
            Wake::TimedOut => return Ok(Exit::TimedOut),
            Wake::Ready => {}
        }
        let woke = port.now();
        let start = signal.woke(woke);
        core.stats.wake.add(woke.since(start));

        let padding = port.padding()?;
        let asked = port.now();
        let clock = port.clock();
        core.stats.clock_call.add(port.now().since(asked));
        if clock.is_some_and(|c| gaps.gap(c)) {
            core.meters.underruns.fetch_add(1, Relaxed);
        }
        // 늦은 뒤에는 신호가 몰려 온다. 이미 한 블록이 기다리고 있으면 더 쌓지 않는다.
        // 쌓으면 그 뒤로 계속 한 블록씩 늦게 들린다.
        if padding >= period {
            continue;
        }

        let heard = clock.map(|c| {
            let waiting = c.written as f64 - c.played;
            c.at.plus_frames(waiting.max(0.0) as i64, rate)
        });
        let began = port.now();
        if let Some(heard) = heard {
            core.stats.output.add(heard.since(began));
        }
        port.write(period, &mut |out| {
            core.fill(out, channels, BlockTime { start, heard });
        })?;
        let done = port.now();
        core.stats.process.add(done.since(began));
        if done > deadline(start, period, rate) {
            core.stats.late_blocks += 1;
        }
    }
}

/// 블록을 다 만들었어야 할 때. 블록 길이의 4분의 3이다 `[측정]`
pub fn deadline(start: Qpc, frames: u32, rate: u32) -> Qpc {
    start.plus_frames(i64::from(frames) * 3 / 4, rate)
}

/// 장치가 신호했어야 할 때를 어림한다.
///
/// 깨어난 때는 늦을 수 있어도 이를 수는 없다. 그래서 앞 신호에 한 블록을 더한 때와
/// 깨어난 때 가운데 이른 쪽을 고른다.
pub struct SignalClock {
    period: u32,
    rate: u32,
    last: Option<Qpc>,
}

/// 장치의 시계가 컴퓨터의 시계보다 느릴 때 따라잡는 양. 1초에 0.2ms
const DRIFT_PPM: i64 = 200;

impl SignalClock {
    pub fn new(period: u32, rate: u32) -> Self {
        Self {
            period,
            rate,
            last: None,
        }
    }

    pub fn woke(&mut self, at: Qpc) -> Qpc {
        let Some(last) = self.last else {
            self.last = Some(at);
            return at;
        };
        let one = last.plus_frames(i64::from(self.period), self.rate).0 - last.0;
        let next = Qpc(last.0 + one + one * DRIFT_PPM / 1_000_000);
        let start = next.min(at);
        // 한 블록 넘게 잠들었으면 그 사이의 신호는 하나로 합쳐져 왔다. 다음 것은 마지막 신호에서 센다
        let missed = (at.0 - start.0) / one.max(1);
        self.last = Some(Qpc(start.0 + missed * one));
        start
    }
}

/// 소리가 끊겼는지 본다.
///
/// 줄 것이 없으면 장치의 재생 위치는 멈추고 시간만 흐른다. 그래서 위치가 시간보다 갑자기
/// 뒤로 밀리면 그만큼 끊긴 것이다. 남은 양이 0인 것으로는 알 수 없다. 공유 모드에서는
/// 장치가 마지막 블록을 막 가져간 정상일 때도 0이다.
pub struct GapWatch {
    rate: f64,
    behind: Option<f64>,
    settle: u32,
    /// 위치가 앞으로 튄 채로 지난 블록 수
    ahead: u32,
}

/// 이보다 많이 밀리면 끊긴 것이다. 정상일 때의 흔들림은 0.1ms쯤이다 `[측정]`
const GAP_MS: f64 = 1.0;
/// 처음 몇 블록은 위치가 자리를 잡는 중이다
const SETTLE: u32 = 8;
/// 이만큼 지나도 돌아오지 않으면 그것을 보통으로 본다. 그러지 않으면 그 뒤로 끊긴 것을 놓친다
const AHEAD: u32 = 50;

impl GapWatch {
    pub fn new(rate: u32) -> Self {
        Self {
            rate: f64::from(rate.max(1)),
            behind: None,
            settle: SETTLE,
            ahead: 0,
        }
    }

    pub fn gap(&mut self, c: StreamClock) -> bool {
        if c.played <= 0.0 {
            return false;
        }
        let now = c.at.0 as f64 / 1e6 - c.played / self.rate * 1e3;
        let Some(usual) = self.behind.filter(|_| self.settle == 0) else {
            self.settle = self.settle.saturating_sub(1);
            self.behind = Some(now);
            return false;
        };
        let moved = now - usual;
        if moved > GAP_MS {
            self.behind = Some(now);
            return true;
        }
        // 두 시계가 조금씩 어긋나는 것은 천천히 따라간다.
        // 끊긴 동안 위치가 잠깐 앞으로 튀는 장치가 있다. 그것은 따라가지 않는다.
        if moved.abs() <= GAP_MS {
            self.behind = Some(usual + moved * 0.05);
            self.ahead = 0;
        } else if self.ahead < AHEAD {
            self.ahead += 1;
        } else {
            self.behind = Some(now);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 1_000_000;

    #[test]
    fn late_wake_does_not_move_the_deadline() {
        let mut s = SignalClock::new(480, 48_000);
        for n in 0..50 {
            s.woke(Qpc(n * 10 * MS));
        }
        // 50번째는 6ms 늦게 깨어났다
        let start = s.woke(Qpc(506 * MS));
        assert!((start.0 - 500 * MS).abs() < MS / 10, "{start:?}");
        let due = deadline(start, 480, 48_000);
        assert!((due.0 - 507_500_000).abs() < MS / 10);
        // 그다음은 제때다
        let next = s.woke(Qpc(510 * MS));
        assert!((next.0 - 510 * MS).abs() < MS / 10);
    }

    #[test]
    fn long_sleep_is_not_carried_over() {
        let mut s = SignalClock::new(480, 48_000);
        for n in 0..50 {
            s.woke(Qpc(n * 10 * MS));
        }
        let slept = Qpc(533 * MS);
        assert!(slept.since(s.woke(slept)) > Duration::from_millis(30));
        let next = Qpc(540 * MS);
        assert!(next.since(s.woke(next)) < Duration::from_millis(1));
    }

    /// 2027-01-02에 Realtek 장치에서 잰 것. 200번째 쓰기를 걸렀다
    #[test]
    fn a_skipped_write_is_one_gap() {
        let mut g = GapWatch::new(48_000);
        let mut count = 0;
        let mut see = |ms: f64, played: f64| {
            let at = Qpc((ms * 1e6) as i64);
            count += u32::from(g.gap(StreamClock {
                played,
                at,
                written: 0,
            }));
        };
        for n in 0..200 {
            see(10.0 * f64::from(n) + 10.15, 480.0 * f64::from(n));
        }
        // 위치가 잠깐 앞으로 튀었다가 멈춰 서고, 밀린 채로 다시 흐른다
        for (ms, played) in [(2004.26, 96_480.0), (2014.24, 96_480.0), (2024.3, 96_487.0)] {
            see(ms, played);
        }
        for n in 0..100 {
            see(
                2034.2 + 10.0 * f64::from(n),
                96_964.0 + 480.0 * f64::from(n),
            );
        }
        assert_eq!(count, 1);
    }

    #[test]
    fn slow_drift_is_not_a_gap() {
        let mut g = GapWatch::new(48_000);
        for n in 0..360_000u32 {
            let ms = 10.0 * f64::from(n) * 1.000_05;
            let c = StreamClock {
                played: 480.0 * f64::from(n),
                at: Qpc((ms * 1e6) as i64),
                written: 0,
            };
            assert!(!g.gap(c), "{n}");
        }
    }

    #[test]
    fn a_position_that_jumped_ahead_for_good_becomes_normal() {
        let mut w = GapWatch::new(48_000);
        let mut gaps = |from: i64, to: i64, ahead: i64| {
            (from..to)
                .filter(|n| {
                    w.gap(StreamClock {
                        played: ((n + 1) * 480 + ahead * 48) as f64,
                        at: Qpc(n * 10 * MS),
                        written: 0,
                    })
                })
                .count()
        };
        assert_eq!(gaps(0, 100, 0), 0);
        assert_eq!(gaps(100, 200, 20), 0);
        // 거기서 다시 5ms 밀리면 끊긴 것이다
        assert_eq!(gaps(200, 300, 15), 1);
    }
}
