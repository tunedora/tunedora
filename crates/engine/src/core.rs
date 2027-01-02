//! 오디오 블록 하나를 만드는 일. 장치를 모르므로 장치 없이도 똑같이 돌릴 수 있다.

use crate::beat::{BeatClock, Tempo};
use crate::meter::MeterBoard;
use crate::notes::{ActiveNotes, Source};
use crate::player::{Playback, Player};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use tunedora_base::hist::Histogram;
use tunedora_base::midi::{MidiEvent, MidiMsg};
use tunedora_base::ring::Consumer;
use tunedora_base::{Qpc, Sample};

/// 엔진이 한 번에 만드는 가장 긴 블록. 장치가 더 달라고 하면 나눠서 만든다
pub const MAX_BLOCK: usize = 1024;
/// 한 블록에 켜고 끌 수 있는 노트의 수
const MAX_EVENTS: usize = 2048;
/// 그 가운데 미디가 쓸 수 있는 몫. 나머지는 패턴과 노트 끝에 남겨 둔다
const MIDI_EVENTS: usize = 1024;

/// 메인이 오디오에 보내는 것. 1단계에 필요한 것만 있다
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ControlMsg {
    /// 패턴을 멈추고 처음으로 돌아간다. 누르고 있는 건반은 둔다
    Stop,
    /// 울리는 것을 모두 끈다
    Panic,
    Transport(TransportCmd),
    /// 미디 입력이 사라졌다. 거기서 누르고 있던 것을 끈다
    InputGone(u8),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TransportCmd {
    Play,
}

/// 되풀이할 패턴. 시각은 틱이다
#[derive(Clone, Debug)]
pub struct Plan {
    pub length: u64,
    /// 시작하는 차례대로
    pub notes: Box<[PlanNote]>,
}

#[derive(Copy, Clone, Debug)]
pub struct PlanNote {
    pub at: u64,
    pub length: u64,
    pub key: u8,
    pub gain: f32,
}

impl Plan {
    /// 박마다 한 번씩
    pub fn every_beat(key: u8) -> Self {
        use crate::beat::TICKS_PER_BEAT;
        Self {
            length: TICKS_PER_BEAT,
            notes: [PlanNote {
                at: 0,
                length: TICKS_PER_BEAT / 2,
                key,
                gain: 1.0,
            }]
            .into(),
        }
    }
}

pub struct Setup {
    pub rate: u32,
    pub tempo: Tempo,
    pub plan: Plan,
    /// 패턴이 트는 소리와 원래 높이의 건반
    pub pattern: (Arc<Sample>, u8),
    /// 건반이 트는 소리
    pub live: (Arc<Sample>, u8, Playback),
    pub control: Consumer<ControlMsg>,
    /// 미디 입력마다 큐 하나
    pub inputs: Box<[Consumer<MidiMsg>]>,
    pub meters: Arc<MeterBoard>,
}

/// 블록 하나의 시각
#[derive(Copy, Clone, Debug)]
pub struct BlockTime {
    /// 이 블록을 시작했어야 할 때
    pub start: Qpc,
    /// 첫 샘플이 들릴 때. 모르면 없다
    pub heard: Option<Qpc>,
}

/// 오디오 스레드가 잰 것. 스레드가 끝난 뒤 메인이 읽는다
#[derive(Default)]
pub struct Stats {
    /// 블록을 만드는 데 걸린 시간
    pub process: Histogram,
    /// 장치가 신호한 때부터 깨어날 때까지
    pub wake: Histogram,
    /// 재생 위치를 묻는 데 걸린 시간
    pub clock_call: Histogram,
    /// 쓴 소리가 들릴 때까지. 장치와 운영체제가 쌓아 둔 몫이다
    pub output: Histogram,
    /// 건반을 누른 때부터 그 소리가 들릴 때까지
    pub live: Histogram,
    /// 마감을 넘겨 쓴 블록 수
    pub late_blocks: u64,
}

#[derive(Copy, Clone)]
struct Event {
    at: u32,
    /// 같은 샘플이면 끄는 것이 먼저다
    on: bool,
    id: u32,
    live: bool,
    key: u8,
    gain: f32,
}

pub struct EngineCore {
    clock: BeatClock,
    plan: Plan,
    pattern: Player,
    live: Player,
    notes: ActiveNotes,
    control: Consumer<ControlMsg>,
    inputs: Box<[Consumer<MidiMsg>]>,
    playing: bool,
    /// 곡의 처음부터 센 샘플
    position: u64,
    /// 다음에 칠 패턴 노트. 몇 바퀴째인지까지 이어서 센다
    next: u64,
    /// 만든 샘플을 모두 센 것. 멈추지도 뛰지도 않는다
    device_time: u64,
    last_start: Option<Qpc>,
    events: Vec<Event>,
    mix: Box<[[f32; 2]]>,
    pub(crate) meters: Arc<MeterBoard>,
    pub stats: Stats,
}

impl EngineCore {
    pub fn new(s: Setup) -> Self {
        let clock = BeatClock {
            rate: s.rate,
            tempo: s.tempo,
        };
        Self {
            clock,
            plan: s.plan,
            pattern: Player::new(s.pattern.0, Playback::OneShot, s.pattern.1, s.rate),
            live: Player::new(s.live.0, s.live.2, s.live.1, s.rate),
            notes: ActiveNotes::default(),
            control: s.control,
            inputs: s.inputs,
            playing: false,
            position: 0,
            next: 0,
            device_time: 0,
            last_start: None,
            events: Vec::with_capacity(MAX_EVENTS),
            mix: vec![[0.0; 2]; MAX_BLOCK].into(),
            meters: s.meters,
            stats: Stats::default(),
        }
    }

    /// 다른 장치로 옮긴다. 메인이 엔진을 들고 있을 때만 부른다.
    ///
    /// 울리던 것은 모두 그치고, 재생 중이었으면 처음부터 다시 튼다.
    pub fn move_to(&mut self, rate: u32) {
        self.clock.rate = rate;
        self.pattern.set_rate(rate);
        self.live.set_rate(rate);
        while self.notes.take_first(|_| true).is_some() {}
        // 장치가 없던 동안 들어온 건반은 버린다
        self.inputs.iter_mut().for_each(discard);
        self.rewind();
        self.last_start = None;
    }

    /// 다시 연 미디 입력의 큐를 꽂는다. 메인이 엔진을 들고 있을 때만 부른다
    pub fn set_input(&mut self, n: usize, queue: Consumer<MidiMsg>) {
        if let Some(old) = self.inputs.get_mut(n) {
            *old = queue;
        }
    }

    pub fn meters(&self) -> &MeterBoard {
        &self.meters
    }

    pub fn rate(&self) -> u32 {
        self.clock.rate
    }

    /// `out`을 채운다. 채널이 섞인 버퍼이고, 길면 나눠서 만든다
    pub fn fill(&mut self, out: &mut [f32], channels: usize, time: BlockTime) {
        let rate = self.clock.rate;
        let mut done = 0;
        for part in out.chunks_mut(MAX_BLOCK * channels.max(1)) {
            let frames = part.len() / channels.max(1);
            self.block(
                frames,
                BlockTime {
                    start: time.start.plus_frames(done, rate),
                    heard: time.heard.map(|t| t.plus_frames(done, rate)),
                },
            );
            spread(&self.mix[..frames], part, channels);
            done += frames as i64;
        }
    }

    fn block(&mut self, frames: usize, time: BlockTime) {
        self.events.clear();
        self.read_control();
        self.read_midi(frames, time);
        self.read_plan(frames);
        self.end_notes(frames);
        self.events.sort_unstable_by_key(|e| (e.at, e.on, e.id));
        self.sound(frames);

        if self.playing {
            self.position += frames as u64;
        }
        self.device_time += frames as u64;
        self.last_start = Some(time.start);

        let m = &self.meters;
        m.playing.store(self.playing, Relaxed);
        m.position.store(self.position, Relaxed);
        m.notes.store(self.notes.len() as u32, Relaxed);
        m.blocks.fetch_add(1, Relaxed);
    }

    fn read_control(&mut self) {
        for msg in self.control.drain() {
            match msg {
                ControlMsg::Transport(TransportCmd::Play) => {
                    if !self.playing {
                        (self.playing, self.position, self.next) = (true, 0, 0);
                    }
                }
                ControlMsg::Stop => {
                    (self.playing, self.position, self.next) = (false, 0, 0);
                    while self
                        .notes
                        .take_first(|n| n.source == Source::Pattern)
                        .is_some()
                    {}
                    self.pattern.hush();
                }
                ControlMsg::Panic => {
                    while self.notes.take_first(|_| true).is_some() {}
                    self.pattern.hush();
                    self.live.hush();
                    // 아직 읽지 않은 건반이 패닉 뒤에 다시 울리면 안 된다
                    self.inputs.iter_mut().for_each(discard);
                }
                ControlMsg::InputGone(input) => {
                    let from = Source::Live(input);
                    while let Some(n) = self.notes.take_first(|n| n.source == from) {
                        self.live.off(n.id);
                    }
                }
            }
        }
    }

    fn rewind(&mut self) {
        (self.position, self.next) = (0, 0);
    }

    /// 지난 블록 동안 들어온 것을 이번 블록의 같은 자리에 놓는다. 늦는 시간이 늘 한 블록이다
    fn read_midi(&mut self, frames: usize, time: BlockTime) {
        let rate = self.clock.rate;
        let window = self
            .last_start
            .unwrap_or_else(|| time.start.plus_frames(-(frames as i64), rate));
        for (input, q) in self.inputs.iter_mut().enumerate() {
            let input = input as u8;
            // 자리가 모자라면 큐에 둔 채 다음 블록에 마저 읽는다
            let mut room = MIDI_EVENTS.saturating_sub(self.events.len());
            let mut messages = q.drain();
            while room > 0 {
                let Some(msg) = messages.next() else { break };
                room -= 1;
                let at = msg.at.frames_since(window, rate);
                let at = at.clamp(0, frames.saturating_sub(1) as i64) as u32;
                match msg.event() {
                    Some(MidiEvent::NoteOn {
                        channel,
                        key,
                        velocity,
                    }) => {
                        let (note, lost) =
                            self.notes.start(Source::Live(input), channel, key, None);
                        push_off(&mut self.events, at, lost);
                        self.events.push(Event {
                            at,
                            on: true,
                            id: note.id,
                            live: true,
                            key,
                            gain: f32::from(velocity) / 127.0,
                        });
                        room = room.saturating_sub(usize::from(lost.is_some()));
                        if let Some(heard) = time.heard {
                            let sounds = heard.plus_frames(i64::from(at), rate);
                            self.stats.live.add(sounds.since(msg.at));
                        }
                    }
                    Some(MidiEvent::NoteOff { channel, key }) => {
                        let from = Source::Live(input);
                        let off = self
                            .notes
                            .take_first(|n| (n.source, n.channel, n.key) == (from, channel, key));
                        push_off(&mut self.events, at, off);
                    }
                    Some(MidiEvent::AllOff { channel }) => {
                        let from = Source::Live(input);
                        while let Some(n) = self
                            .notes
                            .take_first(|n| (n.source, n.channel) == (from, channel))
                        {
                            self.live.off(n.id);
                        }
                    }
                    None => {}
                }
            }
        }
    }

    /// 이번 블록에서 시작하는 패턴 노트
    fn read_plan(&mut self, frames: usize) {
        let count = self.plan.notes.len() as u64;
        if !self.playing || count == 0 {
            return;
        }
        let end = self.position + frames as u64;
        loop {
            let (round, n) = (self.next / count, (self.next % count) as usize);
            let Some(note) = self.plan.notes.get(n) else {
                break;
            };
            let tick = round * self.plan.length + note.at;
            let at = self.clock.sample_at(tick);
            if at >= end {
                break;
            }
            self.next += 1;
            // 끝낼 자리 하나는 늘 남겨 둔다
            if self.events.len() + 2 > MAX_EVENTS - crate::notes::MAX {
                self.meters.dropped.fetch_add(1, Relaxed);
                continue;
            }
            let offset = at.saturating_sub(self.position);
            let stops = self.clock.sample_at(tick + note.length) - at;
            let until = self.device_time + offset + stops;
            let (on, lost) = self.notes.start(Source::Pattern, 0, note.key, Some(until));
            push_off(&mut self.events, offset as u32, lost);
            self.events.push(Event {
                at: offset as u32,
                on: true,
                id: on.id,
                live: false,
                key: note.key,
                gain: note.gain,
            });
        }
    }

    /// 이번 블록에서 끝나는 패턴 노트
    fn end_notes(&mut self, frames: usize) {
        let end = self.device_time + frames as u64;
        while let Some(n) = self.notes.take_first(|n| n.end.is_some_and(|t| t < end)) {
            let at = n.end.map_or(0, |t| t.saturating_sub(self.device_time));
            push_off(&mut self.events, at as u32, Some(n));
        }
    }

    fn sound(&mut self, frames: usize) {
        let out = &mut self.mix[..frames];
        out.fill([0.0; 2]);
        let mut from = 0;
        for e in &self.events {
            let at = (e.at as usize).clamp(from, frames);
            self.pattern.render(&mut out[from..at]);
            self.live.render(&mut out[from..at]);
            from = at;
            let player = if e.live {
                &mut self.live
            } else {
                &mut self.pattern
            };
            if e.on {
                player.on(e.id, e.key, e.gain);
            } else {
                player.off(e.id);
            }
        }
        self.pattern.render(&mut out[from..]);
        self.live.render(&mut out[from..]);
    }
}

fn discard(q: &mut Consumer<MidiMsg>) {
    q.drain().for_each(drop);
}

fn push_off(events: &mut Vec<Event>, at: u32, note: Option<crate::notes::Note>) {
    if let Some(n) = note
        && events.len() < MAX_EVENTS
    {
        events.push(Event {
            at,
            on: false,
            id: n.id,
            live: n.source != Source::Pattern,
            key: n.key,
            gain: 0.0,
        });
    }
}

/// 두 채널을 장치의 채널 수에 맞춘다. 셋째 채널부터는 비워 둔다
fn spread(from: &[[f32; 2]], to: &mut [f32], channels: usize) {
    for (frame, [l, r]) in to.chunks_exact_mut(channels.max(1)).zip(from) {
        match frame {
            [only] => *only = (l + r) * 0.5,
            [a, b, rest @ ..] => {
                (*a, *b) = (*l, *r);
                rest.fill(0.0);
            }
            [] => {}
        }
    }
}
