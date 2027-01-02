//! 재생하면서 고칠 때 소리가 비거나, 두 배가 되거나, 튀지 않는지 본다. 지연이 있는 길을 섞는다.

mod common;

use common::{BEAT, Log, Rig, asset, click, samplers, song, steady};
use std::collections::HashMap;
use tunedora_base::midi::MidiMsg;
use tunedora_base::rt::{CheckedAlloc, RtScope, violations};
use tunedora_base::{Flicks, Qpc, Tempo, Ticks};
use tunedora_engine::beat::{BeatClock, Swing};
use tunedora_engine::{
    BlockTime, ControlMsg, EventKind, NodeEvent, PlayMode, Plugged, RtProcessor, TransportCmd,
};
use tunedora_model::{AssetId, ChannelId, InsertId, PatternId, Project};

#[global_allocator]
static ALLOC: CheckedAlloc = CheckedAlloc;

const RATE: u32 = 48_000;
/// 0.5를 5ms에 걸쳐 여닫을 때 한 샘플에 움직이는 크기
const SLOPE: f32 = 0.5 / 240.0;

/// 들어온 것을 그만큼 늦춰서 내는 이펙트
struct Late(Vec<[f32; 2]>, usize);

fn late(frames: usize) -> (Box<dyn RtProcessor>, u32) {
    (Box::new(Late(vec![[0.0; 2]; frames], 0)), frames as u32)
}

impl RtProcessor for Late {
    fn process(&mut self, audio: &mut [[f32; 2]], _: &[NodeEvent]) {
        for frame in audio {
            std::mem::swap(frame, &mut self.0[self.1]);
            self.1 = (self.1 + 1) % self.0.len();
        }
    }

    fn reset(&mut self) {
        self.0.fill([0.0; 2]);
    }
}

fn jump(out: &[f32]) -> f32 {
    let steps = out.windows(2).map(|w| (w[1] - w[0]).abs());
    steps.fold(0.0, f32::max)
}

/// 내내 0.5를 내는 채널 10과 소리 없는 채널 11
fn pads(inserts: &str, pad: u64, other: u64, clip: &str) -> Project {
    let rest = format!(
        r#","assets":[{},{}],"channels":[
        {{"id":10,"name":"Pad","out":{pad},"source":{{"kind":"sample","asset":5}}}},
        {{"id":11,"name":"Hat","out":{other},"source":{{"kind":"sample","asset":6}}}}],
        "lanes":[{{"id":30,"name":"Lane"}}],"clips":[{clip}]"#,
        asset(5),
        asset(6)
    );
    song(125.0, inserts, &rest)
}

const LONG: &str = r#"{"id":40,"lane":30,"at":0,"source":{"kind":"audio","channel":10,"from":0}}"#;
const A: &str = r#",{"id":2,"name":"A","out":1}"#;
const A_AND_BUS: &str = r#",{"id":2,"name":"A","out":1},{"id":3,"name":"Bus","out":1}"#;

fn rig(p: &Project) -> Rig {
    Rig::new(p, RATE, samplers())
        .with_sound(5, &steady(RATE, 4_000_000, 0.5))
        .with_sound(6, &click(RATE))
}

fn playing(mut r: Rig) -> Rig {
    r = r.ready();
    r.transport(TransportCmd::Play);
    r.run(20_000, 480);
    r
}

/// 다른 채널을 늦는 이펙트로 보내면 이 채널도 그만큼 늦어져야 한다. 한 번 5ms씩 내렸다 올리고 끝난다
#[test]
fn a_delay_that_appears_elsewhere_costs_one_short_dip() {
    for (latency, block) in [(200, 480), (1000, 480), (5000, 480), (5000, 128)] {
        let mut r = rig(&pads("", 1, 1, LONG));
        r.conductor.put_effects(InsertId(2), vec![late(latency)]);
        let mut r = playing(r);
        r.conductor.follow(&pads(A, 1, 2, LONG));
        let out = r.run(20_000, block);
        let low = out.iter().filter(|s| **s < 0.499).count();
        assert!(jump(&out) < SLOPE * 1.1 && low <= 482, "{latency}: {low}");
        assert!(!r.conductor.is_busy() && out[19_999] == 0.5);
    }
}

/// 지연이 있는 곡에서 채널을 새 버스로 묶고 되돌려도 소리는 내내 같다
#[test]
fn grouping_in_a_delayed_song_cannot_be_heard() {
    for latency in [0, 200, 1000, 5000] {
        for block in [480, 100] {
            let mut r = rig(&pads(A, 1, 2, LONG));
            if latency > 0 {
                r.conductor.put_effects(InsertId(2), vec![late(latency)]);
            }
            let mut r = playing(r);
            for p in [pads(A_AND_BUS, 3, 2, LONG), pads(A, 1, 2, LONG)] {
                r.conductor.follow(&p);
                let out = r.run(20_000, block);
                let off = out.iter().map(|s| (s - 0.5).abs()).fold(0.0, f32::max);
                assert!(off < 1e-4, "{latency} {block}: {off}");
                assert!(!r.conductor.is_busy());
            }
        }
    }
}

/// 늦는 이펙트가 든 버스를 지워도 그 안에 남은 소리까지 다 나온다
#[test]
fn removing_a_late_bus_lets_its_sound_out() {
    for latency in [200, 5000] {
        let mut r = rig(&pads(A_AND_BUS, 3, 1, LONG));
        r.conductor.put_effects(InsertId(3), vec![late(latency)]);
        let mut r = playing(r);
        r.conductor.follow(&pads(A, 1, 1, LONG));
        let out = r.run(30_000, 480);
        let high = out.iter().fold(0.0f32, |a, s| a.max(*s));
        let low = out.iter().filter(|s| **s < 0.499).count();
        // 지연이 없어질 때 한 번만 내렸다 올린다
        assert!(high < 0.5001 && low <= 482, "{latency}: {high} {low}");
        assert!(jump(&out) < SLOPE * 1.1 && out[29_999] == 0.5);
    }
}

/// 늦는 버스가 줄줄이 있을 때 길을 바꿔도 소리는 비거나 커지지 않는다. 전체 지연이 바뀔 때마다
/// 5ms씩 내렸다 올리기만 한다
#[test]
fn late_buses_in_a_row_hand_over_without_holes() {
    let buses = |ways: &[(u64, u64)]| {
        let one = |(id, out): &(u64, u64)| format!(r#",{{"id":{id},"name":"B","out":{out}}}"#);
        ways.iter().map(one).collect::<String>()
    };
    // 앞의 모양에서 뒤의 모양으로. 인서트마다의 길과 채널이 가는 곳이다
    type Shape<'a> = (&'a [(u64, u64)], u64);
    let moves: [(Shape, Shape); 6] = [
        ((&[(2, 1), (3, 2)], 3), (&[(2, 1), (3, 1)], 3)),
        ((&[(2, 1), (3, 1)], 3), (&[(2, 1), (3, 2)], 3)),
        ((&[(2, 1), (3, 2)], 3), (&[], 1)), // 둘을 한꺼번에 지운다
        ((&[], 1), (&[(2, 1), (3, 2)], 3)),
        ((&[(4, 1)], 4), (&[(4, 1), (3, 1)], 3)), // 막 만든 늦는 버스로 옮긴다
        ((&[(3, 1), (4, 1)], 3), (&[(4, 1)], 4)),
    ];
    for (two, three) in [(3000, 700), (700, 5000), (5000, 3000)] {
        for (from, to) in moves {
            let mut r = rig(&pads(&buses(from.0), from.1, 1, LONG));
            for (id, latency) in [(2, two), (3, three)] {
                r.conductor.put_effects(InsertId(id), vec![late(latency)]);
            }
            let mut r = playing(r);
            r.conductor.follow(&pads(&buses(to.0), to.1, 1, LONG));
            let out = r.run(60_000, 480);
            let high = out.iter().fold(0.0f32, |a, s| a.max(*s));
            let low = out.iter().filter(|s| **s < 0.499).count();
            let what = format!("{two} {three} {from:?} {to:?}");
            assert!(high < 0.5001 && low <= 482 * 2, "{what}: {high} {low}");
            assert!(jump(&out) < SLOPE * 1.1 && out[59_999] == 0.5, "{what}");
            assert!(!r.conductor.is_busy(), "{what}");
        }
    }
}

/// 늦는 버스들 사이를 쉬지 않고 옮겨 다녀도, 두 번 들리거나 튀지 않고 끝나면 제 소리로 돌아온다
#[test]
fn wandering_between_late_buses_never_doubles_the_sound() {
    let bus = |id, out| format!(r#",{{"id":{id},"name":"B","out":{out}}}"#);
    let shapes = [
        (String::new(), 1),
        (bus(2, 1), 2),
        (bus(2, 1), 1),
        (bus(2, 1) + &bus(3, 1), 3),
        (bus(2, 1) + &bus(3, 2), 3),
        (bus(2, 3) + &bus(3, 1), 2),
        (bus(3, 4) + &bus(4, 1), 3),
        (bus(4, 1), 4),
    ];
    let (mut high, mut step) = (0.0f32, 0.0f32);
    for seed in 1..=60 {
        let mut d = Dice(seed * 7919);
        let block = [64, 480, 200][seed as usize % 3];
        let mut r = rig(&pads("", 1, 1, LONG));
        for id in 2..=4 {
            let latency = [0, 50, 700, 3000][d.roll(4) as usize];
            if latency > 0 {
                r.conductor.put_effects(InsertId(id), vec![late(latency)]);
            }
        }
        let mut r = playing(r);
        let mut out = vec![0.5];
        for _ in 0..40 {
            let (ways, pad) = &shapes[d.roll(shapes.len() as u64) as usize];
            r.conductor.follow(&pads(ways, *pad, 1, LONG));
            out.extend(r.run(block * (1 + d.roll(20)) as usize, block));
        }
        out.extend(r.run(60_000, block));
        assert_eq!(out.last(), Some(&0.5), "{seed}");
        assert!(!r.conductor.is_busy(), "{seed}");
        high = out.iter().fold(high, |a, s| a.max(*s));
        step = step.max(jump(&out));
    }
    // 고리가 생겨 먼저 닫아야 하면 줄줄이 선 문 셋이 함께 닫힌다. 그래도 튀지는 않는다
    assert!(high < 0.5001 && step < SLOPE * 3.1, "{high} {step}");
}

/// 지연이 바뀌는 5ms 사이에 더 크게 바뀌어도, 줄이 찰 때까지 비어 있지 않는다
#[test]
fn two_growing_delays_close_together_do_not_mute() {
    let shape = |ways: &str| pads(ways, 1, if ways.is_empty() { 1 } else { 2 }, LONG);
    let more = r#",{"id":2,"name":"A","out":3},{"id":3,"name":"B","out":1}"#;
    for gap in [100, 200, 300, 400, 500] {
        let mut r = rig(&shape(""));
        r.conductor.put_effects(InsertId(2), vec![late(200)]);
        r.conductor.put_effects(InsertId(3), vec![late(9000)]);
        let mut r = playing(r);
        let mut out = vec![];
        for p in [shape(A), shape(more)] {
            r.conductor.follow(&p);
            out.extend(r.run(gap, 20));
        }
        out.extend(r.run(30_000, 480));
        let low = out.iter().filter(|s| **s < 0.499).count();
        assert!(low <= 482 * 2 && jump(&out) < SLOPE * 1.1, "{gap}: {low}");
    }
}

/// 되풀이하는 구간의 끝에서 빠르기를 바꿔도 되풀이를 빠져나가지 않는다
#[test]
fn a_loop_holds_while_the_tempo_moves() {
    let p = |bpm| song(bpm, "", "");
    let songs: Vec<Project> = (0..23).map(|n| p(300.0 + f64::from(n) * 7.3)).collect();
    let mut r = Rig::new(&songs[0], 44_100, samplers()).ready();
    let end = Ticks(BEAT / 4 + 7);
    r.transport(TransportCmd::Loop(Some((Ticks(0), end))));
    r.transport(TransportCmd::Play);
    for n in 0..40_000 {
        r.conductor.follow(&songs[n % songs.len()]);
        r.run(101, 101);
        assert!(r.meters.position() <= end, "{n}");
    }
}

/// 아주 짧은 곳을 되풀이하고 있어도 고친 것은 나간다
#[test]
fn edits_get_through_a_very_short_loop() {
    let shape =
        |a, b| format!(r#",{{"id":2,"name":"A","out":{a}}},{{"id":3,"name":"B","out":{b}}}"#);
    for (length, block) in [(480, 480), (240, 480), (1024, 1024), (1, 128)] {
        for phase in 0..8 {
            let mut r = rig(&pads(&shape(1, 2), 3, 1, LONG)).ready();
            // 125 BPM에서 7틱이 네 샘플이다
            let at = |samples: u64| Ticks(samples * 7 / 4);
            let from = 4800 + phase * block as u64 / 8;
            let around = (at(from), at(from + length).max(Ticks(at(from).0 + 1)));
            r.transport(TransportCmd::Loop(Some(around)));
            r.transport(TransportCmd::Play);
            r.run(9600, block);
            r.conductor.follow(&pads(&shape(3, 1), 2, 1, LONG));
            r.run(24_000, block);
            assert!(!r.conductor.is_busy(), "{length} {block} {phase}");
        }
    }
}

/// 놓은 소리의 끝을 재생 자리 바로 뒤로 당긴다
#[test]
fn trimming_just_behind_the_playhead_does_not_click() {
    let clip = |to: u64| {
        let to = Flicks::from_frames(to, RATE).0;
        format!(
            r#"{{"id":40,"lane":30,"at":0,"source":{{"kind":"audio","channel":10,"from":0,"to":{to}}}}}"#
        )
    };
    for left in [200, 64, 30, 10, 1] {
        let mut r = rig(&pads("", 1, 1, &clip(1_000_000))).ready();
        r.transport(TransportCmd::Play);
        let mut out = r.run(4800, 480);
        r.conductor.follow(&pads("", 1, 1, &clip(4800 + left)));
        out.extend(r.run(4800, 480));
        // 놓은 소리의 끝은 64샘플에 걸쳐 줄인다
        assert!(jump(&out[1..]) < 0.5 / 63.0, "{left}: {}", jump(&out[1..]));
        assert_eq!(out[9599], 0.0);
    }
}

fn with_gain(gain: &str) -> Project {
    let json = String::from_utf8(pads("", 1, 1, LONG).to_json().unwrap()).unwrap();
    let json = json.replace(r#""name":"Pad""#, &format!(r#""name":"Pad"{gain}"#));
    Project::from_json(json.as_bytes()).unwrap()
}

/// 채널이 막 생긴 때에 끈 음량도 남는다
#[test]
fn a_drag_on_a_brand_new_channel_is_not_lost() {
    let mut r = rig(&with_gain(""));
    r.conductor.tick(); // 첫 묶음을 보냈다. 오디오는 아직이다
    r.conductor.drag_channel(ChannelId(10), 0.5, 0.0, false);
    r.settle();
    r.transport(TransportCmd::Play);
    assert_eq!(r.run(4800, 480)[4799], 0.25);
    r.conductor.follow(&with_gain(r#","gain":0.5"#));
    assert_eq!(r.run(4800, 480)[4799], 0.25);
}

/// 끄는 동안 다른 까닭으로 묶음이 나가도 손을 따라간다
#[test]
fn a_drag_holds_while_other_things_change() {
    let mut r = playing(rig(&with_gain("")));
    r.conductor.drag_channel(ChannelId(10), 0.2, 0.0, false);
    assert!((r.run(4800, 480)[4799] - 0.1).abs() < 1e-6);
    r.conductor
        .add_sound(AssetId(6), std::sync::Arc::new(click(RATE)));
    let out = r.run(4800, 480);
    assert!(out.iter().all(|s| (s - 0.1).abs() < 1e-6));
}

/// 음량과 팬은 두 쪽에 따로 걸린다
#[test]
fn both_sides_follow_the_knobs() {
    for (knobs, want) in [
        (r#","gain":0.5"#, [0.25, 0.25]),
        (r#","pan":1.0"#, [0.0, 0.5]),
        (r#","pan":-1.0"#, [0.5, 0.0]),
    ] {
        let mut r = playing(rig(&with_gain("")));
        r.conductor.follow(&with_gain(knobs));
        r.run(4800, 480);
        let mut out = [0.0; 128];
        let time = BlockTime {
            start: r.now,
            heard: None,
        };
        r.core.fill(&mut out, 2, time);
        assert_eq!(out[126..], want, "{knobs}");
    }
}

/// 칸보다 채널이 많아도 마스터에서 소리가 나고, 곡을 고쳐도 죽지 않는다
#[test]
fn more_channels_than_slots_still_play() {
    let channels: Vec<String> = (0..4200)
        .rev()
        .map(|n| {
            let source = r#"{"kind":"sample","asset":5}"#;
            format!(
                r#"{{"id":{},"name":"c","out":1,"source":{source}}}"#,
                100 + n
            )
        })
        .collect();
    let p = |bpm| {
        song(
            bpm,
            "",
            &format!(
                r#","assets":[{}],"channels":[{}],"lanes":[{{"id":30,"name":"a"}}],
        "clips":[{{"id":40,"lane":30,"at":0,
        "source":{{"kind":"audio","channel":2000,"from":0}}}}]"#,
                asset(5),
                channels.join(",")
            ),
        )
    };
    let mut r = Rig::new(&p(120.0), RATE, Box::new(|_, _, _| None));
    r = r.with_sound(5, &steady(RATE, 1_000_000, 0.5)).ready();
    r.transport(TransportCmd::Play);
    assert_eq!(r.run(4800, 480)[4799], 0.5);
    r.conductor.follow(&p(121.0));
    assert_eq!(r.run(4800, 480)[4799], 0.5);
}

/// 악기가 소리를 쥐고 있지 않아도, 오디오를 멈춘 뒤에 지휘자를 버리면 해제는 메인에서 한다
#[test]
fn deleted_sounds_are_freed_by_main() {
    let mut r = Rig::new(&pads("", 1, 1, LONG), RATE, Box::new(|_, _, _| None));
    r = r.with_sound(5, &steady(RATE, 48_000, 0.5)).ready();
    r.transport(TransportCmd::Play);
    r.run(4800, 128);
    r.conductor.follow(&pads("", 1, 1, ""));
    let before = violations();
    for _ in 0..10 {
        r.conductor.tick();
        let (mut out, heard) = ([0.0; 256], None);
        let _rt = RtScope::enter();
        r.core.fill(
            &mut out,
            2,
            BlockTime {
                start: r.now,
                heard,
            },
        );
    }
    assert_eq!(violations(), before);
}

/// 장치를 바꿔 엔진을 새로 만들어도 곡의 같은 자리에서 이어진다
#[test]
fn a_new_engine_goes_on_from_the_same_place() {
    let p = pads("", 1, 1, LONG);
    let mut old = rig(&p).ready();
    old.transport(TransportCmd::Loop(Some((Ticks(0), Ticks(90 * BEAT)))));
    old.transport(TransportCmd::Seek(Ticks(3 * BEAT)));
    old.transport(TransportCmd::Play);
    old.run(480_000, 480);
    let place = old.meters.position();
    assert!(place > Ticks(23 * BEAT));

    for play in [true, false] {
        if !play {
            old.transport(TransportCmd::Stop);
            old.block(480);
        }
        let mut new = Rig::new(&p, 44_100, samplers());
        new.core.resume(&old.core);
        new = new.ready();
        let (now, want) = (
            new.meters.position().0,
            if play { place.0 } else { 3 * BEAT },
        );
        assert!(now.abs_diff(want) < BEAT / 10, "{now} {want}");
        assert_eq!(new.meters.playing(), play);
    }
}

/// 빠르기를 계속 바꿔도 노트는 한 번씩만 울린다
#[test]
fn notes_do_not_repeat_when_the_tempo_moves() {
    let notes = [0, 1, 2, 3].map(|n| {
        let at = n * BEAT / 4;
        format!(
            r#"{{"id":{},"at":{at},"len":5000,"key":60,"vel":1.0}}"#,
            n + 1
        )
    });
    let p = |bpm: f64| {
        song(
            bpm,
            "",
            &format!(
                r#","channels":[{{"id":10,"name":"c","out":1}}],
        "patterns":[{{"id":20,"name":"p","len":{BEAT},"parts":[{{"id":10,"notes":[{}]}}]}}],
        "lanes":[{{"id":30,"name":"a"}}],"clips":[{{"id":40,"lane":30,"at":0,
        "source":{{"kind":"pattern","pattern":20,"from":0,"len":{}}}}}]"#,
                notes.join(","),
                BEAT * 100_000
            ),
        )
    };
    let songs: Vec<Project> = (0..17).map(|n| p(120.0 + f64::from(n) * 0.37)).collect();
    let log = Log::default();
    let mut r = Rig::new(&songs[0], RATE, log.instruments()).ready();
    let before = log.now();
    r.transport(TransportCmd::Play);
    for n in 0..40_000 {
        r.conductor.follow(&songs[n % songs.len()]);
        r.run(480, 480);
    }
    let all = log.played(before);
    assert!(all.len() > 3000);
    let close = all.windows(2).find(|w| w[1].0 - w[0].0 < 3000);
    assert_eq!(close, None);
}

/// 틀고 있던 패턴을 짧게 줄이면 짧아진 대로 되풀이한다
#[test]
fn a_shortened_pattern_loops_at_its_new_length() {
    let p = |len: u64| {
        let notes = format!(r#"{{"id":1,"at":0,"len":{BEAT},"key":60,"vel":1.0}}"#);
        song(
            120.0,
            "",
            &format!(
                r#","channels":[{{"id":10,"name":"c","out":1}}],
        "patterns":[{{"id":20,"name":"p","len":{len},"parts":[{{"id":10,"notes":[{notes}]}}]}}]"#
            ),
        )
    };
    let mut r = Rig::new(&p(BEAT * 4), RATE, Log::default().instruments()).ready();
    r.transport(TransportCmd::Mode(PlayMode::Pattern(PatternId(20))));
    r.transport(TransportCmd::Play);
    r.run(24_000 * 2 + 4800, 480);
    r.conductor.follow(&p(BEAT));
    r.run(24_000 * 20, 480);
    assert!(r.meters.position() < Ticks(BEAT) && r.meters.notes() <= 1);
}

/// 스윙이 패턴 끝으로 민 노트도 되풀이할 때마다 울린다
#[test]
fn notes_pushed_to_the_end_still_sound_when_looping() {
    for n in 0..100 {
        let bpm = 100.0 + f64::from(n) * 0.61;
        let p = song(
            bpm,
            "",
            r#","swing":1.0,"channels":[{"id":10,"name":"c","out":1}],
        "patterns":[{"id":20,"name":"p","len":12600,"parts":[{"id":10,"notes":[
        {"id":1,"at":10080,"len":500,"key":60,"vel":1.0}]}]}]"#,
        );
        let log = Log::default();
        let mut r = Rig::new(&p, RATE, log.instruments()).ready();
        let before = log.now();
        r.transport(TransportCmd::Mode(PlayMode::Pattern(PatternId(20))));
        r.transport(TransportCmd::Play);
        let clock = BeatClock {
            rate: RATE,
            tempo: p.tempo(),
        };
        r.run(clock.sample_at(12600) as usize * 10, 480);
        assert!(log.played(before).len() >= 9, "{bpm}");
    }
}

/// 자리가 꽉 찬 악기를 건반으로 쳐도 켠 것은 모두 꺼진다
#[test]
fn a_crowded_instrument_still_gets_every_release() {
    let notes: Vec<String> = (0..300)
        .map(|n| {
            format!(
                r#"{{"id":{},"at":700,"len":50000,"key":{},"vel":1.0}}"#,
                n + 1,
                n % 128
            )
        })
        .collect();
    let p = song(
        120.0,
        "",
        &format!(
            r#","channels":[{{"id":10,"name":"c","out":1}}],"patterns":[{{"id":20,"name":"p",
        "len":{},"parts":[{{"id":10,"notes":[{}]}}]}}]"#,
            BEAT * 4,
            notes.join(",")
        ),
    );
    let log = Log::default();
    let mut r = Rig::new(&p, RATE, log.instruments()).ready();
    r.send(ControlMsg::Keys(Some(ChannelId(10))));
    r.block(480);
    r.transport(TransportCmd::Mode(PlayMode::Pattern(PatternId(20))));
    r.transport(TransportCmd::Play);
    for status in [0x90, 0x80] {
        for k in 0..20u8 {
            let at = Qpc(r.now.0 - 10_000_000 + 1000 * i64::from(k));
            let bytes = [status, 60 + k, 100];
            r.keys.push(MidiMsg { at, bytes }).unwrap();
        }
        r.block(480);
    }
    r.transport(TransportCmd::Stop);
    r.run(4800, 480);
    assert_eq!(pairs(&log), HashMap::new());
}

/// 켰는데 끄지 않은 것. 켜지 않은 것을 끄면 안 된다
fn pairs(log: &Log) -> HashMap<u32, u8> {
    let mut on = HashMap::new();
    for (_, _, e) in log.entries() {
        match e.kind {
            EventKind::On { key, .. } => drop(on.insert(e.id, key)),
            EventKind::Off { key } => assert_eq!(on.remove(&e.id), Some(key), "{e:?}"),
            EventKind::Param(_) => {}
        }
    }
    on
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        let next = self.0.wrapping_mul(6_364_136_223_846_793_005);
        self.0 = next.wrapping_add(1);
        (self.0 >> 33) % sides
    }
}

#[derive(Clone)]
struct N {
    id: u64,
    at: u64,
    len: u64,
    key: u8,
}

struct C {
    at: u64,
    pattern: usize,
    from: u64,
    len: u64,
    muted: bool,
}

/// 손으로 세기 쉬운 곡. 건반이 노트마다 달라서 어느 것이 울리는지 바로 안다
struct Sheet {
    bpm: f64,
    swing: f64,
    patterns: [(u64, Vec<N>); 2],
    clips: Vec<C>,
}

impl Sheet {
    fn project(&self) -> Project {
        let patterns = self.patterns.iter().enumerate().map(|(n, (len, notes))| {
            let notes = notes.iter().map(|n| {
                let N { id, at, len, key } = n;
                format!(r#"{{"id":{id},"at":{at},"len":{len},"key":{key},"vel":0.5}}"#)
            });
            let notes = notes.collect::<Vec<_>>().join(",");
            let parts = format!(r#"[{{"id":10,"notes":[{notes}]}}]"#);
            format!(
                r#"{{"id":{},"name":"p","len":{len},"parts":{parts}}}"#,
                20 + n
            )
        });
        let clips = self.clips.iter().enumerate().map(|(n, c)| {
            let (pattern, from, len) = (20 + c.pattern, c.from, c.len);
            let source =
                format!(r#"{{"kind":"pattern","pattern":{pattern},"from":{from},"len":{len}}}"#);
            let (id, at, muted) = (40 + n, c.at, c.muted);
            format!(r#"{{"id":{id},"lane":30,"at":{at},"muted":{muted},"source":{source}}}"#)
        });
        let (patterns, clips) = (patterns.collect::<Vec<_>>(), clips.collect::<Vec<_>>());
        let rest = format!(
            r#","swing":{},"channels":[{{"id":10,"name":"c","out":1}}],"patterns":[{}],
            "lanes":[{{"id":30,"name":"a"}}],"clips":[{}]"#,
            self.swing,
            patterns.join(","),
            clips.join(",")
        );
        song(self.bpm, "", &rest)
    }

    /// 켜는 샘플, 끄는 샘플, 건반. 되풀이를 하나씩 펼쳐서 센다
    fn written(&self, clock: BeatClock) -> Vec<(u64, u64, u8)> {
        let (mut all, swing) = (vec![], Swing::new(self.swing as f32));
        for c in self.clips.iter().filter(|c| !c.muted) {
            let (length, notes) = &self.patterns[c.pattern];
            for n in notes.iter().filter(|n| n.at < *length) {
                for round in c.from / length..=(c.from + c.len) / length {
                    let base = round * length;
                    let on = base + swing.play(n.at).min(length - clock.ticks_in_sample());
                    let off = (base + swing.play(n.at + n.len)).max(on);
                    if (c.from..c.from + c.len).contains(&on) {
                        let at = |t: u64| clock.sample_at(t - c.from + c.at);
                        let ends = at(off.min(c.from + c.len)).max(at(on) + 1);
                        all.push((at(on), ends, n.key));
                    }
                }
            }
        }
        all
    }
}

/// 아무 편집이나 하는 동안, 울리고 있는 것은 모두 지금의 곡에 그 자리에 적혀 있는 것이다
#[test]
fn whatever_sounds_is_in_the_song() {
    let (mut edits, mut looked) = (0, 0);
    for seed in 1..=60u64 {
        let mut d = Dice(seed * 7717);
        let (mut next, mut s) = (
            0,
            Sheet {
                bpm: 120.0,
                swing: 0.0,
                patterns: [(BEAT * 2, vec![]), (BEAT, vec![])],
                clips: vec![],
            },
        );
        let mut note = |d: &mut Dice| {
            next += 1;
            N {
                id: next,
                at: d.roll(BEAT * 2),
                len: 1 + d.roll(BEAT * 2),
                key: (next % 128) as u8,
            }
        };
        for n in 0..12 {
            s.patterns[n % 2].1.push(note(&mut d));
        }
        for n in 0..3 {
            s.clips.push(C {
                at: d.roll(BEAT * 2),
                pattern: n % 2,
                from: d.roll(BEAT),
                len: BEAT * 2 + d.roll(BEAT * 20),
                muted: false,
            });
        }
        let log = Log::default();
        let mut r = Rig::new(&s.project(), RATE, log.instruments()).ready();
        r.transport(TransportCmd::Play);
        let block = [480, 64, 333, 1024][(seed % 4) as usize];
        for _ in 0..250 {
            if d.roll(4) == 0 {
                edits += 1;
                let notes = &mut s.patterns[d.roll(2) as usize];
                let n = d.roll(notes.1.len() as u64) as usize;
                let clip = &mut s.clips[d.roll(3) as usize];
                match d.roll(12) {
                    0 | 1 if notes.1.len() > 1 => drop(notes.1.remove(n)),
                    0..=3 => notes.1.push(note(&mut d)),
                    4 => notes.1[n].len = 1 + d.roll(BEAT * 2),
                    5 => notes.1[n].at = d.roll(BEAT * 2),
                    6 => notes.0 = BEAT / 2 + d.roll(BEAT * 2),
                    7 => clip.at = d.roll(BEAT * 3),
                    8 => clip.from = d.roll(BEAT * 3),
                    9 => clip.len = BEAT + d.roll(BEAT * 20),
                    10 => clip.muted ^= true,
                    _ => s.bpm = 100.0 + d.roll(60) as f64,
                }
                if d.roll(8) == 0 {
                    s.swing = d.roll(100) as f64 / 100.0;
                }
                r.conductor.follow(&s.project());
            }
            match d.roll(60) {
                0 => r.transport(TransportCmd::Seek(Ticks(d.roll(BEAT * 10)))),
                1 => {
                    let from = d.roll(BEAT * 6);
                    let around = (Ticks(from), Ticks(from + 5000 + d.roll(BEAT * 3)));
                    r.transport(TransportCmd::Loop(Some(around)));
                }
                2 => r.transport(TransportCmd::Loop(None)),
                _ => {}
            }
            r.conductor.tick();
            r.block(block);
            if r.conductor.is_busy() {
                continue;
            }
            looked += 1;
            let tempo = Tempo::from_bpm(s.bpm).unwrap();
            let clock = BeatClock { rate: RATE, tempo };
            let (now, written) = (clock.sample_at(r.meters.position().0), s.written(clock));
            let on = pairs(&log);
            assert_eq!(on.len() as u32, r.meters.notes(), "{seed}");
            for key in on.values() {
                let here = |w: &&(u64, u64, u8)| w.2 == *key && w.0 <= now + 2 && w.1 + 2 >= now;
                assert!(written.iter().any(|w| here(&w)), "{seed}: {key} {now}");
            }
        }
    }
    assert!(edits > 3000 && looked > 10_000, "{edits} {looked}");
}

/// 끝까지 트는 소리는 정지해도 남고, 한 번 더 정지하면 그친다
#[test]
fn stopping_twice_silences_everything() {
    let notes = r#"[{"id":1,"at":0,"len":1000,"key":60,"vel":1.0}]"#;
    let rest = format!(
        r#","assets":[{}],"channels":[{{"id":10,"name":"c","out":1,
        "source":{{"kind":"sample","asset":5}}}}],
        "patterns":[{{"id":20,"name":"p","len":{BEAT},"parts":[{{"id":10,"notes":{notes}}}]}}]"#,
        asset(5)
    );
    let mut r = Rig::new(&song(120.0, "", &rest), RATE, samplers());
    r = r.with_sound(5, &steady(RATE, 400_000, 0.5)).ready();
    r.transport(TransportCmd::Mode(PlayMode::Pattern(PatternId(20))));
    r.transport(TransportCmd::Play);
    r.run(4800, 480);
    r.transport(TransportCmd::Stop);
    assert_eq!(r.run(4800, 480)[4799], 0.5);
    r.transport(TransportCmd::Stop);
    let out = r.run(4800, 480);
    assert!(jump(&out) < SLOPE * 1.1 && out[300..].iter().all(|s| *s == 0.0));
}

/// 받은 노브 값을 그대로 소리로 낸다
struct Dial([f64; 2]);

impl RtProcessor for Dial {
    fn process(&mut self, audio: &mut [[f32; 2]], events: &[NodeEvent]) {
        for e in events {
            if let EventKind::Param(value) = e.kind {
                self.0[e.id as usize] = value;
            }
        }
        audio.fill(self.0.map(|v| v as f32));
    }

    fn reset(&mut self) {}
}

/// 노브는 끄는 동안에도, 곡에 적은 뒤에도, 되돌린 뒤에도 마지막에 정한 값이다
#[test]
fn a_plugin_knob_follows_the_hand_and_the_song() {
    let p = |params: &str| {
        let source = format!(r#"{{"kind":"sample","asset":5,"params":{{{params}}}}}"#);
        let channels = format!(r#"[{{"id":10,"name":"c","out":1,"source":{source}}}]"#);
        let rest = format!(r#","assets":[{}],"channels":{channels}"#, asset(5));
        song(120.0, "", &rest)
    };
    let make = Box::new(|c: &tunedora_model::Channel, _: Option<&_>, _| {
        let params = vec![(0, 0.25), (1, 0.0)];
        let value = |id, default| match &c.source {
            tunedora_model::Source::Sample(s) => s.params.get(id).unwrap_or(default),
            _ => default,
        };
        let processor = Box::new(Dial([value(0, 0.25), value(1, 0.0)]));
        Some(Plugged { processor, params })
    });
    let mut r = Rig::new(&p(r#""0":0.5"#), RATE, make).ready();
    let knob = ChannelId(10);
    assert_eq!(r.run(4800, 480)[4799], 0.5);
    for n in 0..3000 {
        r.conductor.drag_param(knob, 0, f64::from(n) / 3000.0);
    }
    r.conductor.drag_param(knob, 0, 0.75);
    r.conductor.drag_param(knob, 7, 9.0); // 없는 노브다
    assert_eq!(r.run(4800, 480)[4799], 0.75);
    // 다른 까닭으로 묶음이 나가도 손을 따라간다
    r.conductor
        .add_sound(AssetId(6), std::sync::Arc::new(click(RATE)));
    assert_eq!(r.run(4800, 480)[4799], 0.75);
    // 끄는 중에 소리가 바뀌어 악기를 새로 만들어도 그렇다
    r.conductor
        .add_sound(AssetId(5), std::sync::Arc::new(click(RATE)));
    assert_eq!(r.run(4800, 480)[4799], 0.75);
    r.conductor.follow(&p(r#""0":0.75"#));
    assert_eq!(r.run(4800, 480)[4799], 0.75);
    // 곡을 적자마자 다시 잡으면 나중에 정한 쪽이 이긴다
    r.conductor.follow(&p(r#""0":0.6"#));
    r.conductor.drag_param(knob, 0, 0.9);
    assert_eq!(r.run(4800, 480)[4799], 0.9);
    r.conductor.follow(&p(r#""0":0.9"#));
    r.run(4800, 480);
    r.conductor
        .add_sound(AssetId(5), std::sync::Arc::new(click(RATE)));
    r.conductor.follow(&p(r#""0":0.1"#));
    assert_eq!(r.run(4800, 480)[4799], 0.1);
    // 되돌리면 기본값으로도 간다
    r.conductor.follow(&p(""));
    assert_eq!(r.run(4800, 480)[4799], 0.25);
}
