mod common;

use common::{A, B, C, D, asset, executor, note, run, user};
use tunedora_base::{Flicks, TICKS_PER_BEAT, Ticks};
use tunedora_command::{
    ChannelSet, ClipSet, Command, Executor, Fault, InsertSet, NewSource, PatternSet, Ref, TempId,
};
use tunedora_model::{
    Asset, AssetId, ChannelId, ClipId, ClipSource, Id, InsertId, LaneId, NoteRef, PatternId,
    Project, Source,
};

fn insert(e: &mut Executor, name: &str) -> InsertId {
    let add = Command::AddInsert {
        temp: A,
        name: name.into(),
        at: None,
    };
    run(e, vec![add]).unwrap().id(A).unwrap()
}

fn route(from: InsertId, to: Option<InsertId>) -> Command {
    Command::SetInsert {
        id: from.into(),
        set: InsertSet::Out(to.map(Ref::Id)),
    }
}

/// 킥 샘플을 끼운 채널을 만들어 줄에 바로 놓기까지 한 번에 한다
fn drop_a_kick(e: &mut Executor) -> (ChannelId, LaneId, ClipId) {
    let done = run(
        e,
        vec![
            Command::AddAsset {
                temp: A,
                asset: asset("kick"),
            },
            Command::AddChannel {
                temp: B,
                name: "Kick".into(),
                at: None,
            },
            Command::SetChannel {
                id: Ref::New(B),
                set: ChannelSet::Sample(Ref::New(A)),
            },
            Command::AddLane {
                temp: C,
                name: "Kick".into(),
                at: None,
            },
            Command::AddClip {
                temp: D,
                lane: Ref::New(C),
                at: Ticks::beats(4),
                source: NewSource::Audio {
                    channel: Ref::New(B),
                    from: Flicks::ZERO,
                    to: None,
                    gain: 1.0,
                },
            },
        ],
    )
    .unwrap();
    assert_eq!(done.id::<PatternId>(D), None); // 종류가 다르면 주지 않는다
    (
        done.id(B).unwrap(),
        done.id(C).unwrap(),
        done.id(D).unwrap(),
    )
}

#[test]
fn one_drop_is_one_undo() {
    let mut e = executor();
    let empty = e.project().clone();
    let (kick, lane, clip) = drop_a_kick(&mut e);
    let p = e.project();
    assert_eq!(p.channels().get(kick).unwrap().out, Some(p.master()));
    assert_eq!(p.clips().get(clip).unwrap().lane, lane);
    let full = p.clone();
    assert_eq!(e.undo(user()).as_deref(), Some("test"));
    assert!(*e.project() == empty);
    assert_eq!(e.undo(user()), None);
    assert_eq!(e.redo(user()).as_deref(), Some("test"));
    assert!(*e.project() == full);
}

#[test]
fn swapping_the_sample_changes_every_placed_clip() {
    let mut e = executor();
    let (kick, lane, _) = drop_a_kick(&mut e);
    let place = |n: u32| Command::AddClip {
        temp: TempId(100 + n),
        lane: lane.into(),
        at: Ticks::beats(8 + u64::from(n)),
        source: NewSource::Audio {
            channel: kick.into(),
            from: Flicks::ZERO,
            to: None,
            gain: 1.0,
        },
    };
    run(&mut e, (0..100).map(place).collect()).unwrap();
    let swap = vec![
        Command::AddAsset {
            temp: A,
            asset: asset("better kick"),
        },
        Command::SetChannel {
            id: kick.into(),
            set: ChannelSet::Sample(Ref::New(A)),
        },
    ];
    let better: AssetId = run(&mut e, swap).unwrap().id(A).unwrap();
    let p = e.project();
    assert_eq!(
        p.channels().get(kick).unwrap().source,
        Source::sample(better)
    );
    let on_kick = |s: &ClipSource| matches!(s, ClipSource::Audio(a) if a.channel == kick);
    assert_eq!(
        p.clips().iter().filter(|(_, c)| on_kick(&c.source)).count(),
        101
    );
}

#[test]
fn a_failed_step_undoes_the_whole_transaction() {
    let mut e = executor();
    drop_a_kick(&mut e);
    let before = e.project().clone();
    let error = run(
        &mut e,
        vec![
            Command::AddPattern {
                temp: A,
                name: "Beat".into(),
                len: Ticks::beats(4),
                at: None,
            },
            Command::SetTempo(128.0),
            Command::SetTempo(f64::NAN),
        ],
    )
    .unwrap_err();
    assert_eq!(error.command, 2);
    assert!(matches!(
        error.fault,
        Fault::OutOfRange { what: "tempo", .. }
    ));
    assert!(*e.project() == before && e.project().rev() == before.rev());
    assert_eq!(e.undo_labels().count(), 1);
}

#[test]
fn notes_move_by_taking_them_out_and_putting_them_back() {
    let mut e = executor();
    let add = vec![
        Command::AddChannel {
            temp: A,
            name: "Hat".into(),
            at: None,
        },
        Command::AddPattern {
            temp: B,
            name: "Beat".into(),
            len: Ticks::beats(4),
            at: None,
        },
        Command::EditNotes {
            pattern: Ref::New(B),
            channel: Ref::New(A),
            remove: vec![],
            add: (0..4).map(|n| note(None, n * 1000, 60)).collect(),
        },
    ];
    let done = run(&mut e, add).unwrap();
    let (hat, beat) = (
        done.id::<ChannelId>(A).unwrap(),
        done.id::<PatternId>(B).unwrap(),
    );
    let notes = |e: &Executor| -> Vec<(u64, u64)> {
        let p = e.project().patterns().get(beat).unwrap();
        let part = p.parts.get(hat);
        part.map_or(vec![], |p| {
            p.notes().iter().map(|n| (n.at.0, n.id.get())).collect()
        })
    };
    let before = notes(&e);
    let second = NoteRef {
        at: Ticks(1000),
        id: Id::new(before[1].1),
    };
    let edit = |remove, add| {
        vec![Command::EditNotes {
            pattern: beat.into(),
            channel: hat.into(),
            remove,
            add,
        }]
    };
    run(
        &mut e,
        edit(vec![second], vec![note(Some(second.id), 2500, 62)]),
    )
    .unwrap();
    let ats: Vec<u64> = notes(&e).iter().map(|n| n.0).collect();
    assert_eq!(ats, [0, 2000, 2500, 3000]);
    assert!(notes(&e).contains(&(2500, second.id.get())));

    // 이제 그 자리에는 없다
    let gone = run(&mut e, edit(vec![second], vec![])).unwrap_err();
    assert_eq!(gone.fault, Fault::UnknownNote(second));
    let stolen = run(&mut e, edit(vec![], vec![note(Some(second.id), 0, 60)])).unwrap_err();
    assert_eq!(stolen.fault, Fault::NoteIdInUse(second.id.get()));

    // 다 지우면 패턴에 빈칸이 남지 않는다
    let all = notes(&e).into_iter().map(|n| NoteRef {
        at: Ticks(n.0),
        id: Id::new(n.1),
    });
    run(&mut e, edit(all.collect(), vec![])).unwrap();
    assert!(e.project().patterns().get(beat).unwrap().parts.is_empty());
}

#[test]
fn sound_cannot_come_back_to_itself() {
    let mut e = executor();
    let [a, b, c] = ["A", "B", "C"].map(|n| insert(&mut e, n));
    run(&mut e, vec![route(a, Some(b)), route(b, Some(c))]).unwrap();
    let error = run(&mut e, vec![route(c, Some(a))]).unwrap_err();
    let path = vec![c, a, b, c];
    assert_eq!(error.fault, Fault::WouldCycle { path });
    let itself = run(&mut e, vec![route(a, Some(a))]).unwrap_err();
    assert_eq!(itself.fault, Fault::WouldCycle { path: vec![a, a] });
    let master = e.project().master();
    let fault = run(&mut e, vec![route(master, Some(a))]).unwrap_err().fault;
    assert_eq!(fault, Fault::Master);
    assert!(e.project().route(a).eq([a, b, c, master]));
}

#[test]
fn removing_an_insert_joins_the_road() {
    let mut e = executor();
    let [drums, bus] = ["Drums", "Bus"].map(|n| insert(&mut e, n));
    let (kick, _, _) = drop_a_kick(&mut e);
    let out = Command::SetChannel {
        id: kick.into(),
        set: ChannelSet::Out(Some(drums.into())),
    };
    run(&mut e, vec![route(drums, Some(bus)), out]).unwrap();
    let remove = |id: InsertId| vec![Command::RemoveInsert { id: id.into() }];
    run(&mut e, remove(drums)).unwrap();
    assert_eq!(e.project().channels().get(kick).unwrap().out, Some(bus));
    run(&mut e, remove(bus)).unwrap();
    let master = e.project().master();
    assert_eq!(e.project().channels().get(kick).unwrap().out, Some(master));
    assert_eq!(
        run(&mut e, remove(master)).unwrap_err().fault,
        Fault::Master
    );
}

#[test]
fn a_shorter_pattern_keeps_its_hidden_notes() {
    let mut e = executor();
    let done = run(
        &mut e,
        vec![
            Command::AddChannel {
                temp: A,
                name: "Bass".into(),
                at: None,
            },
            Command::AddPattern {
                temp: B,
                name: "Bass".into(),
                len: Ticks::beats(8),
                at: None,
            },
            Command::EditNotes {
                pattern: Ref::New(B),
                channel: Ref::New(A),
                remove: vec![],
                add: vec![note(None, Ticks::beats(7).0, 40)],
            },
            Command::SetPattern {
                id: Ref::New(B),
                set: PatternSet::Len(Ticks::beats(4)),
            },
        ],
    )
    .unwrap();
    let (bass, id) = (done.id(A).unwrap(), done.id::<PatternId>(B).unwrap());
    let pattern = e.project().patterns().get(id).unwrap();
    assert_eq!(pattern.parts.get(bass).unwrap().notes().len(), 1);
}

#[test]
fn wrong_requests_say_what_is_wrong() {
    let mut e = executor();
    let (kick, lane, clip) = drop_a_kick(&mut e);
    let mut fault = |c: Command| run(&mut e, vec![c]).unwrap_err().fault;
    let gone = Command::RemoveChannel {
        id: ChannelId(999).into(),
    };
    let (kind, id) = ("channel", 999);
    assert_eq!(fault(gone), Fault::UnknownId { kind, id });
    let early = Command::MoveLane {
        id: Ref::New(B),
        at: 0,
    };
    let (kind, temp) = ("lane", B);
    assert_eq!(fault(early), Fault::UnknownTemp { kind, temp });
    let set = |set| Command::SetClip {
        id: clip.into(),
        set,
    };
    let (from, len) = (Ticks(0), Ticks(1));
    assert_eq!(fault(set(ClipSet::Span { from, len })), Fault::WrongClip);
    for (from, to) in [(5, 5), (9, 2)] {
        let (from, to) = (Flicks(from), Some(Flicks(to)));
        let got = fault(set(ClipSet::Trim { from, to }));
        assert!(matches!(got, Fault::OutOfRange { .. }), "{got:?}");
    }
    for gain in [-0.1, 4.1, f32::NAN, f32::INFINITY] {
        let set = ChannelSet::Gain(gain);
        let id = kick.into();
        let got = fault(Command::SetChannel { id, set });
        assert!(matches!(got, Fault::OutOfRange { .. }), "{got:?}");
    }
    let empty = vec![
        Command::AddChannel {
            temp: A,
            name: "Empty".into(),
            at: None,
        },
        Command::AddClip {
            temp: B,
            lane: lane.into(),
            at: Ticks(0),
            source: NewSource::Audio {
                channel: Ref::New(A),
                from: Flicks::ZERO,
                to: None,
                gain: 1.0,
            },
        },
    ];
    assert_eq!(run(&mut e, empty).unwrap_err().fault, Fault::NoSample);
}

#[test]
fn a_change_that_changes_nothing_keeps_the_redo() {
    let mut e = executor();
    let (kick, _, _) = drop_a_kick(&mut e);
    run(&mut e, vec![Command::SetTempo(128.0)]).unwrap();
    e.undo(user());
    let rev = e.project().rev();
    let back = Command::SetChannel {
        id: kick.into(),
        set: ChannelSet::Gain(1.0),
    };
    assert_eq!(run(&mut e, vec![back]).unwrap().rev, rev);
    run(&mut e, vec![]).unwrap();
    assert_eq!((e.undo_labels().count(), e.redo_labels().count()), (1, 1));
}

#[test]
fn the_same_sound_is_kept_once() {
    let mut e = executor();
    let mut add = |name| {
        let (temp, asset) = (A, asset(name));
        let done = run(&mut e, vec![Command::AddAsset { temp, asset }]).unwrap();
        (done.id::<AssetId>(A), e.project().assets().len())
    };
    let first = add("kick");
    assert_eq!((first.1, add("clap").1), (1, 2));
    assert_eq!(add("kick").1, 2);
    // 한 묶음에서 다시 넣으면 있던 번호를 준다
    let again = vec![
        Command::AddAsset {
            temp: A,
            asset: asset("kick"),
        },
        Command::SetTempo(99.0),
    ];
    assert_eq!(run(&mut e, again).unwrap().id(A), first.0);
}

#[test]
fn broken_sounds_and_endless_loops_are_refused() {
    let mut e = executor();
    let good = asset("kick");
    for bad in [
        Asset {
            rate: 0,
            ..good.clone()
        },
        Asset {
            channels: 0,
            ..good.clone()
        },
        Asset {
            frames: 0,
            ..good.clone()
        },
        Asset {
            frames: u64::MAX,
            ..good.clone()
        },
        Asset {
            name: "a".repeat(201).into(),
            ..good.clone()
        },
        Asset {
            path: "".into(),
            ..good.clone()
        },
    ] {
        let add = Command::AddAsset {
            temp: A,
            asset: bad,
        };
        let fault = run(&mut e, vec![add]).unwrap_err().fault;
        assert!(matches!(fault, Fault::OutOfRange { .. }), "{fault:?}");
    }
    let tiny = Command::AddPattern {
        temp: A,
        name: "Tiny".into(),
        len: Ticks(TICKS_PER_BEAT / 32 - 1),
        at: None,
    };
    assert!(run(&mut e, vec![tiny]).is_err());
}

#[test]
fn new_notes_come_back_with_their_ids() {
    let mut e = executor();
    let commands = vec![
        Command::AddChannel {
            temp: A,
            name: "Hat".into(),
            at: None,
        },
        Command::AddPattern {
            temp: B,
            name: "Beat".into(),
            len: Ticks::beats(4),
            at: None,
        },
        Command::EditNotes {
            pattern: Ref::New(B),
            channel: Ref::New(A),
            remove: vec![],
            add: vec![note(None, 500, 60), note(None, 100, 61)],
        },
    ];
    let done = run(&mut e, commands).unwrap();
    let pattern = e.project().patterns().get(done.id(B).unwrap()).unwrap();
    let notes = pattern.parts.get(done.id(A).unwrap()).unwrap().notes();
    let (late, early) = (done.notes[0], done.notes[1]);
    assert!(notes.iter().map(|n| n.id).eq([early, late]));
}

/// 노브 값은 곡에 적히고, 되돌아가고, 저장했다 열어도 같다
#[test]
fn a_plugin_knob_is_part_of_the_song() {
    let mut e = executor();
    let (kick, ..) = drop_a_kick(&mut e);
    let turn = |id, value| {
        let id_ = kick.into();
        let set = ChannelSet::Param { id, value };
        vec![Command::SetChannel { id: id_, set }]
    };
    let knobs = |e: &Executor| {
        let Source::Sample(s) = &e.project().channels().get(kick).unwrap().source else {
            panic!();
        };
        s.params.iter().collect::<Vec<_>>()
    };
    let plain = e.project().to_json().unwrap();
    run(&mut e, turn(2, -7.25)).unwrap();
    run(&mut e, turn(1, 3.0)).unwrap();
    run(&mut e, turn(2, 1.5)).unwrap();
    assert_eq!(knobs(&e), [(1, 3.0), (2, 1.5)]);
    let json = e.project().to_json().unwrap();
    assert!(Project::from_json(&json).unwrap() == *e.project());

    for broken in [f64::NAN, f64::INFINITY] {
        let fault = run(&mut e, turn(1, broken)).unwrap_err().fault;
        assert!(matches!(fault, Fault::OutOfRange { what: "param", .. }));
    }
    for _ in 0..3 {
        e.undo(user()).unwrap();
    }
    assert!(knobs(&e).is_empty());
    assert_eq!(e.project().to_json().unwrap(), plain);
}

#[test]
fn an_empty_channel_has_no_knobs() {
    let mut e = executor();
    let add = Command::AddChannel {
        temp: A,
        name: "Empty".into(),
        at: None,
    };
    let set = ChannelSet::Param { id: 1, value: 0.0 };
    let turn = Command::SetChannel {
        id: Ref::New(A),
        set,
    };
    let fault = run(&mut e, vec![add, turn]).unwrap_err().fault;
    assert_eq!(fault, Fault::NoSample);
}
