//! 장치가 달라고 할 때마다 블록을 만들어 주는 루프. 장치가 무엇인지는 `OutputPort` 뒤에 있다.

use crate::core::{BlockRecord, BlockTime, EngineCore};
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
    /// 장치 버퍼의 길이
    fn buffer(&self) -> u32;
    /// 늘 미리 넣어 둘 여분의 블록 수
    fn spare(&self) -> u32;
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
    let mut gaps = GapWatch::new(period, rate);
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
        let gap = clock.map_or(Gap::default(), |c| gaps.look(c, start));
        core.meters.underruns.fetch_add(gap.late, Relaxed);
        core.meters.drops.fetch_add(gap.dropped, Relaxed);
        let mut record = BlockRecord {
            start,
            woke,
            done: None,
            padding,
            asked,
            played: clock.map_or(0.0, |c| c.played),
            written: clock.map_or(0, |c| c.written),
            gap: gap.late + gap.dropped,
        };
        // 정해 둔 만큼만 채운다. 늦은 뒤에는 신호가 몰려 와서, 올 때마다 쓰면 계속 늦게 들린다
        let free = port.buffer().saturating_sub(padding) / period;
        let room = (1 + port.spare())
            .saturating_sub(padding / period)
            .min(free);
        if room == 0 {
            core.stats.record(record);
            continue;
        }

        let heard = clock.map(|c| start.plus_frames(gaps.lead(c, start) as i64, rate));
        let began = port.now();
        if let Some(heard) = heard {
            core.stats.output.add(heard.since(began));
        }
        for n in 0..i64::from(room) {
            let later = |t: Qpc| t.plus_frames(n * i64::from(period), rate);
            let time = BlockTime {
                start: later(start),
                heard: heard.map(later),
            };
            port.write(period, &mut |out| core.fill(out, channels, time))?;
        }
        let done = port.now();
        core.stats.process.add(done.since(began));
        if done > deadline(start, period, rate) {
            core.stats.late_blocks += 1;
        }
        record.done = Some(done);
        core.stats.record(record);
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

/// 소리가 끊긴 횟수
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Gap {
    /// 우리가 제때 쓰지 못했다
    pub late: u32,
    /// Windows의 소리 엔진이 블록을 버렸다. 우리가 막을 수 없다
    pub dropped: u32,
}

/// 소리가 끊겼는지 본다. 장치가 알려 주는 재생 위치에서 두 가지를 따라간다.
///
/// - **밀림:** 줄 것이 없으면 재생 위치는 멈추고 시간만 흐른다. 위치가 시간보다 뒤로 밀린 채로
///   남으면 그만큼 비었다.
/// - **앞섬:** Windows의 소리 엔진은 스스로 늦으면 한 블록을 버리고 하나를 더 가져간다. 그러면
///   쓴 것이 한 블록만큼 더 앞선 채로 남는다. 정말로 늦게 들리는 것은 아니다.
///
/// 둘 다 스피커로 나가는 소리를 녹음해서 확인했다 `[측정]`. 잠깐 튀었다 돌아오는 것은 세지
/// 않는다. 남은 양이 0인 것으로는 알 수 없다. 공유 모드에서는 장치가 마지막 블록을 막 가져간
/// 정상일 때도 0이다.
pub struct GapWatch {
    rate: u32,
    period: f64,
    /// 지금 자리 잡은 값
    usual: Option<Level>,
    /// 새로 자리를 잡으려는 값과 거기 머문 블록 수
    next: (Level, u32),
    /// 자리 잡은 값을 벗어난 지 몇 블록째인가
    away: u32,
    settle: u32,
    /// 처음 자리를 잡은 뒤로 `ahead`가 바뀐 양. 실제 지연은 바뀌지 않았다
    overstated: f64,
}

/// 단위는 샘플
#[derive(Copy, Clone, Default)]
struct Level {
    behind: f64,
    ahead: f64,
}

/// 이보다 많이 밀리면 끊긴 것이다. 정상일 때의 흔들림은 0.1ms쯤이다 `[측정]`
const GAP_SECONDS: f64 = 0.001;
/// 처음 몇 블록은 위치가 자리를 잡는 중이다
const SETTLE: u32 = 8;
/// 이만큼 머물러야 자리를 잡은 것으로 본다
const HOLD: u32 = 5;
/// 이만큼 지나도 자리를 못 잡으면 거푸 끊기는 중이다
const RESTLESS: u32 = 10;

impl GapWatch {
    pub fn new(period: u32, rate: u32) -> Self {
        Self {
            rate,
            period: f64::from(period.max(1)),
            usual: None,
            next: (Level::default(), 0),
            away: 0,
            settle: SETTLE,
            overstated: 0.0,
        }
    }

    /// 신호한 때부터 이번에 쓰는 첫 샘플이 들릴 때까지의 샘플 수.
    ///
    /// 장치가 말하는 값은 소리 엔진이 블록을 버릴 때마다 늘지만 소리는 그대로 나간다. 그래서 처음
    /// 자리를 잡은 값을 쓴다.
    pub fn lead(&self, c: StreamClock, start: Qpc) -> f64 {
        match self.usual {
            Some(usual) if self.settle == 0 => usual.ahead - self.overstated,
            _ => self.level(c, start).ahead,
        }
    }

    fn level(&self, c: StreamClock, start: Qpc) -> Level {
        let since = |t: Qpc| c.at.frames_since(t, self.rate) as f64;
        Level {
            behind: since(Qpc(0)) - c.played,
            // 늦게 깨어난 만큼은 더 들렸다. 신호한 때의 값으로 본다
            ahead: c.written as f64 - c.played + since(start),
        }
    }

    /// 블록마다 한 번 부른다. `start`는 장치가 신호한 때다
    pub fn look(&mut self, c: StreamClock, start: Qpc) -> Gap {
        if c.played <= 0.0 {
            return Gap::default();
        }
        let now = self.level(c, start);
        let Some(usual) = self.usual.filter(|_| self.settle == 0) else {
            self.settle = self.settle.saturating_sub(1);
            self.usual = Some(now);
            return Gap::default();
        };
        if self.same(now, usual) {
            // 두 시계가 조금씩 어긋나는 것은 천천히 따라간다
            let drift = (now.ahead - usual.ahead) * 0.05;
            self.usual = Some(Level {
                behind: usual.behind + (now.behind - usual.behind) * 0.05,
                ahead: usual.ahead + drift,
            });
            self.overstated += drift;
            (self.next.1, self.away) = (0, 0);
            return Gap::default();
        }
        self.away += 1;
        self.next = match self.next {
            (next, blocks) if blocks > 0 && self.same(now, next) => (next, blocks + 1),
            _ => (now, 1),
        };
        let settled = self.next.1 >= HOLD;
        if !settled && self.away < RESTLESS {
            return Gap::default();
        }
        (self.usual, self.next.1, self.away) = (Some(now), 0, 0);
        let (lost, more) = (now.behind - usual.behind, now.ahead - usual.ahead);
        self.overstated += more;
        if lost > self.allowed() {
            // 거푸 끊기면 하나하나 가를 수 없다. 빈 길이로 어림한다
            let blocks = (lost / self.period).round().max(1.0) as u32;
            return Gap {
                late: if settled { 1 } else { blocks },
                dropped: 0,
            };
        }
        Gap {
            late: 0,
            dropped: u32::from(settled && more > self.period / 2.0),
        }
    }

    fn allowed(&self) -> f64 {
        GAP_SECONDS * f64::from(self.rate)
    }

    fn same(&self, a: Level, b: Level) -> bool {
        (a.behind - b.behind).abs() <= self.allowed()
            && (a.ahead - b.ahead).abs() <= self.period / 4.0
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

    /// 시각은 ms, 나머지는 샘플. `late`는 신호한 뒤 깨어날 때까지
    fn see(g: &mut GapWatch, signal: f64, late: f64, played: f64, written: f64) -> Gap {
        let qpc = |ms: f64| Qpc((ms * 1e6) as i64);
        let clock = StreamClock {
            played,
            at: qpc(signal + late),
            written: written as u64,
        };
        g.look(clock, qpc(signal))
    }

    /// 10ms마다 깨어나고 20ms 앞서 쓴 블록들. 위치는 `behind`ms 밀리고 `ahead`ms 더 앞선다.
    /// 끊긴 횟수(늦음, 버림)를 돌려준다
    fn steady(
        g: &mut GapWatch,
        blocks: std::ops::Range<i64>,
        behind: f64,
        ahead: f64,
    ) -> (u32, u32) {
        let (mut late, mut dropped) = (0, 0);
        for n in blocks {
            let woke = [0.1, 0.02, 5.3, 0.1, 0.9][n as usize % 5];
            let played = (n as f64 * 10.0 + woke - behind) * 48.0 + 480.0;
            let written = (n as f64 * 10.0 - behind + 20.0 + ahead) * 48.0 + 480.0;
            let gap = see(g, n as f64 * 10.0, woke, played, written);
            (late, dropped) = (late + gap.late, dropped + gap.dropped);
        }
        (late, dropped)
    }

    /// 지금 아는 지연(ms)
    fn lead(g: &GapWatch) -> f64 {
        let clock = StreamClock {
            played: 0.0,
            at: Qpc(0),
            written: 0,
        };
        g.lead(clock, Qpc(0)) / 48.0
    }

    /// 2027-01-02에 Realtek 장치에서 잰 것. 200번째 쓰기를 걸렀다
    #[test]
    fn a_skipped_write_is_one_gap() {
        let mut g = GapWatch::new(480, 48_000);
        let before = steady(&mut g, 0..200, 0.0, 0.0);
        // 위치가 잠깐 앞으로 튀었다가 멈춰 서고, 밀린 채로 다시 흐른다
        let jump = [(2000.0, 97_440.0), (2010.0, 97_440.0), (2020.0, 97_447.0)]
            .map(|(ms, played)| see(&mut g, ms, 0.1, played, played + 480.0));
        let after = steady(&mut g, 203..400, 4.1, -5.9);
        assert_eq!((before, jump, after), ((0, 0), [Gap::default(); 3], (1, 0)));
        // 장치가 말하는 지연은 줄었지만 실제로는 그대로다
        assert!((lead(&g) - 20.0).abs() < 0.3, "{}", lead(&g));
    }

    /// 2027-01-02에 잰 것. 소리 엔진이 늦은 뒤 블록 하나를 버렸다. 나가는 소리를 녹음하니 그
    /// 자리에서 10ms가 비었고, 그 뒤로 실제로 늦게 나가지는 않았다
    #[test]
    fn a_block_the_engine_threw_away_is_one_gap() {
        let mut g = GapWatch::new(480, 48_000);
        assert_eq!(steady(&mut g, 0..200, 0.0, 0.0), (0, 0));
        for (n, ahead) in [(200, 10.0), (400, 20.0)] {
            assert_eq!(steady(&mut g, n..n + 200, 0.0, ahead), (0, 1));
            assert!((lead(&g) - 20.0).abs() < 0.3, "{}", lead(&g));
        }
        // 도로 줄어드는 것은 끊긴 것이 아니다
        assert_eq!(steady(&mut g, 600..800, 0.0, 0.0), (0, 0));
        assert!((lead(&g) - 20.0).abs() < 0.3, "{}", lead(&g));
    }

    /// 곡이 무거워 블록마다 12ms씩 걸리면 자리를 잡을 새 없이 계속 밀린다
    #[test]
    fn falling_behind_without_a_rest_is_counted() {
        let mut g = GapWatch::new(480, 48_000);
        assert_eq!(steady(&mut g, 0..200, 0.0, 0.0), (0, 0));
        let mut late = 0;
        for n in 200..400 {
            late += steady(&mut g, n..n + 1, (n - 200) as f64 * 5.0, 0.0).0;
        }
        // 1초가 비었다
        assert!((90..=110).contains(&late), "{late}");
    }

    /// 크게 멈췄던 장치는 위치를 블록 단위로만 알려 주기도 한다. 늦게 깨어날 때마다 세면 안 된다
    #[test]
    fn a_position_that_moves_in_steps_is_not_a_gap() {
        let mut g = GapWatch::new(480, 48_000);
        for n in 0..2000 {
            let late = if n % 17 == 0 { 4.0 } else { 0.1 };
            let played = f64::from(n) * 480.0 + 480.0;
            let gap = see(&mut g, f64::from(n) * 10.0, late, played, played);
            assert_eq!(gap, Gap::default(), "{n}");
        }
    }

    #[test]
    fn slow_drift_is_not_a_gap() {
        let mut g = GapWatch::new(480, 48_000);
        for n in 0..360_000u32 {
            let (ms, played) = (10.0 * f64::from(n) * 1.000_05, 480.0 * f64::from(n));
            let gap = see(&mut g, ms, 0.0, played, played + 960.0);
            assert_eq!(gap, Gap::default(), "{n}");
        }
    }

    #[test]
    fn a_position_that_jumped_ahead_for_good_becomes_normal() {
        let mut g = GapWatch::new(480, 48_000);
        assert_eq!(steady(&mut g, 0..100, 0.0, 0.0), (0, 0));
        assert_eq!(steady(&mut g, 100..200, -20.0, 0.0), (0, 0));
        // 거기서 다시 5ms 밀리면 끊긴 것이다
        assert_eq!(steady(&mut g, 200..300, -15.0, 0.0), (1, 0));
    }
}
