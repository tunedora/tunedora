//! 재생하면서 길, 음량, 소리를 바꾼다. 튀거나 꺼지면 안 된다.

mod common;

use common::{BEAT, PATTERN, Rig, asset, click, samplers, song, steady};
use tunedora_base::{Flicks, Sample};
use tunedora_engine::{NodeEvent, RtProcessor, TransportCmd};
use tunedora_model::{InsertId, Project};

/// 줄에 놓은 긴 소리 하나(채널 10)와, 박마다 치는 짧은 소리(채널 11)
fn project(inserts: &str, out10: u64, out11: u64, more: &str) -> Project {
    let rest = format!(
        r#","assets":[{},{}],"channels":[
            {{"id":10,"name":"Pad","out":{out10},"source":{{"kind":"sample","asset":5}}}},
            {{"id":11,"name":"Hat","out":{out11},"source":{{"kind":"sample","asset":6}}}}],
        "patterns":[{{"id":20,"name":"p","len":{BEAT},"parts":[{{"id":11,"notes":[
            {{"id":1,"at":0,"len":1000,"key":60,"vel":1.0}}]}}]}}],
        "lanes":[{{"id":30,"name":"Lane"}}],
        "clips":[{{"id":40,"lane":30,"at":0,"source":{{"kind":"audio","channel":10,"from":0}}}}{more}]"#,
        asset(5),
        asset(6),
    );
    song(120.0, inserts, &rest)
}

/// 아주 긴 0.5와, 첫 샘플만 1인 소리
fn playing(p: &Project) -> Rig {
    let mut r = Rig::new(p, 48_000, samplers());
    r = r.with_sound(5, &steady(48_000, 4_000_000, 0.5));
    r = r.with_sound(6, &click(48_000)).ready();
    r.transport(TransportCmd::Play);
    r.run(4800, 480);
    r
}

/// 이웃한 샘플 사이의 가장 큰 차이
fn jump(out: &[f32]) -> f32 {
    let pairs = out.windows(2).map(|w| (w[1] - w[0]).abs());
    pairs.fold(0.0, f32::max)
}

const BUS: &str = r#",{"id":2,"name":"Bus","out":1}"#;
const TWO: &str = r#",{"id":2,"name":"A","out":1},{"id":3,"name":"B","out":2}"#;
const SWAPPED: &str = r#",{"id":2,"name":"A","out":3},{"id":3,"name":"B","out":1}"#;

#[test]
fn rerouting_while_playing_changes_nothing_you_can_hear() {
    let mut r = playing(&project("", 1, 1, ""));
    for p in [
        project(BUS, 2, 1, ""),
        project(TWO, 3, 1, ""),
        project(BUS, 1, 2, ""),
        project("", 1, 1, ""),
    ] {
        r.conductor.follow(&p);
        let out = r.run(9600, 480);
        // 같은 소리가 두 길로 나뉘어도 더하면 그대로다
        assert!(out.iter().all(|s| (s - 0.5).abs() < 1e-4), "{}", jump(&out));
        assert!(!r.conductor.is_busy());
    }
}

/// A가 B로 가던 것을 B가 A로 가게 뒤집는다. 잠깐 작아질 수는 있어도 튀지는 않는다
#[test]
fn turning_a_road_around_dips_but_does_not_click() {
    let mut r = playing(&project(TWO, 3, 1, ""));
    r.conductor.follow(&project(SWAPPED, 2, 1, ""));
    let out = r.run(9600, 480);
    // 길 셋이 한꺼번에 닫히면 세 배까지 가파르다. 그래도 한 샘플에 2%가 안 된다
    assert!(jump(&out) < 0.5 / 50.0, "{}", jump(&out));
    assert!((out[9599] - 0.5).abs() < 1e-4 && !r.conductor.is_busy());
}

#[test]
fn levels_glide() {
    let mut r = playing(&project("", 1, 1, ""));
    let quiet = |c: &str| {
        project("", 1, 1, "").to_json().map(|j| {
            let text = String::from_utf8(j).unwrap();
            let text = text.replace(r#""name":"Pad""#, &format!(r#""name":"Pad",{c}"#));
            Project::from_json(text.as_bytes()).unwrap()
        })
    };
    for (c, level) in [
        (r#""gain":0.5"#, 0.25),
        (r#""gain":2.0"#, 1.0),
        (r#""muted":true"#, 0.0),
        (r#""pan":1.0"#, 0.0), // 왼쪽만 본다
        (r#""pan":-1.0"#, 0.5),
    ] {
        r.conductor.follow(&quiet(c).unwrap());
        let out = r.run(4800, 480);
        assert!(jump(&out) < 1.0 / 200.0, "{c} {}", jump(&out));
        assert!((out[4799] - level).abs() < 1e-5, "{c}");
    }
}

/// 노브를 끄는 동안의 값과 손을 뗀 뒤의 값이 서로 덮지 않는다
#[test]
fn dragging_reaches_the_ear_before_the_song() {
    let mut r = playing(&project("", 1, 1, ""));
    let pad = tunedora_model::ChannelId(10);
    for n in 0..3000 {
        // 오디오가 읽는 것보다 훨씬 자주 움직여도 마지막 값은 간다
        r.conductor.drag_channel(pad, n as f32 / 3000.0, 0.0, false);
    }
    r.conductor.drag_channel(pad, 0.5, 0.0, false);
    let out = r.run(9600, 480);
    assert!(jump(&out) < 0.5 / 200.0 && (out[9599] - 0.25).abs() < 1e-5);
    // 적지 않고 그만두면 곡의 값으로 한 번 더 부른다
    r.conductor.drag_channel(pad, 1.0, 0.0, false);
    assert!((r.run(4800, 480)[4799] - 0.5).abs() < 1e-5);
}

#[test]
fn clips_can_be_moved_trimmed_and_muted_under_the_playhead() {
    let clip = |rest: &str| {
        let text = String::from_utf8(project("", 1, 1, "").to_json().unwrap()).unwrap();
        let old = r#""lane":30,"at":0,"source":{"kind":"audio","channel":10,"from":0}"#;
        assert!(text.contains(old));
        Project::from_json(text.replace(old, rest).as_bytes()).unwrap()
    };
    let source = |from: u64, to: u64| {
        let f = |n| Flicks::from_frames(n, 48_000).0;
        format!(
            r#""source":{{"kind":"audio","channel":10,"from":{},"to":{}}}"#,
            f(from),
            f(to)
        )
    };
    let mut r = playing(&project("", 1, 1, ""));
    let long = source(0, 3_000_000);
    for (rest, level) in [
        (format!(r#""lane":30,"at":777,{long}"#), 0.5),
        (format!(r#""lane":30,"at":0,"muted":true,{long}"#), 0.0),
        (
            format!(r#""lane":30,"at":0,{}"#, source(5000, 3_000_000)),
            0.5,
        ),
        // 벌써 지나간 곳에서 끝난다
        (format!(r#""lane":30,"at":0,{}"#, source(0, 2000)), 0.0),
        (format!(r#""lane":30,"at":0,{long}"#), 0.5),
    ] {
        r.conductor.follow(&clip(&rest));
        let out = r.run(4800, 480);
        // 옛것이 내려가며 새것이 올라온다
        assert!(jump(&out) < 1.0 / 200.0, "{rest} {}", jump(&out));
        assert!((out[4799] - level).abs() < 1e-5, "{rest} {}", out[4799]);
    }
}

#[test]
fn changing_the_sound_fades_the_old_one() {
    let mut r = playing(&project("", 1, 1, ""));
    let other = steady(48_000, 4_000_000, 0.25);
    r.conductor
        .add_sound(tunedora_model::AssetId(5), std::sync::Arc::new(other));
    let out = r.run(4800, 480);
    assert!(jump(&out) < 1.0 / 200.0 && out[4799] == 0.25);
}

#[test]
fn deleting_everything_while_playing_goes_quiet_without_a_click() {
    let mut r = playing(&project(BUS, 2, 2, ""));
    r.conductor.follow(&song(120.0, "", ""));
    let out = r.run(4800, 480);
    assert!(jump(&out) < 0.5 / 200.0);
    assert!(out[2400..].iter().all(|s| *s == 0.0) && !r.conductor.is_busy());
}

/// 같은 자리에 놓은 샘플과 패턴으로 친 샘플은 샘플 하나 안 어긋난다
#[test]
fn a_dropped_sample_and_a_played_one_are_the_same() {
    let wave = Sample {
        rate: 44_100, // 장치와 달라서 바꿔야 하는 소리다
        frames: (0..20_000)
            .map(|n| [(n as f32 * 0.07).sin() * 0.4; 2])
            .collect(),
    };
    let clip = r#"{"id":41,"lane":30,"at":80640,"source":"#;
    let dropped = format!(r#",{clip}{{"kind":"audio","channel":11,"from":0}}}}"#);
    let played = format!(r#",{clip}{{"kind":"pattern","pattern":20,"from":0,"len":{BEAT}}}}}"#);
    let [a, b] = [dropped, played].map(|clip| {
        let p = project("", 1, 1, &clip);
        let mut r = Rig::new(&p, 48_000, samplers())
            .with_sound(6, &wave)
            .ready();
        r.transport(TransportCmd::Play);
        r.run(100_000, 333)
    });
    assert!(a.iter().any(|s| *s != 0.0));
    assert_eq!(a, b);
}

/// 소리를 정한 만큼 늦추는 이펙트
struct Late(Vec<[f32; 2]>, usize);

fn late(frames: usize) -> Box<dyn RtProcessor> {
    Box::new(Late(vec![[0.0; 2]; frames], 0))
}

impl RtProcessor for Late {
    fn process(&mut self, audio: &mut [[f32; 2]], _: &[NodeEvent]) {
        for frame in audio {
            std::mem::swap(frame, &mut self.0[self.1]);
            self.1 = (self.1 + 1) % self.0.len();
        }
    }

    fn reset(&mut self) {}
}

/// 한쪽 길에만 늦는 이펙트가 있어도 두 소리는 함께 도착한다
#[test]
fn roads_of_different_length_arrive_together() {
    let inserts =
        r#",{"id":2,"name":"A","out":4},{"id":3,"name":"B","out":4},{"id":4,"name":"C","out":1}"#;
    let clip = |id, channel| {
        format!(
            r#",{{"id":{id},"lane":30,"at":0,"source":{{"kind":"audio","channel":{channel},"from":0}}}}"#
        )
    };
    for (a, b, c) in [
        (0, 0, 0),
        (100, 0, 0),
        (37, 2500, 0),
        (64, 64, 7),
        (5, 9000, 300),
    ] {
        let p = project(inserts, 2, 3, &clip(41, 11));
        let mut r = Rig::new(&p, 48_000, samplers());
        for (id, latency) in [(2, a), (3, b), (4, c)] {
            let late = (latency > 0).then(|| (late(latency), latency as u32));
            r.conductor
                .put_effects(InsertId(id), late.into_iter().collect());
        }
        r = r
            .with_sound(5, &click(48_000))
            .with_sound(6, &click(48_000))
            .ready();
        r.transport(TransportCmd::Play);
        let out = r.run(24_000, 480);
        let sounds = out.iter().enumerate().filter(|(_, s)| **s != 0.0);
        let want = a.max(b) + c;
        assert_eq!(sounds.collect::<Vec<_>>(), [(want, &2.0)], "{a} {b} {c}");
    }
}

/// 블록을 어떻게 잘라도 소리는 비트까지 같다
#[test]
fn the_block_length_does_not_matter() {
    let more = format!(
        r#",{{"id":41,"lane":30,"at":5000,"source":{{"kind":"pattern","pattern":20,"from":0,"len":{}}}}}"#,
        BEAT * 8
    );
    let wave = Sample {
        rate: 48_000,
        frames: (0..30_000)
            .map(|n| [(n as f32 * 0.05).sin(), 0.1])
            .collect(),
    };
    let play = |block| {
        let p = project(TWO, 3, 2, &more);
        let mut r = Rig::new(&p, 48_000, samplers());
        r.conductor.put_effects(InsertId(2), vec![(late(777), 777)]);
        r = r.with_sound(5, &wave).with_sound(6, &wave).ready();
        r.transport(TransportCmd::Loop(Some((
            tunedora_base::Ticks(1000),
            tunedora_base::Ticks(3 * BEAT),
        ))));
        r.transport(TransportCmd::Play);
        r.run(200_000, block)
    };
    let once = play(480);
    assert!(once.iter().any(|s| s.abs() > 0.5));
    for block in [1024, 441, 63, 3000] {
        assert!(play(block) == once, "{block}");
    }
}

/// 메인이 멎어서 돌려받지 않아도 정지와 패닉은 다음 블록에 된다
#[test]
fn stop_works_even_when_main_is_stuck() {
    let mut r = playing(&project("", 1, 1, ""));
    r.transport(TransportCmd::Mode(PATTERN));
    r.transport(TransportCmd::Play);
    r.block(480);
    assert!(r.meters.playing());
    r.transport(TransportCmd::Stop);
    r.block(480); // tick은 부르지 않는다
    assert!(!r.meters.playing() && r.meters.notes() == 0);
}
