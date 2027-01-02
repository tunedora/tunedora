#![allow(dead_code)]

mod player;

pub use player::{Playback, SamplePlayer};
use std::sync::Arc;
use std::time::Duration;
use tunedora_base::midi::MidiMsg;
use tunedora_base::ring::{Producer, ring};
use tunedora_base::rt::RtScope;
use tunedora_base::{Qpc, Sample};
use tunedora_engine::device::{Lost, OutputPort, StreamClock, Wake};
use tunedora_engine::{
    BlockTime, Conductor, ControlMsg, EngineCore, EventKind, MakeInstrument, MeterBoard, NodeEvent,
    PlayMode, Plugged, RtProcessor, TransportCmd,
};
use tunedora_model::{AssetId, PatternId, Project};

pub const BEAT: u64 = 40_320;

/// 곡 파일의 JSON으로 곡을 짓는다. `rest`에는 채널, 패턴 같은 나머지 칸을 적는다
pub fn song(bpm: f64, inserts: &str, rest: &str) -> Project {
    let json = format!(
        r#"{{"format":[1,0],"next_id":100000,"bpm":{bpm},"signature":"4/4","master":1,
        "inserts":[{{"id":1,"name":"Master"}}{inserts}]{rest}}}"#
    );
    Project::from_json(json.as_bytes()).unwrap()
}

pub fn asset(id: u64) -> String {
    let hash = format!("{id:064x}");
    format!(
        r#"{{"id":{id},"name":"s","path":"s.wav","hash":"{hash}","frames":1000,"rate":48000,"channels":2}}"#
    )
}

/// 킥 하나가 박마다 울리는 곡
pub fn four_on_the_floor(bpm: f64) -> Project {
    let rest = format!(
        r#","assets":[{}],
        "channels":[{{"id":10,"name":"Kick","source":{{"kind":"sample","asset":5}},"out":1}}],
        "patterns":[{{"id":20,"name":"Beat","len":{BEAT},"parts":[{{"id":10,"notes":[
            {{"id":1,"at":0,"len":100,"key":60,"vel":1.0}}]}}]}}],
        "lanes":[{{"id":30,"name":"Lane"}}],
        "clips":[{{"id":40,"lane":30,"at":0,
            "source":{{"kind":"pattern","pattern":20,"from":0,"len":{}}}}}]"#,
        asset(5),
        BEAT * 100_000
    );
    song(bpm, "", &rest)
}

pub const PATTERN: PlayMode = PlayMode::Pattern(PatternId(20));

/// 첫 샘플만 1인 소리. 어디서 시작했는지 바로 보인다
pub fn click(rate: u32) -> Sample {
    let mut frames = vec![[0.0; 2]; 32];
    frames[0] = [1.0; 2];
    Sample {
        rate,
        frames: frames.into(),
    }
}

/// 내내 같은 값인 소리. 튀거나 꺼지면 바로 보인다
pub fn steady(rate: u32, frames: usize, value: f32) -> Sample {
    Sample {
        rate,
        frames: vec![[value; 2]; frames].into(),
    }
}

/// 오디오 스레드와 메인 스레드를 번갈아 흉내 낸다
pub struct Rig {
    pub conductor: Conductor,
    pub core: EngineCore,
    pub keys: Producer<MidiMsg>,
    pub meters: Arc<MeterBoard>,
    pub rate: u32,
    /// 지금까지 만든 블록 수. 시각도 이것으로 센다
    pub now: Qpc,
}

/// 샘플을 그대로 트는 악기. 60번 건반이 원래 높이다
pub fn samplers() -> MakeInstrument {
    Box::new(|_, sound, rate| {
        let sound = Arc::clone(sound?);
        Some(Plugged::new(SamplePlayer::new(
            sound,
            Playback::OneShot,
            60,
            rate,
        )))
    })
}

impl Rig {
    pub fn new(project: &Project, rate: u32, make: MakeInstrument) -> Self {
        let (keys, keys_rx) = ring(1024);
        let meters = Arc::new(MeterBoard::default());
        let board = Arc::clone(&meters);
        let (conductor, core) =
            Conductor::new(project.clone(), rate, [keys_rx].into(), board, make);
        Self {
            conductor,
            core,
            keys,
            meters,
            rate,
            now: Qpc(1_000_000_000),
        }
    }

    pub fn with_sound(mut self, id: u64, sound: &Sample) -> Self {
        let (rate, frames) = (sound.rate, sound.frames.clone());
        let sound = Arc::new(Sample { rate, frames });
        self.conductor.add_sound(AssetId(id), sound);
        self
    }

    /// 보낼 것을 모두 보내고 받게 한다
    pub fn ready(mut self) -> Self {
        self.settle();
        self
    }

    pub fn settle(&mut self) {
        for _ in 0..1000 {
            self.conductor.tick();
            if !self.conductor.is_busy() {
                return;
            }
            self.block(256);
        }
        panic!("끝나지 않는다");
    }

    pub fn transport(&mut self, cmd: TransportCmd) {
        self.conductor.transport(cmd);
    }

    pub fn send(&mut self, msg: ControlMsg) {
        self.conductor.send(msg);
    }

    /// 오디오 스레드가 블록 하나를 만든다. 두 채널이 같으면 왼쪽만 돌려준다
    pub fn block(&mut self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        let later = self.now.plus_frames(1200, self.rate);
        let time = BlockTime {
            start: self.now,
            heard: Some(later),
        };
        {
            let _rt = RtScope::enter();
            self.core.fill(&mut out, 2, time);
        }
        self.now = self.now.plus_frames(frames as i64, self.rate);
        out.chunks_exact(2).map(|f| f[0]).collect()
    }

    /// 블록을 이어 만든다. 사이사이에 메인 스레드도 돈다
    pub fn run(&mut self, frames: usize, block: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames + block);
        while out.len() < frames {
            self.conductor.tick();
            out.extend(self.block(block.min(frames - out.len())));
        }
        out
    }
}

/// 받은 것을 시각과 함께 적어 두는 악기. 소리는 내지 않는다
struct Recorder {
    who: u32,
    now: u64,
    log: Log,
}

/// 악기들이 함께 적는 곳. 시험이라서 락을 쓴다
#[derive(Clone, Default)]
#[allow(clippy::disallowed_types)]
pub struct Log(Arc<std::sync::Mutex<(u64, Vec<Entry>)>>);

/// 어느 악기가 언제 무엇을 받았나
type Entry = (u32, u64, NodeEvent);

impl RtProcessor for Recorder {
    fn process(&mut self, audio: &mut [[f32; 2]], events: &[NodeEvent]) {
        let mut log = self.log.0.lock().unwrap();
        for e in events {
            log.1.push((self.who, self.now + u64::from(e.at), *e));
        }
        self.now += audio.len() as u64;
        log.0 = log.0.max(self.now);
    }

    fn reset(&mut self) {}
}

/// 켠 때, 끈 때, 건반
pub type Played = (u64, Option<u64>, u8);

impl Log {
    /// 모든 채널의 것을 한 곳에 적는다
    pub fn instruments(&self) -> MakeInstrument {
        self.0.lock().unwrap().1.reserve(1 << 18);
        let (log, mut who) = (self.clone(), 0);
        Box::new(move |_, _, _| {
            who += 1;
            let (now, log) = (0, log.clone());
            Some(Plugged::new(Recorder { who, now, log }))
        })
    }

    /// 악기가 지금까지 센 샘플 수
    pub fn now(&self) -> u64 {
        self.0.lock().unwrap().0
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.0.lock().unwrap().1.clone()
    }

    /// 켠 것마다 끈 것을 짝짓는다. 시각은 `from`부터 센다
    pub fn played(&self, from: u64) -> Vec<Played> {
        let mut notes: Vec<((u32, u32), Played)> = Vec::new();
        for (who, at, e) in self.entries().into_iter().filter(|e| e.1 >= from) {
            let (who, at) = ((who, e.id), at - from);
            match e.kind {
                EventKind::On { key, .. } => notes.push((who, (at, None, key))),
                EventKind::Off { .. } => {
                    let open = |n: &&mut ((u32, u32), Played)| n.0 == who && n.1.1.is_none();
                    if let Some(note) = notes.iter_mut().find(open) {
                        note.1.1 = Some(at);
                    }
                }
                EventKind::Param(_) => {}
            }
        }
        let mut notes: Vec<Played> = notes.into_iter().map(|n| n.1).collect();
        notes.sort_unstable();
        notes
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
