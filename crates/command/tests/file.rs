//! 적었다 읽으면 같은 곡인지, 모르는 것을 지키는지, 상한 파일에 죽지 않는지 본다.

mod common;

use common::{A, B, C, D, asset, executor, note, run};
use serde_json::{Value, json};
use tunedora_base::{Flicks, Ticks};
use tunedora_command::{ChannelSet, Command, Executor, InsertSet, NewSource, Ref, TempId};
use tunedora_model::{
    Broken, ChannelId, Color, FileError, Id, InsertId, LaneId, NoteRef, PatternId, Project,
};

/// 칸을 모두 쓴 작은 곡
fn song() -> Executor {
    let mut e = executor();
    let name = String::from;
    let kick = ChannelSet::Sample(Ref::New(A));
    let id = Ref::New(B);
    run(
        &mut e,
        vec![
            Command::AddAsset {
                temp: A,
                asset: asset("킥 01"),
            },
            Command::AddChannel {
                temp: B,
                name: name("Kick"),
                at: None,
            },
            Command::SetChannel { id, set: kick },
            Command::SetChannel {
                id,
                set: ChannelSet::Gain(0.1),
            },
            Command::SetChannel {
                id,
                set: ChannelSet::Pan(-0.3),
            },
            Command::SetChannel {
                id,
                set: ChannelSet::Color(Some(Color([255, 128, 1]))),
            },
            Command::AddPattern {
                temp: C,
                name: name("Beat"),
                len: Ticks::beats(4),
                at: None,
            },
            Command::EditNotes {
                pattern: Ref::New(C),
                channel: id,
                remove: vec![],
                add: (0..4).map(|n| note(None, n * 40_320, 36)).collect(),
            },
            Command::AddLane {
                temp: D,
                name: name("Drums"),
                at: None,
            },
            Command::AddClip {
                temp: TempId(5),
                lane: Ref::New(D),
                at: Ticks(0),
                source: NewSource::Pattern {
                    pattern: Ref::New(C),
                    from: Ticks(0),
                    len: Ticks::beats(16),
                },
            },
            Command::AddClip {
                temp: TempId(6),
                lane: Ref::New(D),
                at: Ticks::beats(16),
                source: NewSource::Audio {
                    channel: id,
                    from: Flicks::from_frames(100, 44_100),
                    to: Some(Flicks::from_frames(9000, 44_100)),
                    gain: 0.7,
                },
            },
            Command::AddInsert {
                temp: TempId(7),
                name: name("Bus"),
                at: Some(0),
            },
            Command::SetInsert {
                id: Ref::New(TempId(7)),
                set: InsertSet::Muted(true),
            },
            Command::SetTempo(127.534),
        ],
    )
    .unwrap();
    e
}

fn value(p: &Project) -> Value {
    serde_json::from_slice(&p.to_json().unwrap()).unwrap()
}

fn read(v: &Value) -> Result<Project, FileError> {
    Project::from_json(&serde_json::to_vec(v).unwrap())
}

#[test]
fn what_is_written_is_what_is_read() {
    let e = song();
    let back = read(&value(e.project())).unwrap();
    assert!(back == *e.project());
    // 이어서 만든 것이 있던 번호를 다시 쓰지 않는다
    let lane = |p: Project| -> LaneId {
        let (temp, name, at) = (A, "New".into(), None);
        let add = Command::AddLane { temp, name, at };
        run(&mut Executor::new(p), vec![add])
            .unwrap()
            .id(A)
            .unwrap()
    };
    assert_eq!(lane(back), lane(e.project().clone()));
}

#[test]
fn empty_fields_are_not_written() {
    let text = String::from_utf8(Project::new().to_json().unwrap()).unwrap();
    assert_eq!(
        text,
        r#"{"format":[1,0],"next_id":2,"bpm":124.0,"signature":"4/4","master":1,"inserts":[{"id":1,"name":"Master"}]}"#
    );
}

/// 물건마다 모르는 칸을 하나씩 더한다
fn sprinkle(v: &mut Value, count: &mut u32) {
    match v {
        Value::Object(map) => {
            map.values_mut().for_each(|v| sprinkle(v, count));
            *count += 1;
            map.insert(
                "from_the_future".into(),
                json!({ "n": *count, "deep": [1.5, null] }),
            );
        }
        Value::Array(all) => all.iter_mut().for_each(|v| sprinkle(v, count)),
        _ => {}
    }
}

#[test]
fn unknown_fields_and_kinds_survive() {
    let mut v = value(song().project());
    let mut count = 0;
    sprinkle(&mut v, &mut count);
    assert!(count > 15, "{count}");
    let lane = v["lanes"][0]["id"].clone();
    let video = json!({
        "id": 500, "lane": lane, "at": 7,
        "source": { "kind": "video", "file": "a.mp4", "pattern": 3 },
    });
    v["clips"].as_array_mut().unwrap().push(video);
    let synth = json!({ "id": 501, "name": "Lead", "source": { "kind": "plugin", "x": [1] } });
    v["channels"].as_array_mut().unwrap().push(synth);
    let p = read(&v).unwrap();
    let mut again = value(&p);
    // 다음 번호는 늘어난 만큼 커진다
    again["next_id"] = v["next_id"].clone();
    assert_eq!(again, v);

    // 노트를 옮기면 함께 가고 지우면 함께 사라진다
    let mut e = Executor::new(p);
    let pattern = PatternId::new(v["patterns"][0]["id"].as_u64().unwrap());
    let channel = ChannelId::new(v["channels"][0]["id"].as_u64().unwrap());
    let refs: Vec<NoteRef> = {
        let parts = &e.project().patterns().get(pattern).unwrap().parts;
        parts
            .get(channel)
            .unwrap()
            .notes()
            .iter()
            .map(|n| n.place())
            .collect()
    };
    let edit = Command::EditNotes {
        pattern: pattern.into(),
        channel: channel.into(),
        remove: refs[..2].to_vec(),
        add: vec![note(Some(refs[0].id), 5, 40), note(None, 6, 41)],
    };
    run(&mut e, vec![edit]).unwrap();
    let after = value(e.project());
    let notes = after["patterns"][0]["parts"][0]["notes"]
        .as_array()
        .unwrap();
    let marked = |id: u64| {
        let found = notes.iter().find(|n| n["id"] == id);
        found.map(|n| n.get("from_the_future").is_some())
    };
    assert_eq!(marked(refs[0].id.get()), Some(true));
    assert_eq!(marked(refs[1].id.get()), None);
    assert_eq!(
        notes
            .iter()
            .filter(|n| n.get("from_the_future").is_none())
            .count(),
        1
    );
}

#[test]
fn a_newer_major_version_is_not_opened() {
    let mut v = value(&Project::new());
    v["format"] = json!([1, 99]);
    assert!(read(&v).is_ok());
    v["format"] = json!([2, 0]);
    v["bpm"] = json!("뜻이 바뀐 칸");
    assert_eq!(read(&v), Err(FileError::TooNew { major: 2 }));
}

#[test]
fn songs_that_make_no_sense_are_refused() {
    let good = value(song().project());
    let broken = |change: &dyn Fn(&mut Value)| {
        let mut v = good.clone();
        change(&mut v);
        match read(&v) {
            Err(FileError::Broken(b)) => b,
            other => panic!("{other:?}"),
        }
    };
    let (kind, id) = ("lane", 77);
    let got = broken(&|v| v["clips"][0]["lane"] = json!(77));
    assert_eq!(got, Broken::Missing { kind, id });
    let got = broken(&|v| v["channels"][0]["source"]["asset"] = json!(77));
    assert_eq!(got, Broken::Missing { kind: "asset", id });
    let bus = good["inserts"][0]["id"].as_u64().unwrap();
    let got = broken(&|v| v["inserts"][0]["out"] = json!(bus));
    assert_eq!(got, Broken::Cycle(InsertId(bus)));
    assert_eq!(
        broken(&|v| v["inserts"][1]["out"] = json!(bus)),
        Broken::Master
    );
    let got = broken(&|v| v["clips"][1]["id"] = v["clips"][0]["id"].clone());
    assert!(matches!(got, Broken::Twice { kind: "clip", .. }), "{got:?}");
    let got = broken(&|v| {
        let notes = &mut v["patterns"][0]["parts"][0]["notes"];
        notes[1]["id"] = notes[0]["id"].clone();
    });
    assert!(matches!(got, Broken::Twice { kind: "note", .. }), "{got:?}");
    for change in [
        &(|v: &mut Value| v["channels"][0]["gain"] = json!(1e30)) as &dyn Fn(&mut Value),
        &|v| v["bpm"] = json!(0),
        &|v| v["signature"] = json!("7/5"),
        &|v| v["assets"][0]["rate"] = json!(0),
        &|v| v["patterns"][0]["len"] = json!(1),
        &|v| v["clips"][0]["at"] = json!(u64::MAX),
        &|v| v["clips"][0]["id"] = json!(u64::MAX),
        &|v| v["patterns"][0]["parts"][0]["notes"][0]["key"] = json!(200),
    ] {
        assert!(matches!(broken(change), Broken::OutOfRange(_)));
    }
}

/// 상한 파일은 거절하거나, 열었으면 말이 되는 곡이어야 한다. 죽으면 안 된다
#[test]
fn damaged_files_never_crash() {
    let json = song().project().to_json().unwrap();
    let (mut x, mut opened) = (1u64, 0);
    let mut dice = |sides: usize| {
        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (x >> 33) as usize % sides
    };
    let junk = [
        "0",
        "-1",
        "1e999",
        "null",
        "\"",
        "[",
        "]",
        "{}",
        ",",
        "18446744073709551615",
        ":",
    ];
    for _ in 0..20_000 {
        let mut bad = json.clone();
        for _ in 0..=dice(3) {
            let (at, n) = (dice(bad.len()), dice(12));
            let end = (at + n).min(bad.len());
            match dice(3) {
                0 => drop(bad.splice(at..end, [])),
                1 => bad[at] = dice(256) as u8,
                _ => drop(bad.splice(at..end, junk[dice(junk.len())].bytes())),
            }
        }
        if let Ok(p) = Project::from_json(&bad) {
            opened += 1;
            p.check().unwrap();
            assert!(Project::from_json(&p.to_json().unwrap()).unwrap() == p);
        }
    }
    assert!(opened > 100, "{opened}");
}

#[test]
fn emptying_and_swapping_keep_what_we_do_not_know() {
    let mut v = value(song().project());
    v["patterns"][0]["parts"][0]["swing"] = json!(0.5);
    v["channels"][0]["source"]["loop"] = json!([1, 2]);
    v["format"] = json!([1, 7]);
    let mut e = Executor::new(read(&v).unwrap());
    let pattern = PatternId::new(v["patterns"][0]["id"].as_u64().unwrap());
    let channel = ChannelId::new(v["channels"][0]["id"].as_u64().unwrap());
    let all = {
        let parts = &e.project().patterns().get(pattern).unwrap().parts;
        let notes = parts.get(channel).unwrap().notes().iter();
        notes.map(|n| n.place()).collect()
    };
    let commands = vec![
        Command::EditNotes {
            pattern: pattern.into(),
            channel: channel.into(),
            remove: all,
            add: vec![],
        },
        Command::AddAsset {
            temp: A,
            asset: asset("other"),
        },
        Command::SetChannel {
            id: channel.into(),
            set: ChannelSet::Sample(Ref::New(A)),
        },
    ];
    run(&mut e, commands).unwrap();
    let after = value(e.project());
    assert_eq!(after["patterns"][0]["parts"][0]["swing"], json!(0.5));
    assert_eq!(after["channels"][0]["source"]["loop"], json!([1, 2]));
    assert_eq!(after["format"], json!([1, 7]));
}

/// 번호를 끝까지 쓴 파일을 받아도, 저장하면 다시 열리는 곡이어야 한다
#[test]
fn running_out_of_ids_is_said_out_loud() {
    const LAST: u64 = 1 << 52;
    let lane = || {
        let (temp, name, at) = (A, "L".into(), None);
        vec![Command::AddLane { temp, name, at }]
    };
    for next in [u64::MAX, LAST + 1, LAST] {
        let mut v = value(&Project::new());
        v["next_id"] = json!(next);
        let mut e = Executor::new(read(&v).unwrap());
        while run(&mut e, lane()).is_ok() {}
        assert!(read(&value(e.project())).unwrap() == *e.project());
    }
}

/// 잘게 많은 것을 담은 파일이 오래 붙잡지 않는다
#[test]
fn a_great_many_lanes_open_quickly() {
    let mut v = value(&Project::new());
    v["lanes"] = (10..200_010)
        .map(|n| json!({ "id": n, "name": "" }))
        .collect();
    let began = std::time::Instant::now();
    assert_eq!(read(&v).unwrap().lanes().len(), 200_000);
    assert!(began.elapsed().as_secs() < 5, "{:?}", began.elapsed());
}

/// 조그만 글자로 메모리를 잡아먹는 파일
#[test]
fn files_stuffed_with_junk_are_refused() {
    let stuffed = |what: &str, count: usize| {
        let junk = vec![what; count].join(",");
        let json = String::from_utf8(Project::new().to_json().unwrap()).unwrap();
        Project::from_json(
            json.replacen('{', &format!(r#"{{"junk":[{junk}],"#), 1)
                .as_bytes(),
        )
    };
    assert!(stuffed("0", 1000).is_ok());
    assert_eq!(stuffed("0", 10_000_001).unwrap_err(), FileError::TooBig);
    assert_eq!(stuffed("{}", 1_500_000).unwrap_err(), FileError::TooBig);
}
