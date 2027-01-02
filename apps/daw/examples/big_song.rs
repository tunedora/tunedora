//! 큰 곡에서 블록 하나와 편집 하나가 얼마나 걸리는지 잰다. 장치는 쓰지 않는다.
//! `cargo run --release -p tunedora --example big_song`

use std::sync::Arc;
use std::time::Instant;
use tunedora_base::hist::Histogram;
use tunedora_base::{Flicks, Qpc, Sample, Ticks};
use tunedora_command::{
    ChannelSet, Command, Executor, NewNote, NewSource, Ref, TempId, Transaction, UserToken,
};
use tunedora_engine::{BlockTime, Conductor, MeterBoard, Playback, SamplePlayer, TransportCmd};
use tunedora_model::{Asset, AssetId, Project};

const CHANNELS: u32 = 60;
const INSERTS: u32 = 28;
const PATTERNS: u32 = 50;
const NOTES: u64 = 2000;
const CLIPS: u32 = 1600;
const BARS: u64 = 120;

fn main() {
    let user = UserToken::issue().expect("처음이다");
    let t = TempId;
    let name = || String::from("x");
    let mut all = vec![Command::AddAsset {
        temp: t(0),
        asset: Asset {
            name: "s".into(),
            path: "s".into(),
            hash: [0; 32],
            frames: 24_000,
            rate: 48_000,
            channels: 2,
            extra: Default::default(),
        },
    }];
    for n in 0..INSERTS {
        let temp = t(100 + n);
        all.push(Command::AddInsert {
            temp,
            name: name(),
            at: None,
        });
    }
    for n in 0..CHANNELS {
        let (temp, id) = (t(200 + n), Ref::New(t(200 + n)));
        all.push(Command::AddChannel {
            temp,
            name: name(),
            at: None,
        });
        let set = ChannelSet::Sample(Ref::New(t(0)));
        all.push(Command::SetChannel { id, set });
        let set = ChannelSet::Out(Some(Ref::New(t(100 + n % INSERTS))));
        all.push(Command::SetChannel { id, set });
        let temp = t(300 + n);
        all.push(Command::AddLane {
            temp,
            name: name(),
            at: None,
        });
    }
    for n in 0..PATTERNS {
        let (temp, len) = (t(400 + n), Ticks::beats(16));
        all.push(Command::AddPattern {
            temp,
            name: name(),
            len,
            at: None,
        });
        all.push(Command::EditNotes {
            pattern: Ref::New(temp),
            channel: Ref::New(t(200 + n % CHANNELS)),
            remove: vec![],
            add: (0..NOTES)
                .map(|k| NewNote {
                    id: None,
                    at: Ticks(k * 16 * 40_320 / NOTES),
                    len: Ticks(5000),
                    key: 60,
                    vel: 0.01,
                    muted: false,
                })
                .collect(),
        });
    }
    for n in 0..CLIPS {
        let at = Ticks::beats(u64::from(n) * 7919 % (BARS * 4));
        let source = if n % 3 == 0 {
            NewSource::Pattern {
                pattern: Ref::New(t(400 + n % PATTERNS)),
                from: Ticks(0),
                len: Ticks::beats(4),
            }
        } else {
            NewSource::Audio {
                channel: Ref::New(t(200 + n % CHANNELS)),
                from: Flicks::ZERO,
                to: None,
                gain: 0.01,
            }
        };
        let (temp, lane) = (t(1000 + n), Ref::New(t(300 + n % CHANNELS)));
        all.push(Command::AddClip {
            temp,
            lane,
            at,
            source,
        });
    }
    let mut executor = Executor::new(Project::new());
    let transaction = |commands| Transaction {
        label: String::new(),
        commands,
    };
    let done = executor
        .commit(&user, transaction(all))
        .expect("바른 명령이다");

    let meters = Arc::new(MeterBoard::default());
    let make = |_: &_, sound: Option<&Arc<Sample>>, rate| {
        let sound = Arc::clone(sound?);
        Some(Box::new(SamplePlayer::new(sound, Playback::OneShot, 60, rate)) as _)
    };
    let project = executor.project().clone();
    let (mut conductor, mut core) = Conductor::new(
        project,
        48_000,
        Box::new([]),
        meters.clone(),
        Box::new(make),
    );
    let sound = Sample {
        rate: 48_000,
        frames: (0..24_000).map(|n| [(n as f32 * 0.03).sin(); 2]).collect(),
    };
    conductor.add_sound(done.id::<AssetId>(t(0)).expect("만들었다"), Arc::new(sound));
    conductor.transport(TransportCmd::Play);

    let (mut plain, mut swap, mut build) = (
        Histogram::default(),
        Histogram::default(),
        Histogram::default(),
    );
    let mut out = vec![0.0f32; 960];
    let (mut tempo, blocks) = (120.0, BARS * 4 * 50);
    for n in 0..blocks {
        // 열 블록에 한 번 곡 전체의 시각이 바뀌는 편집을 한다
        let edited = n % 10 == 0;
        if edited {
            tempo = if tempo == 120.0 { 121.0 } else { 120.0 };
            let edit = transaction(vec![Command::SetTempo(tempo)]);
            executor.commit(&user, edit).expect("바른 명령이다");
            conductor.follow(executor.project());
            let began = Instant::now();
            conductor.tick();
            build.add(began.elapsed());
        }
        let began = Instant::now();
        let time = BlockTime {
            start: Qpc(0),
            heard: None,
        };
        core.fill(&mut out, 2, time);
        let took = began.elapsed();
        if edited { &mut swap } else { &mut plain }.add(took);
    }
    let us = |h: &Histogram, q| h.quantile(q).as_secs_f64() * 1e6;
    for (what, h) in [
        ("블록(480샘플)", &plain),
        ("묶음을 꽂는 블록", &swap),
        ("묶음 만들기(메인)", &build),
    ] {
        println!(
            "{what}: p50 {:.0}µs, p99 {:.0}µs, 최대 {:.0}µs",
            us(h, 0.5),
            us(h, 0.99),
            h.max().as_secs_f64() * 1e6
        );
    }
    println!("버린 노트 {}", meters.dropped());
}
