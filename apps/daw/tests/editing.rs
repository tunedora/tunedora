//! 재생하면서 아무 편집이나 한다. 튀는 소리, 걸린 노트, 오디오 스레드의 할당이 하나도 없어야 한다.

use std::sync::Arc;
use tunedora_app::rack::Rack;
use tunedora_base::rt::{CheckedAlloc, RtScope, violations};
use tunedora_base::{Flicks, Qpc, Sample, Ticks};
use tunedora_command::{
    ChannelSet, ClipSet, Command, Executor, InsertSet, LaneSet, NewNote, NewSource, PatternSet,
    Ref, TempId, Transaction, UserToken,
};
use tunedora_engine::{
    BlockTime, Conductor, ControlMsg, EngineCore, MeterBoard, PlayMode, TransportCmd,
};
use tunedora_model::{Asset, AssetId, Id, Project};
use tunedora_sampler::{PITCH, VOLUME};

#[global_allocator]
static ALLOC: CheckedAlloc = CheckedAlloc;

const RATE: u32 = 48_000;
const BEAT: u64 = 40_320;

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = (self.0)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % sides.max(1)
    }

    fn pick<K: Id>(&mut self, from: impl Iterator<Item = K>) -> Ref<K> {
        let all: Vec<K> = from.collect();
        let none = Ref::Id(K::new(9_999_999));
        let n = self.roll(all.len() as u64) as usize;
        all.get(n).map_or(none, |k| Ref::Id(*k))
    }
}

/// 부드럽게 오르내리는 소리. 이 소리 자체에는 튀는 곳이 없다
fn hump(frames: usize) -> Sample {
    let at = |n: usize| {
        let turn = n as f32 / frames as f32 * std::f32::consts::TAU;
        0.025 * (1.0 - turn.cos())
    };
    Sample {
        rate: RATE,
        frames: (0..frames).map(|n| [at(n); 2]).collect(),
    }
}

/// 소리마다 길이가 다르다
const LENGTHS: [usize; 3] = [6_000, 12_000, 20_000];

fn asset(n: usize) -> Asset {
    Asset {
        name: "hump".into(),
        path: "hump.wav".into(),
        hash: [n as u8; 32],
        frames: LENGTHS[n] as u64,
        rate: RATE,
        channels: 2,
        extra: Default::default(),
    }
}

fn note(d: &mut Dice) -> NewNote {
    NewNote {
        id: None,
        at: Ticks(d.roll(2 * BEAT)),
        len: Ticks(1 + d.roll(BEAT)),
        key: 60,
        vel: 1.0,
        muted: false,
    }
}

/// 소리가 나는 곡을 깨지 않으면서 이것저것 바꾼다. 몇 개는 거절된다
fn any_edit(d: &mut Dice, p: &Project) -> Vec<Command> {
    let channel = d.pick(p.channels().iter().map(|c| c.0));
    let pattern = d.pick(p.patterns().iter().map(|c| c.0));
    let lane = d.pick(p.lanes().iter().map(|c| c.0));
    let insert = d.pick(p.inserts().iter().map(|c| c.0));
    let other = d.pick(p.inserts().iter().map(|c| c.0));
    let clip = d.pick(p.clips().iter().map(|c| *c.0));
    let sound = d.pick(p.assets().iter().map(|c| *c.0));
    let (at, temp, name) = (Ticks(d.roll(8 * BEAT)), TempId(0), String::from("x"));
    let on = d.roll(2) == 0;
    let some = |full: usize| full < 8;
    let gain = 0.5 + d.roll(100) as f32 / 100.0;
    let one = match d.roll(31) {
        0 if some(p.channels().len()) => {
            return vec![
                Command::AddChannel {
                    temp,
                    name,
                    at: None,
                },
                Command::SetChannel {
                    id: Ref::New(temp),
                    set: ChannelSet::Sample(sound),
                },
            ];
        }
        1 if p.channels().len() > 2 => Command::RemoveChannel { id: channel },
        2 => Command::SetChannel {
            id: channel,
            set: ChannelSet::Sample(sound),
        },
        3..=5 => Command::SetChannel {
            id: channel,
            set: ChannelSet::Out((d.roll(8) > 0).then_some(insert)),
        },
        6 => Command::SetChannel {
            id: channel,
            set: ChannelSet::Muted(on),
        },
        7 => Command::SetChannel {
            id: channel,
            set: ChannelSet::Gain(gain),
        },
        8 if some(p.patterns().len()) => Command::CopyPattern {
            temp,
            id: pattern,
            name,
        },
        9 if p.patterns().len() > 2 => Command::RemovePattern { id: pattern },
        10 => Command::SetPattern {
            id: pattern,
            set: PatternSet::Len(Ticks(BEAT / 2 + d.roll(4 * BEAT))),
        },
        11..=14 => {
            let mut remove = vec![];
            if let (Ref::Id(p_id), Ref::Id(c_id)) = (pattern, channel) {
                let part = p.patterns().get(p_id).and_then(|p| p.parts.get(c_id));
                let notes = part.iter().flat_map(|p| p.notes().iter());
                let some = notes.filter(|_| d.roll(2) == 0).map(|n| n.place());
                remove = some.collect();
            }
            let add = (0..d.roll(5)).map(|_| note(d)).collect();
            Command::EditNotes {
                pattern,
                channel,
                remove,
                add,
            }
        }
        15 | 16 if p.clips().len() < 12 => Command::AddClip {
            temp,
            lane,
            at,
            source: NewSource::Pattern {
                pattern,
                from: Ticks(d.roll(BEAT)),
                len: Ticks(BEAT + d.roll(8 * BEAT)),
            },
        },
        17 | 18 if p.clips().len() < 12 => Command::AddClip {
            temp,
            lane,
            at,
            source: NewSource::Audio {
                channel,
                from: Flicks::from_frames(d.roll(4000), RATE),
                to: on.then(|| Flicks::from_frames(4001 + d.roll(9000), RATE)),
                gain: 1.0,
            },
        },
        19 => Command::SetClip {
            id: clip,
            set: ClipSet::At(at),
        },
        20 => Command::SetClip {
            id: clip,
            set: ClipSet::Muted(on),
        },
        21 => Command::RemoveClip { id: clip },
        22 if some(p.inserts().len()) => Command::AddInsert {
            temp,
            name,
            at: None,
        },
        23 | 24 => Command::SetInsert {
            id: insert,
            set: InsertSet::Out(Some(other)),
        },
        29 => Command::SetChannel {
            id: channel,
            set: ChannelSet::Param {
                id: [VOLUME, PITCH][d.roll(2) as usize],
                value: d.roll(24) as f64 - 12.0,
            },
        },
        25 => Command::RemoveInsert { id: insert },
        26 => Command::SetLane {
            id: lane,
            set: LaneSet::Muted(on),
        },
        27 => Command::SetTempo(100.0 + d.roll(60) as f64),
        28 => Command::SetSwing(d.roll(100) as f32 / 100.0),
        _ => Command::SetInsert {
            id: insert,
            set: InsertSet::Pan(d.roll(200) as f32 / 100.0 - 1.0),
        },
    };
    vec![one]
}

/// 채널 둘, 버스 하나, 패턴 둘, 줄 둘과 클립 몇 개
fn first_song(d: &mut Dice) -> Vec<Command> {
    let t = TempId;
    let name = || String::from("x");
    let mut all = vec![];
    for n in 0..3 {
        let (temp, asset) = (t(n), asset(n as usize));
        all.push(Command::AddAsset { temp, asset });
    }
    let temp = t(20);
    all.push(Command::AddInsert {
        temp,
        name: name(),
        at: None,
    });
    for n in 0..2 {
        let id = Ref::New(t(10 + n));
        let temp = t(10 + n);
        all.push(Command::AddChannel {
            temp,
            name: name(),
            at: None,
        });
        let set = ChannelSet::Sample(Ref::New(t(n)));
        all.push(Command::SetChannel { id, set });
        let set = ChannelSet::Out(Some(Ref::New(t(20))));
        all.push(Command::SetChannel { id, set });
    }
    for n in 0..2 {
        let (temp, len) = (t(30 + n), Ticks::beats(2));
        all.push(Command::AddPattern {
            temp,
            name: name(),
            len,
            at: None,
        });
        for channel in 0..2 {
            all.push(Command::EditNotes {
                pattern: Ref::New(temp),
                channel: Ref::New(t(10 + channel)),
                remove: vec![],
                add: (0..3).map(|_| note(d)).collect(),
            });
        }
        let temp = t(40 + n);
        all.push(Command::AddLane {
            temp,
            name: name(),
            at: None,
        });
        all.push(Command::AddClip {
            temp: t(50 + n),
            lane: Ref::New(temp),
            at: Ticks(0),
            source: NewSource::Pattern {
                pattern: Ref::New(t(30 + n)),
                from: Ticks(0),
                len: Ticks::beats(8),
            },
        });
    }
    all
}

struct Studio {
    executor: Executor,
    conductor: Conductor,
    core: EngineCore,
    meters: Arc<MeterBoard>,
    now: Qpc,
}

impl Studio {
    fn new(user: &UserToken, d: &mut Dice) -> Self {
        let mut executor = Executor::new(Project::new());
        let commands = first_song(d);
        let label = "first".into();
        let done = executor
            .commit(user, Transaction { label, commands })
            .unwrap();
        let meters = Arc::new(MeterBoard::default());
        let project = executor.project().clone();
        let board = Arc::clone(&meters);
        let (mut conductor, core) = Conductor::new(
            project,
            RATE,
            Box::new([]),
            board,
            Rack::open().unwrap().instruments(),
        );
        for (n, length) in LENGTHS.iter().enumerate() {
            let id: AssetId = done.id(TempId(n as u32)).unwrap();
            conductor.add_sound(id, Arc::new(hump(*length)));
        }
        Self {
            executor,
            conductor,
            core,
            meters,
            now: Qpc(0),
        }
    }

    fn block(&mut self, out: &mut [f32]) {
        let (start, heard) = (self.now, None);
        let _rt = RtScope::enter();
        self.core.fill(out, 2, BlockTime { start, heard });
        self.now = self.now.plus_frames(out.len() as i64 / 2, RATE);
    }
}

/// 꺾이는 정도. 미끄러지는 것은 작고 튀는 것은 크다
fn kink(w: &[f32]) -> f32 {
    (w[2] - 2.0 * w[1] + w[0]).abs()
}

#[test]
fn nothing_sticks_clicks_or_allocates_while_everything_changes() {
    let user = UserToken::issue().unwrap();
    let (mut edits, mut loudest, mut worst) = (0, 0.0f32, 0.0f32);
    for seed in 1..=100 {
        let mut d = Dice(seed * 6007);
        let mut s = Studio::new(&user, &mut d);
        s.conductor.transport(TransportCmd::Play);
        // 5ms 여닫기가 한 블록에 끝나는 것과 여러 블록에 걸치는 것을 섞는다
        let mut out = vec![0.0; [480, 64, 200, 1024][seed as usize % 4] * 2];
        // 앞 블록의 끝 두 샘플을 이어 붙여 본다
        let mut sides = [vec![0.0f32; 2], vec![0.0f32; 2]];
        let mut paused = false;
        for step in 0..600 {
            // 거의 늘 틀어 둔다. 재생하며 고치는 것을 보는 시험이다
            if paused && d.roll(4) == 0 {
                paused = false;
                s.conductor.transport(TransportCmd::Play);
            }
            if d.roll(3) == 0 {
                match d.roll(13) {
                    0 | 1 => drop(s.executor.undo(&user)),
                    2 => drop(s.executor.redo(&user)),
                    3 => s
                        .conductor
                        .transport(TransportCmd::Seek(Ticks(d.roll(8 * BEAT)))),
                    4 => {
                        let from = d.roll(4 * BEAT);
                        let to = from + 2000 + d.roll(4 * BEAT);
                        let range = (d.roll(2) == 0).then_some((Ticks(from), Ticks(to)));
                        s.conductor.transport(TransportCmd::Loop(range));
                    }
                    5 => {
                        let first = s.executor.project().patterns().order().first();
                        let mode = match first.filter(|_| d.roll(2) == 0) {
                            Some(id) => PlayMode::Pattern(*id),
                            None => PlayMode::Song,
                        };
                        s.conductor.transport(TransportCmd::Mode(mode));
                    }
                    6 if d.roll(4) == 0 => s.conductor.send(ControlMsg::Panic),
                    7 => {
                        paused = true;
                        s.conductor.transport(TransportCmd::Pause);
                    }
                    _ => {
                        let commands = any_edit(&mut d, s.executor.project());
                        let label = "edit".into();
                        let edit = s.executor.commit(&user, Transaction { label, commands });
                        edits += u32::from(edit.is_ok());
                    }
                }
                s.conductor.follow(s.executor.project());
            }
            // 메인은 오디오보다 자주 돌기도 하고 늦기도 한다
            for _ in 0..d.roll(3) {
                s.conductor.tick();
            }
            let before = violations();
            s.block(&mut out);
            assert_eq!(violations(), before, "{seed} {step}");

            for (n, side) in sides.iter_mut().enumerate() {
                side.drain(..side.len() - 2);
                side.extend(out.iter().skip(n).step_by(2));
                let peak = side.iter().fold(0.0f32, |a, s| a.max(s.abs()));
                let bend = side.windows(3).map(kink).fold(0.0, f32::max);
                // 소리 하나가 갑자기 끊기면 0.05만큼 꺾인다
                assert!(bend <= 0.04 * peak + 0.002, "{seed} {step}: {bend} {peak}");
                (loudest, worst) = (loudest.max(peak), worst.max(bend));
            }
        }
        s.conductor.transport(TransportCmd::Stop);
        for _ in 0..200 * 480 / (out.len() / 2) {
            s.conductor.tick();
            s.block(&mut out);
        }
        assert!(out.iter().all(|s| *s == 0.0), "{seed}");
        assert_eq!(s.meters.notes(), 0, "{seed}");
        assert!(!s.conductor.is_busy(), "{seed}");
    }
    assert!(edits > 5000 && loudest > 0.2, "{edits} {loudest}");
    println!("편집 {edits}번, 가장 큰 소리 {loudest}, 가장 크게 꺾인 것 {worst}");
}
