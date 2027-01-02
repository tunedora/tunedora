//! 메인 스레드 쪽. 곡이 바뀌면 오디오에 보낼 묶음을 만들고, 돌아온 것을 해제한다.
//!
//! 바뀌는 것을 튀지 않게 하려고 대개 두 번에 나눠 보낸다. 먼저 옛 길과 새 길을 모두 담은 계획을 보내
//! 옛것을 닫고 새것을 열게 하고, 다 끝나면 옛것을 뺀 계획을 보낸다.

use crate::batch::{Batch, Levels, NewEdge, SetLevels};
use crate::beat::{BeatClock, Swing};
use crate::core::{ControlMsg, DragLevels, EngineCore, TransportCmd, Wires};
use crate::edge::DelayLine;
use crate::meter::MeterBoard;
use crate::node::{Handle, MAX_BLOCK, NodeRuntime, RtProcessor, SLOTS};
use crate::snapshot::{
    ChannelPlan, EdgePlan, InsertPlan, PartPlan, PatternClipPlan, PatternPlan, Snapshot,
    SoundClipPlan, Span, line_up,
};
use crate::voice::ClipSound;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use tunedora_base::midi::MidiMsg;
use tunedora_base::ring::{Consumer, Producer, ring};
use tunedora_base::{Flicks, Sample};
use tunedora_dsp::resample;
use tunedora_model::{
    AssetId, Channel, ChannelId, ClipSource, InsertId, PatternId, Project, Source,
};

/// 정지, 패닉, 이동이 쓸 칸. 끄는 동안의 음량은 이만큼을 남긴다
const RESERVED: usize = 64;

/// 채널의 소리를 내는 것을 만든다. 만들 것이 없으면 `None`
pub type MakeInstrument =
    Box<dyn FnMut(&Channel, Option<&Arc<Sample>>, u32) -> Option<Box<dyn RtProcessor>>>;

/// 곡을 오디오에 맞춰 나르는 것
pub struct Conductor {
    rate: u32,
    /// 마지막으로 들은 곡
    project: Project,
    /// 아직 보내지 않은 변화가 있다
    changed: bool,
    /// 마지막으로 보낸 것
    graph: Graph,
    sent: u64,
    /// 늦게 정한 값이 이긴다
    turn: u64,
    sounds: HashMap<AssetId, Arc<Sample>>,
    /// 곡에서 빠졌지만 오디오가 아직 쓰고 있을 수 있는 소리. 마지막 하나가 여기 남을 때 해제한다
    bin: Vec<Arc<Sample>>,
    make: MakeInstrument,
    effects: HashMap<InsertId, Vec<NewEffect>>,
    slots: Slots,

    control: Producer<ControlMsg>,
    batches: Producer<Box<Batch>>,
    retired: Consumer<Box<Batch>>,
    meters: Arc<MeterBoard>,
    /// 큐에 자리가 없어 기다리는 음량. 스트립마다 마지막 것만 둔다
    waiting: HashMap<Handle, SetLevels>,
}

/// 인서트에 꽂을 것과 그것이 늦추는 샘플 수
struct NewEffect {
    processor: Option<Box<dyn RtProcessor>>,
    latency: u32,
}

/// 오디오가 지금 들고 있는 것의 그림
#[derive(Default)]
struct Graph {
    channels: BTreeMap<ChannelId, ChannelNode>,
    inserts: BTreeMap<InsertId, InsertNode>,
    edges: Vec<EdgeNode>,
}

struct ChannelNode {
    strip: Handle,
    levels: Levels,
    /// 무엇으로 만든 악기인가
    instrument: Option<(Handle, InstrumentKey)>,
    leaving: Vec<Handle>,
    /// 곡에서 지웠다. 소리가 다 사라지면 뺀다
    gone: bool,
}

/// 이것이 같으면 악기를 다시 만들지 않는다. 소리의 자리는 그 소리가 살아 있는 동안 하나뿐이다
type InstrumentKey = Option<(AssetId, usize)>;

struct InsertNode {
    strip: Handle,
    levels: Levels,
    nodes: Vec<(Handle, u32)>,
    gone: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
enum From {
    Channel(ChannelId),
    Insert(InsertId),
}

struct EdgeNode {
    from: From,
    to: InsertId,
    edge: Handle,
    on: bool,
    /// 줄이 늦출 수 있는 길이
    line: Option<u32>,
}

/// 오디오의 칸을 나눠 준다
struct Slots {
    generation: u32,
    nodes: Vec<u32>,
    strips: Vec<u32>,
    edges: Vec<u32>,
}

impl Slots {
    fn new() -> Self {
        let all = || (0..SLOTS as u32).rev().collect();
        Self {
            generation: 0,
            nodes: all(),
            strips: all(),
            edges: all(),
        }
    }

    fn take(generation: &mut u32, from: &mut Vec<u32>) -> Option<Handle> {
        let slot = from.pop()?;
        *generation = generation.wrapping_add(1).max(1);
        Some(Handle {
            slot,
            generation: *generation,
        })
    }

    fn node(&mut self) -> Option<Handle> {
        Self::take(&mut self.generation, &mut self.nodes)
    }

    fn strip(&mut self) -> Option<Handle> {
        Self::take(&mut self.generation, &mut self.strips)
    }

    fn edge(&mut self) -> Option<Handle> {
        Self::take(&mut self.generation, &mut self.edges)
    }
}

/// 만드는 중인 묶음
#[derive(Default)]
struct Parts {
    nodes_in: Vec<(Handle, Box<dyn RtProcessor>)>,
    strips_in: Vec<(Handle, Levels)>,
    levels: Vec<(Handle, Levels)>,
    new_edges: HashSet<Handle>,
    /// 막 생겨서 아직 소리가 없는 것. 여기서 나가는 길은 처음부터 열어 둔다
    fresh: HashSet<From>,
    nodes_out: Vec<u32>,
    strips_out: Vec<u32>,
    edges_out: Vec<u32>,
}

/// 한 번에 처리할 수 있는 인서트의 차례
struct Order {
    inserts: Vec<InsertId>,
    /// 인서트에 소리가 모두 모이는 때. 가장 늦은 길에 맞춘다
    arrives: HashMap<InsertId, u32>,
}

impl Conductor {
    /// 곡과 오디오 스레드가 가질 엔진을 만든다. `inputs`는 미디 입력마다 큐 하나다
    pub fn new(
        project: Project,
        rate: u32,
        inputs: Box<[Consumer<MidiMsg>]>,
        meters: Arc<MeterBoard>,
        make: MakeInstrument,
    ) -> (Self, EngineCore) {
        let (control, control_rx) = ring(1024);
        // 묶음은 하나가 적용된 것을 보고 다음 것을 보낸다. 칸은 넉넉하다
        let (batches, batches_rx) = ring(4);
        let (retired_tx, retired) = ring(8);
        let core = EngineCore::new(Wires {
            rate,
            snapshot: Box::new(empty(&project, rate)),
            control: control_rx,
            batches: batches_rx,
            retired: retired_tx,
            inputs,
            meters: Arc::clone(&meters),
        });
        let conductor = Self {
            rate,
            project,
            changed: true,
            graph: Graph::default(),
            sent: 0,
            turn: 0,
            sounds: HashMap::new(),
            bin: Vec::new(),
            make,
            effects: HashMap::new(),
            slots: Slots::new(),
            control,
            batches,
            retired,
            meters,
            waiting: HashMap::new(),
        };
        // 게시판은 앞의 엔진이 쓰던 것일 수 있다
        conductor.meters.forget();
        (conductor, core)
    }

    /// 곡이 바뀌었다. 여러 번 불러도 마지막 것만 보낸다
    pub fn follow(&mut self, project: &Project) {
        self.project = project.clone();
        self.changed = true;
    }

    /// 곡에서 쓰는 소리를 올렸다. 장치의 샘플레이트로 미리 바꿔 둔다
    pub fn add_sound(&mut self, id: AssetId, sound: &Sample) {
        let frames = resample(&sound.frames, sound.rate, self.rate);
        let sample = Arc::new(Sample {
            rate: self.rate,
            frames: frames.into_owned().into(),
        });
        self.bin.extend(self.sounds.insert(id, sample));
        self.changed = true;
    }

    /// 소리를 올렸는가
    pub fn has_sound(&self, id: AssetId) -> bool {
        self.sounds.contains_key(&id)
    }

    /// 인서트에 이펙트를 차례로 꽂는다. 곡에 슬롯이 생기기(plan.md의 3.5) 전까지 시험에서 쓴다.
    /// 인서트를 오디오에 처음 보내기 전에 불러야 한다
    #[doc(hidden)]
    pub fn put_effects(&mut self, id: InsertId, effects: Vec<(Box<dyn RtProcessor>, u32)>) {
        let new = effects.into_iter().map(|(processor, latency)| NewEffect {
            processor: Some(processor),
            latency,
        });
        self.effects.insert(id, new.collect());
    }

    pub fn transport(&mut self, cmd: TransportCmd) {
        self.send(ControlMsg::Transport(cmd));
    }

    /// 정지와 패닉처럼 잃으면 안 되는 것을 보낸다. 칸을 따로 남겨 두므로 차는 일이 없다
    pub fn send(&mut self, msg: ControlMsg) {
        let sent = self.control.push(msg);
        debug_assert!(sent.is_ok(), "오디오가 {RESERVED}개를 읽지 않았다");
    }

    /// 노브를 끄는 동안 채널의 음량을 바로 바꾼다. 곡에는 손을 뗄 때 명령 하나로 적는다
    pub fn drag_channel(&mut self, id: ChannelId, gain: f32, pan: f32, muted: bool) {
        if let Some(c) = self.graph.channels.get_mut(&id) {
            c.levels = Levels::new(gain, pan, muted);
            let (strip, levels) = (c.strip, c.levels);
            self.drag(strip, levels);
        }
    }

    pub fn drag_insert(&mut self, id: InsertId, gain: f32, pan: f32, muted: bool) {
        if let Some(i) = self.graph.inserts.get_mut(&id) {
            i.levels = Levels::new(gain, pan, muted);
            let (strip, levels) = (i.strip, i.levels);
            self.drag(strip, levels);
        }
    }

    fn drag(&mut self, strip: Handle, levels: Levels) {
        self.turn += 1;
        let turn = self.turn;
        self.waiting.insert(
            strip,
            SetLevels {
                strip,
                levels,
                turn,
            },
        );
        self.flush_levels();
    }

    fn flush_levels(&mut self) {
        let room = self.control.free().saturating_sub(RESERVED);
        let now: Vec<Handle> = self.waiting.keys().copied().take(room).collect();
        for set in now.iter().filter_map(|h| self.waiting.remove(h)) {
            let _ = self.control.push(ControlMsg::Levels(DragLevels(set)));
        }
    }

    /// 묶음을 아직 보내는 중이거나 옛것이 다 사라지지 않았다
    pub fn is_busy(&self) -> bool {
        self.changed || self.graph.has_leftovers() || self.meters.applied() < self.sent
    }

    /// 메인 스레드가 자주 부른다. 돌아온 것을 해제하고, 보낼 것이 있으면 보낸다
    pub fn tick(&mut self) {
        self.retired.drain().for_each(drop);
        self.bin.retain(|s| Arc::strong_count(s) > 1);
        self.flush_levels();
        if self.meters.applied() < self.sent {
            return; // 앞의 것을 아직 받지 않았다
        }
        let settled = self.meters.settled() >= self.sent;
        if !self.changed && !(settled && self.graph.has_leftovers()) {
            return;
        }
        let first = self.sent == 0;
        let mut parts = Parts::default();
        if settled {
            self.graph.sweep(&mut parts);
            self.graph.let_out();
        }
        // 닫는 중인 길이 새 길과 함께 고리를 이루면, 먼저 닫고 나서 다음 차례에 연다
        let wanted = self.wanted();
        let fits = self.order_with(&wanted);
        let closing = |e: &EdgeNode| !e.on || wanted.contains(&(e.from, e.to));
        if fits.is_none() && !settled && self.graph.edges.iter().all(closing) {
            return; // 닫으라고 이미 보냈다. 다 닫힐 때까지 기다린다
        }
        let order = match fits {
            Some(order) if self.changed => {
                self.grow(&wanted, &mut parts);
                self.changed = false;
                order
            }
            _ => {
                for e in &mut self.graph.edges {
                    e.on &= wanted.contains(&(e.from, e.to));
                }
                self.order().unwrap_or_else(|| self.order_anyway())
            }
        };
        let batch = self.batch(parts, &order, first);
        self.sent = batch.no;
        let sent = self.batches.push(batch);
        debug_assert!(sent.is_ok());
    }

    /// 곡이 바라는 길
    fn wanted(&self) -> HashSet<(From, InsertId)> {
        let p = &self.project;
        let channels = p.channels().iter();
        let channels = channels.filter_map(|(id, c)| Some((From::Channel(id), c.out?)));
        let inserts = p.inserts().iter();
        let inserts = inserts.filter_map(|(id, i)| Some((From::Insert(id), i.out?)));
        channels.chain(inserts).collect()
    }

    /// 지금 있는 길에 바라는 길을 더했을 때의 차례. 고리가 생기면 `None`
    fn order_with(&self, wanted: &HashSet<(From, InsertId)>) -> Option<Order> {
        let now = self.graph.edges.iter().map(|e| (e.from, e.to));
        let all: HashSet<(From, InsertId)> = now.chain(wanted.iter().copied()).collect();
        let mut inserts: HashSet<InsertId> = self.graph.inserts.keys().copied().collect();
        inserts.extend(self.project.inserts().order());
        self.sort(&inserts, &all)
    }

    fn order(&self) -> Option<Order> {
        let all = self.graph.edges.iter().map(|e| (e.from, e.to)).collect();
        let inserts = self.graph.inserts.keys().copied().collect();
        self.sort(&inserts, &all)
    }

    /// 여기로 오는 일은 없다. 보낸 적이 있는 그림에는 고리가 없다
    fn order_anyway(&self) -> Order {
        Order {
            inserts: self.graph.inserts.keys().copied().collect(),
            arrives: HashMap::new(),
        }
    }

    /// 소리가 흐르는 차례로 늘어놓고, 길마다 얼마나 늦는지 잰다
    fn sort(
        &self,
        inserts: &HashSet<InsertId>,
        edges: &HashSet<(From, InsertId)>,
    ) -> Option<Order> {
        let mut waits: BTreeMap<InsertId, usize> = inserts.iter().map(|i| (*i, 0)).collect();
        let mut next: HashMap<InsertId, Vec<InsertId>> = HashMap::new();
        for (from, to) in edges {
            if let From::Insert(from) = from {
                *waits.get_mut(to)? += 1;
                next.entry(*from).or_default().push(*to);
            }
        }
        // 번호 순으로 꺼내서 같은 곡이면 늘 같은 차례가 되게 한다
        let mut ready: Vec<InsertId> = waits.iter().filter(|w| *w.1 == 0).map(|w| *w.0).collect();
        let mut order = Order {
            inserts: Vec::with_capacity(inserts.len()),
            arrives: HashMap::new(),
        };
        while let Some(at) = ready.pop() {
            order.inserts.push(at);
            let leaves = order.arrives.get(&at).copied().unwrap_or(0) + self.latency(at);
            for to in next.remove(&at).unwrap_or_default() {
                let arrives = order.arrives.entry(to).or_default();
                *arrives = (*arrives).max(leaves);
                let left = waits.get_mut(&to)?;
                *left -= 1;
                if *left == 0 {
                    ready.push(to);
                }
            }
        }
        if order.inserts.len() < inserts.len() {
            return None;
        }
        // 마스터에서 나가는 길은 없으므로 맨 뒤로 보내도 된다
        let master = self.project.master();
        order.inserts.retain(|i| *i != master);
        order.inserts.push(master);
        Some(order)
    }

    fn latency(&self, id: InsertId) -> u32 {
        match self.graph.inserts.get(&id) {
            Some(i) => i.nodes.iter().map(|n| n.1).sum(),
            None => {
                let new = self.effects.get(&id).into_iter().flatten();
                new.map(|e| e.latency).sum()
            }
        }
    }

    /// 그림을 곡에 맞춘다. 없어진 것은 바로 빼지 않고 닫기만 한다
    fn grow(&mut self, wanted: &HashSet<(From, InsertId)>, parts: &mut Parts) {
        let project = self.project.clone();
        for (id, c) in project.channels().iter() {
            let levels = Levels::new(c.gain, c.pan, c.muted);
            let found = self.graph.channels.get_mut(&id).map(|c| {
                c.gone = false;
                if c.levels != levels {
                    parts.levels.push((c.strip, levels));
                    c.levels = levels;
                }
            });
            if found.is_none() {
                let Some(strip) = self.slots.strip() else {
                    continue;
                };
                parts.strips_in.push((strip, levels));
                parts.fresh.insert(From::Channel(id));
                let new = ChannelNode {
                    strip,
                    levels,
                    instrument: None,
                    leaving: Vec::new(),
                    gone: false,
                };
                self.graph.channels.insert(id, new);
            }
            self.fit_instrument(id, c, parts);
        }
        for (id, c) in &mut self.graph.channels {
            if !project.channels().contains(*id) {
                c.gone = true;
                c.leaving.extend(c.instrument.take().map(|i| i.0));
            }
        }

        for (id, i) in project.inserts().iter() {
            let levels = Levels::new(i.gain, i.pan, i.muted);
            if let Some(i) = self.graph.inserts.get_mut(&id) {
                i.gone = false;
                if i.levels != levels {
                    parts.levels.push((i.strip, levels));
                    i.levels = levels;
                }
                continue;
            }
            let Some(strip) = self.slots.strip() else {
                continue;
            };
            parts.strips_in.push((strip, levels));
            parts.fresh.insert(From::Insert(id));
            let mut nodes = Vec::new();
            for effect in self.effects.get_mut(&id).into_iter().flatten() {
                let handle = self.slots.node();
                if let (Some(handle), Some(processor)) = (handle, effect.processor.take()) {
                    parts.nodes_in.push((handle, processor));
                    nodes.push((handle, effect.latency));
                }
            }
            let new = InsertNode {
                strip,
                levels,
                nodes,
                gone: false,
            };
            self.graph.inserts.insert(id, new);
        }
        for (id, i) in &mut self.graph.inserts {
            i.gone = !project.inserts().contains(*id);
        }

        let mut missing = wanted.clone();
        for e in &mut self.graph.edges {
            e.on = missing.remove(&(e.from, e.to));
        }
        self.graph.let_out();
        let mut missing: Vec<(From, InsertId)> = missing.into_iter().collect();
        missing.sort_by_key(|(from, to)| (from.key(), *to));
        for (from, to) in missing {
            let Some(edge) = self.slots.edge() else {
                continue;
            };
            parts.new_edges.insert(edge);
            self.graph.edges.push(EdgeNode {
                from,
                to,
                edge,
                on: true,
                line: None,
            });
        }
    }

    /// 채널의 악기가 곡과 다르면 새로 만들고 옛것은 내보낸다
    fn fit_instrument(&mut self, id: ChannelId, c: &Channel, parts: &mut Parts) {
        let sound = match &c.source {
            Source::Sample(s) => self.sounds.get(&s.asset).map(|sound| (s.asset, sound)),
            _ => None,
        };
        let key: InstrumentKey = sound.map(|(id, s)| (id, Arc::as_ptr(s) as usize));
        let Some(node) = self.graph.channels.get_mut(&id) else {
            return;
        };
        if node.instrument.as_ref().is_some_and(|(_, now)| *now == key) {
            return;
        }
        node.leaving.extend(node.instrument.take().map(|i| i.0));
        let made = (self.make)(c, sound.map(|s| s.1), self.rate);
        if let Some(processor) = made
            && let Some(handle) = self.slots.node()
        {
            parts.nodes_in.push((handle, processor));
            node.instrument = Some((handle, key));
        }
    }

    fn batch(&mut self, parts: Parts, order: &Order, first: bool) -> Box<Batch> {
        let (edges_in, plans) = self.plan_edges(&parts, order, first);
        let snapshot = self.snapshot(order, plans);
        self.turn += 1;
        let turn = self.turn;
        let set = |(strip, levels)| SetLevels {
            strip,
            levels,
            turn,
        };
        let (slots, nodes): (Vec<u32>, Vec<Option<Box<NodeRuntime>>>) = parts
            .nodes_in
            .into_iter()
            .map(|(h, p)| (h.slot, Some(Box::new(NodeRuntime::new(h.generation, p)))))
            .unzip();
        self.slots.nodes.extend(&parts.nodes_out);
        self.slots.strips.extend(&parts.strips_out);
        self.slots.edges.extend(&parts.edges_out);
        Box::new(Batch {
            no: self.sent + 1,
            nodes_in: nodes.into(),
            node_slots: slots.into(),
            strips_in: parts.strips_in.into(),
            edges_in: edges_in.into(),
            levels: parts.levels.into_iter().map(set).collect(),
            snapshot: Box::new(snapshot),
            nodes_out: parts.nodes_out.into_iter().map(|s| (s, None)).collect(),
        })
    }

    /// 길마다 얼마나 늦출지 정하고, 줄이 모자라면 만든다
    fn plan_edges(
        &mut self,
        parts: &Parts,
        order: &Order,
        first: bool,
    ) -> (Vec<NewEdge>, HashMap<From, Vec<EdgePlan>>) {
        let place: HashMap<InsertId, u32> = (order.inserts.iter().copied()).zip(0..).collect();
        let arrives = |id: InsertId| order.arrives.get(&id).copied().unwrap_or(0);
        let leaves = |from: From| match from {
            From::Channel(_) => 0,
            From::Insert(id) => arrives(id) + self.latency(id),
        };
        let delays: Vec<u32> = (self.graph.edges.iter())
            .map(|e| arrives(e.to).saturating_sub(leaves(e.from)))
            .collect();
        // 닫는 길은 같은 곳에서 나가는 새 길이 열리기를 기다린다
        let opening: HashMap<From, Handle> = (self.graph.edges.iter())
            .filter(|e| e.on)
            .map(|e| (e.from, e.edge))
            .collect();

        let mut edges_in = Vec::new();
        let mut plans: HashMap<From, Vec<EdgePlan>> = HashMap::new();
        for (e, delay) in self.graph.edges.iter_mut().zip(delays) {
            let fits = match e.line {
                Some(holds) => holds >= delay,
                None => delay == 0,
            };
            let is_new = parts.new_edges.contains(&e.edge);
            let line = (!fits).then(|| {
                e.line = Some(delay);
                DelayLine::for_delay(delay)
            });
            if is_new || line.is_some() {
                edges_in.push(NewEdge {
                    edge: e.edge,
                    line,
                    open: first || parts.fresh.contains(&e.from),
                });
            }
            let Some(to) = place.get(&e.to) else { continue };
            plans.entry(e.from).or_default().push(EdgePlan {
                edge: e.edge,
                to: *to,
                on: e.on,
                delay,
                until: opening.get(&e.from).copied().filter(|_| !e.on),
            });
        }
        // 여는 것을 먼저 해야 닫는 쪽이 같은 블록에서 따라 닫는다
        plans.values_mut().for_each(|p| p.sort_by_key(|e| !e.on));
        (edges_in, plans)
    }

    fn snapshot(&self, order: &Order, mut edges: HashMap<From, Vec<EdgePlan>>) -> Snapshot {
        let p = &self.project;
        let clock = BeatClock {
            rate: self.rate,
            tempo: p.tempo(),
        };
        let mut outs = |from| edges.remove(&from).unwrap_or_default().into();
        let channels: Vec<ChannelPlan> = (self.graph.channels.iter())
            .map(|(id, c)| ChannelPlan {
                id: *id,
                strip: c.strip,
                node: c.instrument.as_ref().map(|i| i.0),
                leaving: c.leaving.clone().into(),
                outs: outs(From::Channel(*id)),
            })
            .collect();
        let place = |id: ChannelId| {
            let n = channels.binary_search_by_key(&id, |c| c.id).ok()?;
            Some((n as u32, p.channels().get(id)?))
        };

        let inserts = order.inserts.iter().filter_map(|id| {
            let i = self.graph.inserts.get(id)?;
            Some(InsertPlan {
                strip: i.strip,
                nodes: i.nodes.iter().map(|n| n.0).collect(),
                outs: outs(From::Insert(*id)),
            })
        });
        let inserts: Box<[InsertPlan]> = inserts.collect();

        let mut patterns: Vec<PatternPlan> = (p.patterns().iter())
            .map(|(id, pattern)| {
                let parts = pattern.parts.iter().filter_map(|(channel, part)| {
                    let (channel, c) = place(*channel)?;
                    Some(PartPlan {
                        channel,
                        notes: part.notes().clone(),
                        swing: Swing::new(p.swing() * c.swing),
                    })
                });
                let (len, parts) = (pattern.len.0.max(1), parts.collect());
                PatternPlan { id, len, parts }
            })
            .collect();
        patterns.sort_by_key(|p| p.id);
        let pattern_at = |id: PatternId| patterns.binary_search_by_key(&id, |p| p.id).ok();

        let (mut clips, mut sounds) = (Vec::new(), Vec::new());
        for (id, clip) in p.clips().iter() {
            let muted = clip.muted || p.lanes().get(clip.lane).is_none_or(|l| l.muted);
            if muted {
                continue;
            }
            let start = clock.sample_at(clip.at.0);
            match &clip.source {
                ClipSource::Pattern(c) => {
                    let Some(pattern) = pattern_at(c.pattern) else {
                        continue;
                    };
                    clips.push(PatternClipPlan {
                        id: *id,
                        pattern: pattern as u32,
                        at: clip.at.0,
                        from: c.from.0,
                        len: c.len.0,
                        span: span(start, clock.sample_at(clip.at.0 + c.len.0)),
                    });
                }
                ClipSource::Audio(a) => {
                    let Some((channel, c)) = place(a.channel) else {
                        continue;
                    };
                    let Source::Sample(s) = &c.source else {
                        continue;
                    };
                    let Some(sample) = self.sounds.get(&s.asset) else {
                        continue;
                    };
                    let whole = sample.frames.len() as u64;
                    let frames = |t: Flicks| t.frames(self.rate).min(whole);
                    let (from, to) = (frames(a.from), a.to.map_or(whole, frames));
                    if from >= to {
                        continue;
                    }
                    sounds.push(SoundClipPlan {
                        sound: ClipSound {
                            clip: *id,
                            channel,
                            sample: Arc::clone(sample),
                            from,
                            to,
                            gain: a.gain,
                        },
                        span: span(start, start + (to - from)),
                    });
                }
                ClipSource::Unknown(_) => {}
            }
        }
        let clips = line_up(clips);
        let mut clip_index: Vec<_> = clips.iter().map(|c| c.id).zip(0..).collect();
        clip_index.sort_unstable();
        Snapshot {
            clock,
            channels: channels.into(),
            buffers: vec![[0.0; 2]; inserts.len() * MAX_BLOCK].into(),
            inserts,
            patterns: patterns.into(),
            clips,
            clip_index: clip_index.into(),
            sounds: line_up(sounds),
        }
    }
}

impl From {
    fn insert(self) -> Option<InsertId> {
        match self {
            Self::Channel(_) => None,
            Self::Insert(id) => Some(id),
        }
    }

    fn key(self) -> (u8, u64) {
        match self {
            Self::Channel(id) => (0, id.0),
            Self::Insert(id) => (1, id.0),
        }
    }
}

impl Graph {
    /// 닫아서 이제 빼도 되는 것이 있는가
    fn has_leftovers(&self) -> bool {
        self.edges.iter().any(|e| !e.on)
            || self
                .channels
                .values()
                .any(|c| c.gone || !c.leaving.is_empty())
            || self.inserts.values().any(|i| i.gone)
    }

    /// 지운 것에서 나가는 길은 안의 소리가 다 빠질 때까지 열어 둔다. 들어오는 길과 함께 닫으면
    /// 두 번 줄어서 그 사이 소리가 꺼진다
    fn let_out(&mut self) {
        let fed: HashSet<InsertId> = self.edges.iter().map(|e| e.to).collect();
        for e in &mut self.edges {
            e.on |= match e.from {
                From::Channel(id) => self.channels.get(&id).is_some_and(|c| c.gone),
                From::Insert(id) => {
                    fed.contains(&id) && self.inserts.get(&id).is_some_and(|i| i.gone)
                }
            };
        }
    }

    /// 소리가 다 사라진 것을 뺀다
    fn sweep(&mut self, parts: &mut Parts) {
        let (channels, inserts) = (&self.channels, &mut self.inserts);
        let silent = |from| matches!(from, From::Channel(id) if channels[&id].gone);
        self.edges.retain(|e| {
            let stays = e.on && !silent(e.from);
            parts.edges_out.extend((!stays).then_some(e.edge.slot));
            stays
        });
        let ends = self
            .edges
            .iter()
            .flat_map(|e| [Some(e.to), e.from.insert()]);
        let used: HashSet<InsertId> = ends.flatten().collect();
        self.channels.retain(|_, c| {
            parts.nodes_out.extend(c.leaving.drain(..).map(|h| h.slot));
            parts.strips_out.extend(c.gone.then_some(c.strip.slot));
            !c.gone
        });
        inserts.retain(|id, i| {
            let stays = !i.gone || used.contains(id);
            if !stays {
                parts.nodes_out.extend(i.nodes.iter().map(|n| n.0.slot));
                parts.strips_out.push(i.strip.slot);
            }
            stays
        });
    }
}

fn span(start: u64, end: u64) -> Span {
    Span {
        start,
        end,
        reach: end,
    }
}

/// 첫 묶음이 오기 전까지 쓰는 빈 계획
fn empty(project: &Project, rate: u32) -> Snapshot {
    Snapshot {
        clock: BeatClock {
            rate,
            tempo: project.tempo(),
        },
        channels: Box::new([]),
        inserts: Box::new([]),
        patterns: Box::new([]),
        clips: Box::new([]),
        clip_index: Box::new([]),
        sounds: Box::new([]),
        buffers: Box::new([]),
    }
}
