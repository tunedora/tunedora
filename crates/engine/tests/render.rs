//! 장치 없이 만든 것이 재생과 같은지 본다.

mod common;

use common::{BEAT, Rig, asset, samplers, song};
use tunedora_base::Sample;
use tunedora_engine::{BlockTime, MissingSound, NodeEvent, Render, RtProcessor, TransportCmd};
use tunedora_model::{AssetId, InsertId, Project};

const RATE: u32 = 48_000;

/// 지연을 안고 있고 꼬리도 남기는 이펙트
struct Echo {
    line: Vec<[f32; 2]>,
    at: usize,
    back: f32,
}

impl Echo {
    fn boxed(frames: usize, back: f32) -> Box<dyn RtProcessor> {
        let line = vec![[0.0; 2]; frames];
        Box::new(Echo { line, at: 0, back })
    }
}

impl RtProcessor for Echo {
    fn process(&mut self, audio: &mut [[f32; 2]], _: &[NodeEvent]) {
        for frame in audio {
            let held = &mut self.line[self.at];
            let out = *held;
            *held = [0, 1].map(|n| frame[n] + out[n] * self.back);
            *frame = out;
            self.at = (self.at + 1) % self.line.len();
        }
    }

    fn reset(&mut self) {
        self.line.fill([0.0; 2]);
    }
}

/// 채널 둘이 서로 다른 길로 가는 네 박짜리 곡
fn two_roads() -> Project {
    let rest = format!(
        r#","assets":[{}],"swing":0.5,
        "channels":[{{"id":10,"name":"A","source":{{"kind":"sample","asset":5}},"out":2,"pan":-0.3}},
                    {{"id":11,"name":"B","source":{{"kind":"sample","asset":5}},"out":1,"gain":0.5}}],
        "patterns":[{{"id":20,"name":"P","len":{BEAT},"parts":[
            {{"id":10,"notes":[{{"id":1,"at":0,"len":9000,"key":60,"vel":0.8}},
                               {{"id":2,"at":10080,"len":9000,"key":67,"vel":0.5}}]}},
            {{"id":11,"notes":[{{"id":3,"at":20160,"len":9000,"key":55,"vel":1.0}}]}}]}}],
        "lanes":[{{"id":30,"name":"L"}}],
        "clips":[{{"id":40,"lane":30,"at":0,"source":{{"kind":"pattern","pattern":20,"from":0,"len":{}}}}},
                 {{"id":41,"lane":30,"at":7777,"source":{{"kind":"audio","channel":11,"from":0}}}}]"#,
        asset(5),
        BEAT * 4
    );
    song(127.0, r#",{"id":2,"name":"Bus","out":1}"#, &rest)
}

fn wave() -> Sample {
    let at = |n: u32| (n as f32 * 0.041).sin() * (1.0 - n as f32 / 9000.0);
    Sample {
        rate: 44_100,
        frames: (0..9000).map(|n| [at(n), at(n / 2)]).collect(),
    }
}

fn rig(effects: &[(u64, usize, f32, u32)]) -> Rig {
    let mut r = Rig::new(&two_roads(), RATE, samplers());
    for (id, frames, back, latency) in effects {
        let echo = vec![(Echo::boxed(*frames, *back), *latency)];
        r.conductor.put_effects(InsertId(*id), echo);
    }
    r.with_sound(5, &wave())
}

fn render(r: Rig) -> Vec<f32> {
    let (mut render, mut out) = (Render::new(r.conductor, r.core).unwrap(), vec![]);
    while let Some(block) = render.next_block() {
        out.extend_from_slice(block);
    }
    assert_eq!(render.dropped(), 0);
    out
}

/// 재생해서 들은 것에서 앞의 빈 곳만 뺀 것
fn played(r: Rig, latency: usize, frames: usize, block: usize) -> Vec<f32> {
    let mut r = r.ready();
    r.transport(TransportCmd::Play);
    let mut out = vec![0.0f32; (latency + frames) * 2];
    for part in out.chunks_mut(block * 2) {
        r.conductor.tick();
        let time = BlockTime {
            start: r.now,
            heard: None,
        };
        r.core.fill(part, 2, time);
    }
    out.split_off(latency * 2)
}

#[test]
fn it_is_bit_for_bit_what_you_hear() {
    // 지연 없음, 한쪽 길만 늦음, 여러 블록만큼 늦음
    for (effects, latency) in [
        (&[][..], 0),
        (&[(2, 777, 0.0, 777)], 777),
        (&[(2, 5000, 0.0, 5000), (1, 300, 0.5, 300)], 5300),
    ] {
        let made = render(rig(effects));
        assert!(made.iter().any(|s| s.abs() > 0.3));
        for block in [480, 441, 1024] {
            let heard = played(rig(effects), latency, made.len() / 2, block);
            assert!(made == heard, "{latency} {block}");
        }
    }
}

#[test]
fn it_starts_at_the_first_sample_and_ends_when_quiet() {
    let beats = |n: u64| (n as f64 * 60.0 / 127.0 * f64::from(RATE)) as u64;
    let made = |effects| render(rig(effects)).len() as u64 / 2;
    // 마지막 노트의 꼬리가 사라지고 1초 뒤에 그친다
    let plain = made(&[]);
    let after = plain - beats(4);
    assert!((48_000..48_000 + 9000 * 2).contains(&after), "{after}");
    // 지연이 있어도 길이는 같다. 앞의 빈 곳을 버리기 때문이다
    assert!(made(&[(2, 5000, 0.0, 5000)]).abs_diff(plain) <= 512);
    // 울림이 길면 기다리고, 그치지 않으면 30초에 끊는다
    let echo = made(&[(1, 9600, 0.5, 0)]);
    assert!(echo > plain + 9600 * 10, "{echo} {plain}");
    let forever = made(&[(1, 9600, 1.0, 0)]);
    assert_eq!((forever - beats(4)) / 512, 30 * 48_000 / 512);
}

#[test]
fn a_missing_sound_is_said_out_loud() {
    let r = Rig::new(&two_roads(), RATE, samplers());
    let refused = Render::new(r.conductor, r.core).err();
    assert_eq!(refused, Some(MissingSound(AssetId(5))));
}

#[test]
fn a_song_with_nothing_in_it_ends_too() {
    let r = Rig::new(&song(120.0, "", ""), RATE, samplers());
    let made = render(r);
    assert!(made.len() <= 2 * (48_000 + 512) && made.iter().all(|s| *s == 0.0));
}
