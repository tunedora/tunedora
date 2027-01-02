//! 아무 명령이나 마구 넣는다. 곡이 늘 말이 되는지, 되돌리면 정확히 그 곡인지 본다.

mod common;

use common::{A, B, asset, executor, note, run, user};
use std::collections::HashSet;
use tunedora_base::{Flicks, Ticks};
use tunedora_command::{
    ChannelSet, ClipSet, Command, Executor, InsertSet, NewSource, PatternSet, Ref,
};
use tunedora_model::{ClipSource, Id, LaneId, Project, Source};

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % sides.max(1)
    }

    /// 대개 있는 것을, 가끔 없는 것을 고른다
    fn pick<K: Id>(&mut self, from: impl Iterator<Item = K>) -> Ref<K> {
        let all: Vec<K> = from.collect();
        if all.is_empty() || self.roll(40) == 0 {
            return Ref::Id(K::new(9_999_999));
        }
        Ref::Id(all[self.roll(all.len() as u64) as usize])
    }
}

fn any_command(d: &mut Dice, p: &Project) -> Command {
    let channel = d.pick(p.channels().iter().map(|c| c.0));
    let pattern = d.pick(p.patterns().iter().map(|c| c.0));
    let lane = d.pick(p.lanes().iter().map(|c| c.0));
    let insert = d.pick(p.inserts().iter().map(|c| c.0));
    let other = d.pick(p.inserts().iter().map(|c| c.0));
    let clip = d.pick(p.clips().iter().map(|c| *c.0));
    let sample = d.pick(p.assets().iter().map(|c| *c.0));
    let (at, name) = (d.roll(6) as usize, format!("{}", d.roll(100)));
    let (from, len) = (Ticks(d.roll(5000)), Ticks(d.roll(9000)));
    let temp = A;
    match d.roll(26) {
        0 => Command::AddAsset {
            temp,
            asset: asset(&name),
        },
        1 | 2 => Command::AddChannel {
            temp,
            name,
            at: Some(at),
        },
        3 | 4 => Command::SetChannel {
            id: channel,
            set: ChannelSet::Sample(sample),
        },
        5 => Command::SetChannel {
            id: channel,
            set: ChannelSet::Out((d.roll(5) > 0).then_some(insert)),
        },
        6 => Command::RemoveChannel { id: channel },
        7 | 8 => Command::AddPattern {
            temp,
            name,
            len,
            at: None,
        },
        9 => Command::CopyPattern {
            temp,
            id: pattern,
            name,
        },
        10 => Command::SetPattern {
            id: pattern,
            set: PatternSet::Len(len),
        },
        11 => Command::RemovePattern { id: pattern },
        12..=15 => {
            // 있는 노트 몇 개를 빼서 그 가운데 몇은 옮겨 넣고 새것도 넣는다
            let mut remove = vec![];
            if let (Ref::Id(p_id), Ref::Id(c_id)) = (pattern, channel) {
                let part = p.patterns().get(p_id).and_then(|p| p.parts.get(c_id));
                let notes = part.iter().flat_map(|p| p.notes.iter());
                remove = notes
                    .filter(|_| d.roll(3) == 0)
                    .map(|n| n.place())
                    .collect();
            }
            let moved: Vec<_> = remove.iter().filter(|_| d.roll(2) == 0).collect();
            let mut add: Vec<_> = (moved.iter())
                .map(|r| note(Some(r.id), d.roll(9000), 60))
                .collect();
            add.extend((0..d.roll(30)).map(|_| note(None, d.roll(9000), d.roll(129) as u8)));
            Command::EditNotes {
                pattern,
                channel,
                remove,
                add,
            }
        }
        16 => Command::AddLane {
            temp,
            name,
            at: Some(at),
        },
        17 => Command::RemoveLane { id: lane },
        18 => Command::MoveLane { id: lane, at },
        19 | 20 => Command::AddClip {
            temp: B,
            lane,
            at: from,
            source: if d.roll(2) == 0 {
                NewSource::Pattern { pattern, from, len }
            } else {
                NewSource::Audio {
                    channel,
                    from: Flicks(d.roll(100)),
                    to: Some(Flicks(d.roll(1000))),
                    gain: 1.0,
                }
            },
        },
        21 => Command::SetClip {
            id: clip,
            set: ClipSet::Lane(lane),
        },
        22 => Command::RemoveClip { id: clip },
        23 => Command::AddInsert {
            temp,
            name,
            at: None,
        },
        24 => Command::SetInsert {
            id: insert,
            set: InsertSet::Out(Some(other)),
        },
        _ => Command::RemoveInsert { id: insert },
    }
}

/// 어떤 명령 뒤에도 지켜져야 하는 것
fn check(p: &Project) {
    let inserts = p.inserts();
    assert_eq!(inserts.iter().count(), inserts.len());
    assert_eq!(p.channels().iter().count(), p.channels().len());
    for (id, i) in inserts.iter() {
        assert!(i.out.is_none_or(|o| inserts.contains(o)));
        let road: Vec<_> = p.route(id).collect();
        let once: HashSet<_> = road.iter().collect();
        assert!(once.len() == road.len() && road.len() <= inserts.len());
        // 길이 끝나는 곳은 마스터이거나 아무 데도 보내지 않는 칸이다
        let end = inserts.get(*road.last().unwrap()).unwrap();
        assert!(end.out.is_none());
    }
    assert!(inserts.get(p.master()).unwrap().out.is_none());
    for (_, c) in p.channels().iter() {
        assert!(c.out.is_none_or(|o| inserts.contains(o)));
        if let Source::Sample(a) = c.source {
            assert!(p.assets().contains(a));
        }
    }
    let mut ids = HashSet::new();
    for (_, pattern) in p.patterns().iter() {
        for (channel, part) in pattern.parts.iter() {
            assert!(p.channels().contains(*channel) && !part.notes.is_empty());
            assert!(part.notes.iter().is_sorted_by_key(|n| n.place()));
            ids.clear();
            assert!(part.notes.iter().all(|n| ids.insert(n.id)));
        }
    }
    for (_, c) in p.clips().iter() {
        assert!(p.lanes().contains(c.lane));
        assert!(match &c.source {
            ClipSource::Pattern(x) => p.patterns().contains(x.pattern),
            ClipSource::Audio(x) => p.channels().contains(x.channel),
        });
    }
}

#[test]
fn anything_goes_and_undo_is_exact() {
    let (mut worked, mut idle, mut refused) = (0, 0, 0);
    for seed in 1..=60 {
        let mut d = Dice(seed * 7919);
        let mut e: Executor = executor();
        let mut past = vec![e.project().clone()];
        for _ in 0..150 {
            let before = e.project().clone();
            let commands = (0..=d.roll(2)).map(|_| any_command(&mut d, &before));
            let commands = commands.collect();
            match run(&mut e, commands) {
                Ok(done) if done.rev == before.rev() => {
                    idle += 1;
                    assert!(*e.project() == before);
                }
                Ok(_) => {
                    worked += 1;
                    assert!(e.project().rev() > before.rev() && *e.project() != before);
                    past.push(e.project().clone());
                }
                Err(_) => {
                    refused += 1;
                    assert!(*e.project() == before);
                }
            }
            check(e.project());
        }
        let last = past.len() - 1;
        for n in (0..last).rev() {
            e.undo(user()).unwrap();
            assert!(*e.project() == past[n], "{seed} undo {n}");
        }
        assert_eq!(e.undo(user()), None);
        for (n, then) in past.iter().enumerate().skip(1) {
            e.redo(user()).unwrap();
            assert!(e.project() == then, "{seed} redo {n}");
        }
        assert_eq!(e.redo(user()), None);
    }
    // 시험이 한쪽으로 쏠리지 않았는지
    let counts = (worked, idle, refused);
    assert!(worked > 3000 && idle > 50 && refused > 500, "{counts:?}");
}

#[test]
fn ids_are_never_used_again() {
    let mut e = executor();
    let add = || {
        vec![Command::AddLane {
            temp: A,
            name: "Lane".into(),
            at: None,
        }]
    };
    let first: LaneId = run(&mut e, add()).unwrap().id(A).unwrap();
    e.undo(user());
    let second: LaneId = run(&mut e, add()).unwrap().id(A).unwrap();
    assert!(second > first);
    assert_eq!(e.redo(user()), None); // 새로 한 일이 있으면 되돌린 것은 버린다
}

#[test]
fn old_steps_are_let_go() {
    let mut e = executor();
    for n in 0..700 {
        run(&mut e, vec![Command::SetTempo(100.0 + f64::from(n) * 0.1)]).unwrap();
    }
    assert_eq!(e.undo_labels().count(), 500);
}
