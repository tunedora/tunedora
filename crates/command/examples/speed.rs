//! 큰 곡에서 편집 한 번이 얼마나 걸리는지 잰다. `cargo run --release -p tunedora-command --example speed`

use std::time::{Duration, Instant};
use tunedora_base::Ticks;
use tunedora_command::{Command, Executor, NewNote, Ref, TempId, Transaction, UserToken};
use tunedora_model::{ChannelId, Cost, NoteRef, PatternId, Project};

const NOTES: u64 = 100_000;

fn main() {
    let user = UserToken::issue().expect("처음이다");
    let mut e = Executor::new(Project::new());
    let (pattern, channel) = (TempId(0), TempId(1));
    let note = |id, at| NewNote {
        id,
        at: Ticks(at),
        len: Ticks(500),
        key: (at % 128) as u8,
        vel: 0.7,
        muted: false,
    };
    let commands = vec![
        Command::AddPattern {
            temp: pattern,
            name: "Long".into(),
            len: Ticks::beats(4000),
            at: None,
        },
        Command::AddChannel {
            temp: channel,
            name: "Piano".into(),
            at: None,
        },
        Command::EditNotes {
            pattern: Ref::New(pattern),
            channel: Ref::New(channel),
            remove: vec![],
            add: (0..NOTES).map(|n| note(None, n * 1000)).collect(),
        },
    ];
    let label = String::new;
    let began = Instant::now();
    let done = e.commit(
        &user,
        Transaction {
            label: label(),
            commands,
        },
    );
    let done = done.expect("바른 명령이다");
    println!("노트 {NOTES}개 넣기 {:?}", began.elapsed());
    let (p, c): (PatternId, ChannelId) = (
        done.id(pattern).expect("만들었다"),
        done.id(channel).expect("만들었다"),
    );

    for count in [1usize, 100, 10_000, 100_000] {
        let mut took: Vec<(Duration, Duration, usize)> = vec![];
        for round in 0..30u64 {
            let part = e.project().patterns().get(p).and_then(|p| p.parts.get(c));
            let all: Vec<NoteRef> = part
                .iter()
                .flat_map(|p| p.notes().iter())
                .map(|n| n.place())
                .collect();
            let skip = (round as usize * 7919) % (all.len() - count + 1);
            let remove = all[skip..skip + count].to_vec();
            let add = remove
                .iter()
                .map(|r| note(Some(r.id), r.at.0 + 333))
                .collect();
            let edit = Command::EditNotes {
                pattern: p.into(),
                channel: c.into(),
                remove,
                add,
            };
            let before = e.project().clone();
            let t = Transaction {
                label: label(),
                commands: vec![edit],
            };
            let began = Instant::now();
            e.commit(&user, t).expect("바른 명령이다");
            let commit = began.elapsed();
            let held = before.beyond(Some(e.project()));
            let began = Instant::now();
            e.undo(&user);
            took.push((commit, began.elapsed(), held));
        }
        took.sort_unstable();
        let (mid, worst) = (took[took.len() / 2], took[took.len() - 1]);
        println!(
            "{count}개 옮기기: 보통 {:?}, 가장 길 때 {:?}, undo {:?}, undo가 붙잡는 메모리 {}KB",
            mid.0,
            worst.0,
            mid.1,
            mid.2 / 1024
        );
    }

    let began = Instant::now();
    let json = e.project().to_json().expect("적을 수 있다");
    let wrote = began.elapsed();
    let began = Instant::now();
    let back = Project::from_json(&json).expect("읽을 수 있다");
    let read = began.elapsed();
    assert!(back == *e.project());
    println!(
        "적기 {wrote:?}, 읽고 검사하기 {read:?}, {}KB",
        json.len() / 1024
    );
}
