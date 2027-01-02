#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;
use tunedora_base::midi::MidiMsg;
use tunedora_base::ring::{Producer, ring};
use tunedora_base::{Qpc, Sample};
use tunedora_engine::beat::Tempo;
use tunedora_engine::device::{Lost, OutputPort, StreamClock, Wake};
use tunedora_engine::{ControlMsg, EngineCore, MeterBoard, Plan, Playback, Setup};

pub struct Rig {
    pub core: EngineCore,
    pub control: Producer<ControlMsg>,
    pub keys: Producer<MidiMsg>,
    pub meters: Arc<MeterBoard>,
}

/// 첫 샘플만 1인 소리. 어디서 시작했는지 바로 보인다
pub fn click() -> Arc<Sample> {
    let mut frames = vec![[0.0; 2]; 32];
    frames[0] = [1.0; 2];
    sample(frames)
}

/// 계속 1인 소리. 울리는 동안 0이 아니다
pub fn steady() -> Arc<Sample> {
    sample(vec![[1.0; 2]; 64])
}

fn sample(frames: Vec<[f32; 2]>) -> Arc<Sample> {
    Arc::new(Sample {
        rate: 48_000,
        frames: frames.into(),
    })
}

pub fn rig(rate: u32, bpm: f64) -> Rig {
    let (control, control_rx) = ring(1024);
    let (keys, keys_rx) = ring(1024);
    let meters = Arc::new(MeterBoard::default());
    let pattern = Sample {
        rate,
        frames: click().frames.clone(),
    };
    let core = EngineCore::new(Setup {
        rate,
        tempo: Tempo::from_bpm(bpm).unwrap(),
        plan: Plan::every_beat(36),
        pattern: (Arc::new(pattern), 36),
        live: (steady(), 60, Playback::Loop),
        control: control_rx,
        inputs: [keys_rx].into(),
        meters: Arc::clone(&meters),
    });
    Rig {
        core,
        control,
        keys,
        meters,
    }
}

const MS: i64 = 1_000_000;

/// 2027-01-02에 잰 Realtek 장치처럼 구는 가짜 장치. 시간도 스스로 흐르게 한다.
///
/// 10ms마다 신호하고 한 블록을 가져간다. 줄 것이 없으면 재생 위치가 쓴 만큼까지 튀었다가
/// 멈춰 서고, 밀린 채로 다시 흐른다.
pub struct FakePort {
    pub time: i64,
    pub blocks: u64,
    /// 이 번호의 쓰기를 거른다
    pub skip: Vec<u64>,
    /// 이 번호의 쓰기를 이만큼(ms) 늦춘다
    pub late: Vec<(u64, i64)>,
    /// 이 번호를 쓰고 나면 소리 엔진이 그것을 버리고 바로 하나를 더 달라고 한다
    pub drop: Vec<u64>,
    pub spare: u32,
    /// 이 번호에서 멈추라고 한다
    pub stop_at: u64,
    /// 이 번호부터 신호하지 않는다
    pub silent_from: u64,
    /// 이 번호에서 장치가 사라진다
    pub lost_at: u64,
    /// 블록을 쓰기 직전에 부른다
    pub before_write: Box<dyn FnMut(u64, Qpc)>,
    signals: i64,
    pending: bool,
    queued: u32,
    written: u64,
    starved: i64,
    jump_until: i64,
    buffer: Vec<f32>,
    pub heard: Vec<f32>,
}

const PERIOD: u32 = 480;
const LATENCY: i64 = 16 * MS;

impl FakePort {
    pub fn new(stop_at: u64) -> Self {
        Self {
            time: 0,
            blocks: 0,
            skip: vec![],
            late: vec![],
            drop: vec![],
            spare: 0,
            stop_at,
            silent_from: u64::MAX,
            lost_at: u64::MAX,
            before_write: Box::new(|_, _| {}),
            signals: 0,
            pending: false,
            queued: PERIOD,
            written: PERIOD.into(),
            starved: 0,
            jump_until: 0,
            buffer: vec![0.0; 2 * 4096],
            heard: Vec::with_capacity(2 * 480 * 4096),
        }
    }

    fn advance(&mut self, to: i64) {
        while (self.signals + 1) * 10 * MS <= to {
            self.signals += 1;
            self.pending = true;
            if self.queued >= PERIOD {
                self.queued -= PERIOD;
            } else {
                self.starved += 10 * MS;
                self.jump_until = self.signals * 10 * MS + 15 * MS;
            }
        }
        self.time = self.time.max(to);
    }
}

impl OutputPort for FakePort {
    fn rate(&self) -> u32 {
        48_000
    }
    fn channels(&self) -> usize {
        2
    }
    fn period(&self) -> u32 {
        PERIOD
    }
    fn buffer(&self) -> u32 {
        1056
    }
    fn spare(&self) -> u32 {
        self.spare
    }
    fn now(&self) -> Qpc {
        Qpc(self.time)
    }

    fn wait(&mut self, limit: Duration) -> Result<Wake, Lost> {
        if self.blocks >= self.stop_at {
            return Ok(Wake::Stop);
        }
        if self.blocks >= self.silent_from {
            self.time += limit.as_nanos() as i64;
            return Ok(Wake::TimedOut);
        }
        if !self.pending {
            let next = (self.signals + 1) * 10 * MS;
            // 깨어나는 데 0.02에서 0.1ms쯤 걸린다
            self.advance(next + 20_000 + (self.signals * 7919 % 80) * 1000);
        }
        self.pending = false;
        Ok(Wake::Ready)
    }

    fn padding(&mut self) -> Result<u32, Lost> {
        if self.blocks >= self.lost_at {
            return Err(Lost(-1));
        }
        Ok(self.queued)
    }

    fn clock(&mut self) -> Option<StreamClock> {
        let flowed = (self.time - LATENCY - self.starved).max(0) as f64 * 48_000.0 / 1e9;
        let played = if self.time < self.jump_until {
            self.written as f64
        } else {
            flowed.min(self.written as f64)
        };
        Some(StreamClock {
            played,
            at: Qpc(self.time),
            written: self.written,
        })
    }

    fn write(&mut self, frames: u32, fill: &mut dyn FnMut(&mut [f32])) -> Result<(), Lost> {
        let n = self.blocks;
        self.blocks += 1;
        if let Some((_, ms)) = self.late.iter().find(|(b, _)| *b == n) {
            self.advance(self.time + ms * MS);
        }
        (self.before_write)(n, Qpc(self.time));
        let out = &mut self.buffer[..frames as usize * 2];
        fill(out);
        if !self.skip.contains(&n) {
            self.heard.extend_from_slice(out);
            self.queued += frames;
            self.written += u64::from(frames);
        }
        if self.drop.contains(&n) {
            self.queued -= PERIOD;
            self.pending = true;
        }
        Ok(())
    }
}
