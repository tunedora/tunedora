//! 오디오 블록 하나를 만드는 일. 장치를 모르므로 장치 없이도 똑같이 돌릴 수 있다.

use crate::batch::{Batch, SetLevels, SetParam};
use crate::edge::{Edge, Work};
use crate::meter::MeterBoard;
use crate::node::{
    EventKind, Handle, MAX_BLOCK, MAX_EVENTS, MAX_PARAMS, NodeEvent, NodeRuntime, SLOTS,
};
use crate::notes::{self, Note, Origin};
use crate::snapshot::{EdgePlan, PlayMode, Snapshot, Start, overlapping};
use crate::voice::ClipVoices;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use tunedora_base::hist::Histogram;
use tunedora_base::midi::{MidiEvent, MidiMsg};
use tunedora_base::ring::{Consumer, Producer};
use tunedora_base::{Qpc, Ticks};
use tunedora_dsp::{Ramp, fade_frames};
use tunedora_model::ChannelId;

/// 한 블록에 시작할 수 있는 노트의 수. 곡 전체다
const MAX_STARTS: usize = 4096;
/// 악기 하나가 한 블록에 시작할 수 있는 노트의 수
const MAX_NODE_STARTS: usize = 512;
// 켜고 끄는 것, 건반, 울리던 것을 끄는 것, 노브를 모두 더해도 넘치지 않는다
const _: () = assert!(MAX_NODE_STARTS * 2 + MAX_LIVE * 2 + notes::MAX + MAX_PARAMS <= MAX_EVENTS);
/// 한 블록에 읽는 미디 메시지의 수
const MAX_LIVE: usize = 1024;
/// 되풀이할 수 있는 가장 짧은 구간(샘플). 이보다 짧으면 한 블록의 일이 끝없이 늘어난다
const MIN_LOOP: u64 = MAX_BLOCK as u64;
/// 한 블록에 곡의 자리가 뛸 수 있는 횟수. `MIN_LOOP`를 되풀이해도 넘지 않는다
const MAX_CUTS: usize = 8;

/// 메인이 오디오에 바로 보내는 것
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ControlMsg {
    Transport(TransportCmd),
    /// 울리는 것을 모두 끈다
    Panic,
    /// 건반으로 칠 채널
    Keys(Option<ChannelId>),
    /// 미디 입력이 사라졌다. 거기서 누르고 있던 것을 끈다
    InputGone(u8),
    /// 노브를 끄는 동안의 값. 손을 떼면 묶음으로도 온다
    #[doc(hidden)]
    Drag(Drag),
}

/// 밖에서는 만들 수 없다
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Drag(pub(crate) Dragged);

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Dragged {
    Levels(SetLevels),
    Param(SetParam),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TransportCmd {
    Play,
    /// 멈추고 마지막으로 `Seek`한 자리로 돌아간다. 누르고 있는 건반과, 끝까지 트는 소리와 울림은 둔다.
    /// 이미 멈춰 있으면 울리는 것을 모두 끈다
    Stop,
    /// 지금 자리에 멈춘다. 다시 틀면 여기서 잇고, `Stop`이 돌아갈 자리는 그대로다
    Pause,
    Seek(Ticks),
    /// 이 구간을 되풀이한다
    Loop(Option<(Ticks, Ticks)>),
    Mode(PlayMode),
}

/// 블록 하나의 시각
#[derive(Copy, Clone, Debug)]
pub struct BlockTime {
    /// 이 블록을 시작했어야 할 때
    pub start: Qpc,
    /// 첫 샘플이 들릴 때. 모르면 없다
    pub heard: Option<Qpc>,
}

/// 블록 하나를 만든 기록. 왜 끊겼는지 나중에 따라가 본다
#[derive(Copy, Clone, Debug)]
pub struct BlockRecord {
    /// 장치가 신호했어야 할 때
    pub start: Qpc,
    pub woke: Qpc,
    /// 쓰기를 마친 때. 쓰지 않고 넘겼으면 없다
    pub done: Option<Qpc>,
    pub padding: u32,
    /// 재생 위치를 물은 때와 그때까지 들린 샘플 수, 쓴 샘플 수
    pub asked: Qpc,
    pub played: f64,
    pub written: u64,
    /// 여기서 알아챈 끊김
    pub gap: u32,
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
    /// 루프가 끝날 때까지 건반에서 떼지 않은 노트 수
    pub held: usize,
    /// 미리 잡아 둔 만큼만 적는다. 자리를 잡지 않았으면 적지 않는다
    pub blocks: Vec<BlockRecord>,
}

impl Stats {
    /// 할당하지 않는다. 자리가 다 차면 더 적지 않는다
    pub(crate) fn record(&mut self, block: BlockRecord) {
        if self.blocks.len() < self.blocks.capacity() {
            self.blocks.push(block);
        }
    }
}

/// 미디 입력 하나
struct Input {
    queue: Consumer<MidiMsg>,
    /// 읽어 보니 다음 블록의 것이어서 들고 있는 것
    early: Option<MidiMsg>,
}

impl Input {
    fn discard(&mut self) {
        self.early = None;
        self.queue.drain().for_each(drop);
    }
}

/// 이번 블록에 건반에서 들어온 것
#[derive(Copy, Clone)]
struct LiveEvent {
    at: u32,
    /// 들어온 차례. 같은 샘플에 놓인 것의 순서를 지킨다
    turn: u32,
    input: u8,
    what: LiveKind,
}

#[derive(Copy, Clone)]
enum LiveKind {
    Midi(MidiEvent),
    /// 입력이 통째로 사라졌다
    Gone,
}

#[derive(Copy, Clone, Default)]
struct Strip {
    generation: u32,
    sides: [Ramp; 2],
    turn: u64,
}

/// 재생 헤드. 자리는 지금 계획의 빠르기로 센 샘플이다
#[derive(Default)]
struct Transport {
    playing: bool,
    /// 일시정지했다. 이때의 정지는 멈춘 채 다시 누른 것이 아니다
    paused: bool,
    mode: PlayMode,
    /// 멈추면 돌아올 자리
    cue: Ticks,
    position: u64,
    /// 이보다 앞선 틱의 노트는 이미 울렸다. 빠르기를 바꾸면 두 틱이 한 샘플에 놓일 수 있다
    played: u64,
    around: Option<(Ticks, Ticks)>,
}

/// 엔진이 시작할 때 받는 것
pub(crate) struct Wires {
    pub rate: u32,
    pub snapshot: Box<Snapshot>,
    pub control: Consumer<ControlMsg>,
    pub batches: Consumer<Box<Batch>>,
    pub retired: Producer<Box<Batch>>,
    pub inputs: Box<[Consumer<MidiMsg>]>,
    pub meters: Arc<MeterBoard>,
}

/// 소리를 만드는 모든 상태. 오디오 스레드 하나가 통째로 가진다
pub struct EngineCore {
    rate: u32,
    fade: u32,
    snapshot: Box<Snapshot>,
    nodes: Box<[Option<Box<NodeRuntime>>]>,
    strips: Box<[Strip]>,
    edges: Box<[Edge]>,
    voices: ClipVoices,
    transport: Transport,
    keys: Option<ChannelId>,
    control: Consumer<ControlMsg>,
    batches: Consumer<Box<Batch>>,
    retired: Producer<Box<Batch>>,
    inputs: Box<[Input]>,
    /// 만든 샘플을 모두 센 것. 멈추지도 뛰지도 않는다
    device_time: u64,
    /// 마지막으로 적용한 묶음
    batch: u64,

    // 블록마다 비우고 다시 쓰는 자리
    starts: Vec<(u32, Start)>,
    cuts: Vec<u32>,
    /// 블록의 맨 끝에서 뛰었다. 다음 블록의 처음에 끊는다
    cut_next: bool,
    live: Vec<LiveEvent>,
    events: Vec<NodeEvent>,
    /// 채널 하나의 소리
    channel: Box<[[f32; 2]]>,
    /// 악기 하나의 소리
    node: Box<[[f32; 2]]>,
    mix: Box<[[f32; 2]]>,

    pub(crate) meters: Arc<MeterBoard>,
    pub stats: Stats,
}

impl EngineCore {
    pub(crate) fn new(w: Wires) -> Self {
        let block = || vec![[0.0; 2]; MAX_BLOCK].into_boxed_slice();
        let inputs = w.inputs.into_iter();
        Self {
            rate: w.rate,
            fade: fade_frames(w.rate),
            snapshot: w.snapshot,
            nodes: (0..SLOTS).map(|_| None).collect(),
            strips: vec![Strip::default(); SLOTS].into(),
            edges: (0..SLOTS).map(|_| Edge::default()).collect(),
            voices: ClipVoices::new(w.rate),
            transport: Transport::default(),
            keys: None,
            control: w.control,
            batches: w.batches,
            retired: w.retired,
            inputs: inputs.map(|queue| Input { queue, early: None }).collect(),
            device_time: 0,
            batch: 0,
            starts: Vec::with_capacity(MAX_STARTS),
            cuts: Vec::with_capacity(MAX_CUTS + 2),
            cut_next: false,
            live: Vec::with_capacity(MAX_LIVE + 256),
            events: Vec::with_capacity(MAX_EVENTS),
            channel: block(),
            node: block(),
            mix: block(),
            meters: w.meters,
            stats: Stats::default(),
        }
    }

    pub fn meters(&self) -> &MeterBoard {
        &self.meters
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// 앞의 엔진이 틀던 자리에서 이어 간다. 장치를 바꿔 엔진을 새로 만들었을 때, 오디오 스레드에
    /// 넘기기 전에 부른다
    pub fn resume(&mut self, old: &Self) {
        let t = &old.transport;
        let tick = old.snapshot.clock.first_tick(t.position).max(t.played);
        self.transport = Transport {
            playing: t.playing,
            paused: t.paused,
            mode: t.mode,
            cue: t.cue,
            position: self.snapshot.clock.sample_at(tick),
            played: tick,
            around: t.around,
        };
    }

    /// 장치 루프가 끝났다. 더 만들 블록이 없으니 울리던 것을 모두 거둔다.
    ///
    /// 재생 중이었다는 것은 기억한다.
    pub(crate) fn rest(&mut self) {
        let nodes = self.nodes.iter_mut().flatten();
        self.stats.held = 0;
        for node in nodes {
            self.stats.held += node.notes.iter().filter(|n| !n.is_song()).count();
            node.notes.clear();
            node.processor.reset();
        }
        self.voices.clear();
        self.inputs.iter_mut().for_each(Input::discard);
        self.meters.playing.store(false, Relaxed);
        self.meters.notes.store(0, Relaxed);
    }

    /// `out`을 채운다. 채널이 섞인 버퍼이고, 길면 나눠서 만든다
    pub fn fill(&mut self, out: &mut [f32], channels: usize, time: BlockTime) {
        let rate = self.rate;
        // 지난 장치 블록 동안 들어온 것을 이번에 낸다. 나눠서 만들어도 늦는 시간은 같다
        let delay = (out.len() / channels.max(1)) as i64;
        let mut done = 0;
        for part in out.chunks_mut(MAX_BLOCK * channels.max(1)) {
            let frames = part.len() / channels.max(1);
            let time = BlockTime {
                start: time.start.plus_frames(done, rate),
                heard: time.heard.map(|t| t.plus_frames(done, rate)),
            };
            let window = time.start.plus_frames(-delay, rate);
            self.block(frames, time, window);
            spread(&self.mix[..frames], part, channels);
            done += frames as i64;
        }
    }

    /// `window`에 들어온 건반이 이 블록의 첫 샘플에 놓인다
    fn block(&mut self, frames: usize, time: BlockTime, window: Qpc) {
        self.live.clear();
        self.starts.clear();
        self.cuts.clear();
        if std::mem::take(&mut self.cut_next) {
            self.cut(0);
        }
        self.read_control();
        self.take_batch();
        self.read_midi(frames, time, window);
        if self.transport.playing {
            self.timeline(frames as u32);
        }
        // 채널마다, 시각 순으로
        self.starts
            .sort_unstable_by_key(|(at, s)| (s.channel, *at, s.key));
        self.live.sort_unstable_by_key(|e| (e.at, e.turn));
        let settled = self.sound(frames);
        self.device_time += frames as u64;

        let m = &self.meters;
        m.playing.store(self.transport.playing, Relaxed);
        let position = self.snapshot.clock.first_tick(self.transport.position);
        m.position.store(position, Relaxed);
        m.notes.store(self.sounding(), Relaxed);
        m.applied.store(self.batch, Relaxed);
        if settled {
            m.settled.store(self.batch, Relaxed);
        }
        m.blocks.fetch_add(1, Relaxed);
    }

    fn sounding(&self) -> u32 {
        let current = self.snapshot.channels.iter().filter_map(|c| c.node);
        let notes = current.filter_map(|h| node(&self.nodes, h));
        notes.map(|n| n.notes.len() as u32).sum()
    }

    /// 곡에서 온 것을 블록의 `offset`에서 모두 그친다
    fn cut(&mut self, offset: u32) {
        if self.cuts.len() <= MAX_CUTS {
            self.cuts.push(offset);
        }
        self.voices.release_all(offset);
    }

    fn read_control(&mut self) {
        // 자리를 먼저 정하고 나중에 끊는다. 한 블록에 여러 번 뛰어도 끊는 것은 한 번이면 된다
        let (mut jumped, mut paused, mut panic) = (false, false, false);
        for msg in self.control.drain() {
            let t = &mut self.transport;
            let clock = self.snapshot.clock;
            match msg {
                ControlMsg::Transport(TransportCmd::Play) => (t.playing, t.paused) = (true, false),
                ControlMsg::Transport(TransportCmd::Stop) => {
                    // 멈춘 채 다시 누르면 남아 울리던 것도 그친다
                    panic |= !t.playing && !t.paused;
                    (t.playing, t.paused) = (false, false);
                    t.position = clock.sample_at(t.cue.0);
                    jumped = true;
                }
                ControlMsg::Transport(TransportCmd::Pause) => {
                    paused |= t.playing;
                    t.paused |= t.playing;
                    t.playing = false;
                }
                ControlMsg::Transport(TransportCmd::Seek(to)) => {
                    t.cue = to;
                    t.position = clock.sample_at(to.0);
                    jumped = true;
                }
                ControlMsg::Transport(TransportCmd::Loop(around)) => {
                    t.around = around.filter(|(from, to)| from < to);
                }
                ControlMsg::Transport(TransportCmd::Mode(mode)) => {
                    if t.mode != mode {
                        t.mode = mode;
                        (t.cue, t.position) = (Ticks::ZERO, 0);
                        jumped = true;
                    }
                }
                ControlMsg::Panic => panic = true,
                ControlMsg::Keys(channel) => self.keys = channel,
                ControlMsg::InputGone(input) => {
                    // 아직 읽지 않은 누르기가 남아 있으면 뗄 사람이 없다
                    if let Some(i) = self.inputs.get_mut(usize::from(input)) {
                        i.discard();
                    }
                    let (at, turn, what) = (0, self.live.len() as u32, LiveKind::Gone);
                    if self.live.len() < self.live.capacity() {
                        self.live.push(LiveEvent {
                            at,
                            turn,
                            input,
                            what,
                        });
                    }
                }
                ControlMsg::Drag(Drag(Dragged::Levels(set))) => {
                    set_levels(&mut self.strips, &set, self.fade);
                }
                ControlMsg::Drag(Drag(Dragged::Param(set))) => {
                    set_param(&mut self.nodes, &set);
                }
            }
        }
        if jumped {
            self.transport.played = 0;
        }
        if jumped || paused {
            self.cut(0);
        }
        if panic {
            self.panic();
        }
    }

    fn panic(&mut self) {
        let plan = &self.snapshot;
        let instruments = plan
            .channels
            .iter()
            .flat_map(|c| c.node.iter().chain(&c.leaving));
        let effects = plan.inserts.iter().flat_map(|i| &i.nodes);
        for handle in instruments.chain(effects) {
            if let Some(node) = node_mut(&mut self.nodes, *handle) {
                node.notes.clear();
                node.resetting = true;
            }
        }
        self.voices.release_all(0);
        // 아직 읽지 않은 건반이 패닉 뒤에 다시 울리면 안 된다
        self.inputs.iter_mut().for_each(Input::discard);
    }

    /// 묶음 하나를 꽂는다. 돌려보낼 칸이 없으면 기다린다. 정지와 패닉은 이것과 상관없이 된다
    fn take_batch(&mut self) {
        if self.retired.free() == 0 {
            return;
        }
        let Some(mut batch) = self.batches.drain().next() else {
            return;
        };
        for (new, slot) in batch.nodes_in.iter_mut().zip(&batch.node_slots) {
            if let Some(place) = self.nodes.get_mut(*slot as usize) {
                std::mem::swap(place, new);
            }
        }
        for (strip, levels) in &batch.strips_in {
            if let Some(place) = self.strips.get_mut(strip.slot as usize) {
                *place = Strip {
                    generation: strip.generation,
                    sides: levels.0.map(Ramp::new),
                    turn: 0,
                };
            }
        }
        for new in &mut batch.edges_in {
            if let Some(place) = self.edges.get_mut(new.edge.slot as usize) {
                place.install(new.edge.generation, &mut new.line, new.open);
            }
        }
        for set in &batch.levels {
            set_levels(&mut self.strips, set, self.fade);
        }
        for set in &batch.params {
            set_param(&mut self.nodes, set);
        }

        std::mem::swap(&mut self.snapshot, &mut batch.snapshot);
        self.follow(&batch.snapshot);

        for (slot, out) in &mut batch.nodes_out {
            if let Some(place) = self.nodes.get_mut(*slot as usize) {
                std::mem::swap(place, out);
            }
        }
        self.batch = batch.no;
        // 빈칸이 있는 것을 보고 시작했고, 채우는 것은 우리뿐이다
        let back = self.retired.push(batch);
        debug_assert!(back.is_ok());
    }

    /// 계획이 `old`에서 바뀌었다. 재생하던 자리와 울리던 노트를 새 계획에 맞춘다
    fn follow(&mut self, old: &Snapshot) {
        let new = &self.snapshot;
        let t = &mut self.transport;
        let inside = around(old, t).is_some_and(|(_, to)| t.position < to);
        if old.clock != new.clock {
            // 빠르기가 바뀌어도 곡의 같은 자리다
            let tick = old.clock.first_tick(t.position).max(t.played);
            (t.position, t.played) = (new.clock.sample_at(tick), tick);
        }
        // 되풀이의 마지막 샘플에 있었으면 반올림으로 끝을 넘을 수 있다. 그대로 두면 빠져나간다
        let over = |(from, to)| (inside && t.position >= to).then_some(from);
        let back = around(new, t)
            .filter(|_| old.clock != new.clock)
            .and_then(over);
        if let Some(from) = back {
            (t.position, t.played) = (from, 0);
        }
        let moved = |n: u32| {
            let id = old.channels.get(n as usize)?.id;
            new.channel(id).map(|n| n as u32)
        };
        self.voices.keep(moved);
        for (n, c) in new.channels.iter().enumerate() {
            let Some(node) = c.node.and_then(|h| node_mut(&mut self.nodes, h)) else {
                continue;
            };
            for note in node.notes.iter_mut() {
                let Origin::Song(song) = &note.origin else {
                    continue;
                };
                let left = new
                    .end_of(n, song)
                    .map_or(0, |end| end.saturating_sub(t.position));
                note.end = Some(self.device_time + left);
            }
        }
        if back.is_some() {
            self.cut(0);
        }
    }

    /// 들어온 것을 블록 안의 자리에 놓는다. 늦는 시간이 늘 장치 블록 하나다
    fn read_midi(&mut self, frames: usize, time: BlockTime, window: Qpc) {
        for (input, Input { queue, early }) in self.inputs.iter_mut().enumerate() {
            let mut messages = queue.drain();
            // 자리가 모자라면 큐에 둔 채 다음 블록에 마저 읽는다
            while self.live.len() < MAX_LIVE {
                let Some(msg) = early.take().or_else(|| messages.next()) else {
                    break;
                };
                let at = msg.at.frames_since(window, self.rate);
                if at >= frames as i64 {
                    *early = Some(msg);
                    break;
                }
                let Some(event) = msg.event() else { continue };
                // 엔진이 밀려서 벌써 지난 것은 바로 낸다
                let at = at.max(0) as u32;
                if let (MidiEvent::NoteOn { .. }, Some(heard)) = (&event, time.heard) {
                    let sounds = heard.plus_frames(i64::from(at), self.rate);
                    self.stats.live.add(sounds.since(msg.at));
                }
                self.live.push(LiveEvent {
                    at,
                    turn: self.live.len() as u32,
                    input: input as u8,
                    what: LiveKind::Midi(event),
                });
            }
        }
    }

    /// 재생 헤드를 블록만큼 옮기면서 그 사이에 시작하는 것을 모은다
    fn timeline(&mut self, frames: u32) {
        let mut at = 0;
        while at < frames {
            let around = around(&self.snapshot, &self.transport);
            if let (PlayMode::Pattern(_), Some((_, to))) = (self.transport.mode, around)
                && self.transport.position >= to
            {
                // 틀고 있던 패턴을 줄였다
                self.transport.position %= to;
                self.transport.played = 0;
                self.cut(at);
            }
            let position = self.transport.position;
            let around = around.filter(|(_, to)| position < *to);
            let room = around.map_or(u64::MAX, |(_, to)| to - position);
            let length = u64::from(frames - at).min(room);
            self.gather(position, length, at);
            self.transport.position += length;
            at += length as u32;
            if let Some((from, to)) = around
                && self.transport.position == to
            {
                (self.transport.position, self.transport.played) = (from, 0);
                if at < frames {
                    self.cut(at);
                } else {
                    self.cut_next = true;
                }
            }
        }
    }

    /// 곡의 `[position, position + length)`에 있는 것을 블록의 `offset`부터 놓는다
    fn gather(&mut self, position: u64, length: u64, offset: u32) {
        let (snapshot, to) = (&self.snapshot, position + length);
        let (starts, meters) = (&mut self.starts, &self.meters);
        let least = self.transport.played;
        snapshot.starts(self.transport.mode, (position, to), least, |start| {
            if starts.len() == MAX_STARTS {
                meters.dropped.fetch_add(1, Relaxed);
                return;
            }
            let at = offset + (start.at - position) as u32;
            starts.push((at, start));
        });

        self.voices.begin();
        if self.transport.mode == PlayMode::Song {
            for c in overlapping(&snapshot.sounds, position, to) {
                let begins = c.span.start.max(position);
                let at = c.sound.from + (begins - c.span.start);
                let offset = offset + (begins - position) as u32;
                if !self.voices.want(&c.sound, at, offset) {
                    meters.dropped.fetch_add(1, Relaxed);
                }
            }
        }
        self.voices.release_unwanted(offset);
    }

    /// 소리를 만들어 `mix`에 담는다. 열고 닫는 것이 모두 끝났으면 참
    fn sound(&mut self, frames: usize) -> bool {
        let Snapshot {
            channels,
            inserts,
            buffers,
            ..
        } = &mut *self.snapshot;
        for b in buffers.chunks_exact_mut(MAX_BLOCK) {
            b[..frames].fill([0.0; 2]);
        }
        let mut settled = true;
        let mut starts = self.starts.as_slice();
        for (n, c) in channels.iter().enumerate() {
            let mine = starts.partition_point(|(_, s)| s.channel as usize <= n);
            let (mine, rest) = starts.split_at(mine);
            starts = rest;

            let out = &mut self.channel[..frames];
            out.fill([0.0; 2]);
            let keys = self.keys == Some(c.id);
            let all = c.node.iter().map(|h| (h, true));
            for (handle, current) in all.chain(c.leaving.iter().map(|h| (h, false))) {
                let Some(node) = node_mut(&mut self.nodes, *handle) else {
                    continue;
                };
                let heard = Heard {
                    starts: if current { mine } else { &[] },
                    cuts: &self.cuts,
                    live: &self.live,
                    keys: keys && current,
                    block: (self.device_time, frames as u32),
                };
                let dropped = heard.events(node, &mut self.events);
                if dropped > 0 {
                    self.meters.dropped.fetch_add(dropped, Relaxed);
                }
                let sound = &mut self.node[..frames];
                sound.fill([0.0; 2]);
                node.processor.process(sound, &self.events);
                let open = current && !node.resetting;
                node.level.set(if open { 1.0 } else { 0.0 }, self.fade);
                for (o, s) in out.iter_mut().zip(sound) {
                    let level = node.level.advance();
                    o[0] += s[0] * level;
                    o[1] += s[1] * level;
                }
                node.reset_when_quiet();
                settled &= current || node.level.settled() == Some(0.0);
            }
            self.voices.render(n as u32, out);
            shape(&mut self.strips, c.strip, out);
            settled &= send(&mut self.edges, &c.outs, out, buffers, 0, self.fade);
        }

        for (n, i) in inserts.iter().enumerate() {
            let (before, after) = buffers.split_at_mut((n + 1) * MAX_BLOCK);
            let out = &mut before[n * MAX_BLOCK..][..frames];
            for handle in &i.nodes {
                if let Some(node) = node_mut(&mut self.nodes, *handle) {
                    node.processor.process(out, &[]);
                    let level = if node.resetting { 0.0 } else { 1.0 };
                    node.level.set(level, self.fade);
                    if node.level.settled() != Some(1.0) {
                        for o in out.iter_mut() {
                            let level = node.level.advance();
                            *o = o.map(|s| s * level);
                        }
                    }
                    node.reset_when_quiet();
                }
            }
            shape(&mut self.strips, i.strip, out);
            settled &= send(&mut self.edges, &i.outs, out, after, n + 1, self.fade);
            if n + 1 == inserts.len() {
                self.mix[..frames].copy_from_slice(out);
            }
        }
        settled
    }
}

/// 되풀이할 구간. 샘플이다
fn around(snapshot: &Snapshot, t: &Transport) -> Option<(u64, u64)> {
    let clock = &snapshot.clock;
    match t.mode {
        PlayMode::Song => {
            let (from, to) = t.around?;
            let (from, to) = (clock.sample_at(from.0), clock.sample_at(to.0));
            Some((from, to.max(from + MIN_LOOP)))
        }
        PlayMode::Pattern(id) => {
            // 아주 짧은 패턴은 여러 번을 한 번으로 친다
            let len = snapshot.pattern(id)?.len;
            let least = clock.first_tick(MIN_LOOP);
            Some((0, clock.sample_at(len * least.div_ceil(len))))
        }
    }
}

/// 악기 하나가 이번 블록에 받을 것
struct Heard<'a> {
    starts: &'a [(u32, Start)],
    cuts: &'a [u32],
    live: &'a [LiveEvent],
    /// 건반이 이 악기를 친다
    keys: bool,
    /// 블록의 장치 시각과 길이
    block: (u64, u32),
}

impl Heard<'_> {
    /// 노트 기록을 고치고 악기에 줄 것을 시각 순으로 적는다. 자리가 없어 버린 수를 돌려준다
    fn events(&self, node: &mut NodeRuntime, events: &mut Vec<NodeEvent>) -> u32 {
        events.clear();
        node.tell_params(events);
        let (now, frames) = self.block;
        let within = |end: u64| u32::try_from(end.saturating_sub(now)).unwrap_or(u32::MAX);
        let mut dropped = 0;

        let mut cuts = self.cuts.iter().copied().peekable();
        let cut = |node: &mut NodeRuntime, events: &mut Vec<NodeEvent>, at: u32| {
            while let Some(n) = node.notes.take_first(Note::is_song) {
                // 그 전에 끝날 것이었으면 제때 끝낸다
                off(events, n.end.map_or(at, |end| within(end).min(at)), &n);
            }
        };
        for (count, (at, start)) in self.starts.iter().enumerate() {
            while let Some(c) = cuts.next_if(|c| c <= at) {
                cut(node, events, c);
            }
            if count >= MAX_NODE_STARTS {
                dropped += 1;
                continue;
            }
            let end = now + u64::from(*at) + (start.end - start.at);
            let origin = Origin::Song(start.from);
            let new = NewNote {
                at: *at,
                origin,
                key: start.key,
                vel: start.vel,
                end: Some(end),
            };
            on(node, events, now, new);
        }
        cuts.for_each(|c| cut(node, events, c));

        for e in self.live {
            self.live_event(node, events, e);
        }

        let last = now + u64::from(frames);
        while let Some(n) = node.notes.take_first(|n| n.end.is_some_and(|t| t < last)) {
            off(events, n.end.map_or(0, within), &n);
        }
        // 번호가 작은 것이 먼저 켠 노트다. 같은 샘플이면 앞 노트를 끄고 새 노트를 켠다.
        // 한 노트를 켜고 끄는 것이 같은 샘플이면 켜는 것이 먼저다. 뒤집히면 끌 것이 없어 영영 울린다
        // 노브는 같은 샘플의 노트보다 먼저 돌린다
        let notes = events.partition_point(|e| matches!(e.kind, EventKind::Param(_)));
        events[notes..]
            .sort_unstable_by_key(|e| (e.at, e.id, matches!(e.kind, EventKind::Off { .. })));
        dropped
    }

    fn live_event(&self, node: &mut NodeRuntime, events: &mut Vec<NodeEvent>, e: &LiveEvent) {
        let from = |channel: u8| Origin::Live {
            input: e.input,
            channel,
        };
        match e.what {
            LiveKind::Midi(MidiEvent::NoteOn {
                channel,
                key,
                velocity,
            }) => {
                if self.keys {
                    let new = NewNote {
                        at: e.at,
                        origin: from(channel),
                        key,
                        vel: f32::from(velocity) / 127.0,
                        end: None,
                    };
                    on(node, events, self.block.0, new);
                }
            }
            // 누른 뒤에 다른 채널을 골랐을 수 있다. 어느 악기든 그 노트를 가진 쪽이 끈다
            LiveKind::Midi(MidiEvent::NoteOff { channel, key }) => {
                let mine = |n: &Note| n.origin == from(channel) && n.key == key;
                if let Some(n) = node.notes.take_first(mine) {
                    off(events, e.at, &n);
                }
            }
            LiveKind::Midi(MidiEvent::AllOff { channel }) => {
                while let Some(n) = node.notes.take_first(|n| n.origin == from(channel)) {
                    off(events, e.at, &n);
                }
            }
            LiveKind::Gone => {
                let mine =
                    |n: &Note| matches!(n.origin, Origin::Live { input, .. } if input == e.input);
                while let Some(n) = node.notes.take_first(mine) {
                    off(events, e.at, &n);
                }
            }
        }
    }
}

/// 켤 노트
struct NewNote {
    /// 블록 안의 자리
    at: u32,
    origin: Origin,
    key: u8,
    vel: f32,
    end: Option<u64>,
}

/// `now`는 블록이 시작하는 장치 시각이다
fn on(node: &mut NodeRuntime, events: &mut Vec<NodeEvent>, now: u64, new: NewNote) {
    let began = now + u64::from(new.at);
    let (note, lost) = node.notes.start(new.origin, new.key, began, new.end);
    if let Some(lost) = lost {
        // 건반은 곡의 노트를 다 적은 뒤에 본다. 밀려난 것이 같은 블록의 더 뒤에서 켜졌을 수 있다
        let began = lost.began.saturating_sub(now) as u32;
        off(events, new.at.max(began), &lost);
    }
    events.push(NodeEvent {
        at: new.at,
        id: note.id,
        kind: EventKind::On {
            key: new.key,
            vel: new.vel,
        },
    });
}

fn off(events: &mut Vec<NodeEvent>, at: u32, note: &Note) {
    events.push(NodeEvent {
        at,
        id: note.id,
        kind: EventKind::Off { key: note.key },
    });
}

fn node(nodes: &[Option<Box<NodeRuntime>>], h: Handle) -> Option<&NodeRuntime> {
    let node = nodes.get(h.slot as usize)?.as_deref()?;
    (node.generation == h.generation).then_some(node)
}

fn node_mut(nodes: &mut [Option<Box<NodeRuntime>>], h: Handle) -> Option<&mut NodeRuntime> {
    let node = nodes.get_mut(h.slot as usize)?.as_deref_mut()?;
    (node.generation == h.generation).then_some(node)
}

fn set_param(nodes: &mut [Option<Box<NodeRuntime>>], set: &SetParam) {
    if let Some(node) = node_mut(nodes, set.node) {
        node.set_param(set);
    }
}

fn set_levels(strips: &mut [Strip], set: &SetLevels, fade: u32) {
    let strip = strips.get_mut(set.strip.slot as usize);
    let Some(strip) = strip.filter(|s| s.generation == set.strip.generation) else {
        return;
    };
    // 큐와 묶음의 순서가 섞여도 나중에 정한 것이 남는다
    if set.turn >= strip.turn {
        strip.turn = set.turn;
        for (side, level) in strip.sides.iter_mut().zip(set.levels.0) {
            side.set(level, fade);
        }
    }
}

/// 음량과 팬을 건다
fn shape(strips: &mut [Strip], h: Handle, out: &mut [[f32; 2]]) {
    let strip = strips.get_mut(h.slot as usize);
    let Some(strip) = strip.filter(|s| s.generation == h.generation) else {
        return;
    };
    for o in out {
        o[0] *= strip.sides[0].advance();
        o[1] *= strip.sides[1].advance();
    }
}

/// 길마다 소리를 보낸다. `buffers`의 첫 블록이 `first`번째 인서트다
fn send(
    edges: &mut [Edge],
    outs: &[EdgePlan],
    from: &[[f32; 2]],
    buffers: &mut [[f32; 2]],
    first: usize,
    fade: u32,
) -> bool {
    let mut settled = true;
    for plan in outs {
        let work = Work {
            on: plan.on,
            delay: plan.delay,
            linger: plan.linger,
            rest: plan.rest,
            fade,
        };
        let to = (plan.to as usize)
            .checked_sub(first)
            .and_then(|n| buffers.get_mut(n * MAX_BLOCK..)?.get_mut(..from.len()));
        let edge = edges.get_mut(plan.edge.slot as usize);
        let edge = edge.filter(|e| e.generation == plan.edge.generation);
        if let (Some(edge), Some(to)) = (edge, to) {
            settled &= edge.run(&work, from, to);
        }
    }
    settled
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
