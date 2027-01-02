//! 합격 기준 4. 1,000박을 틀어 킥이 시작한 샘플이 모두 계산한 자리와 같은지 본다.

mod common;

use common::rig;
use tunedora_base::Qpc;
use tunedora_engine::{BlockTime, ControlMsg, TransportCmd};

const TIME: BlockTime = BlockTime {
    start: Qpc(0),
    heard: None,
};

fn starts(rate: u32, bpm: f64, block: usize, beats: usize) -> Vec<usize> {
    let mut r = rig(rate, bpm);
    r.control
        .push(ControlMsg::Transport(TransportCmd::Play))
        .unwrap();
    let total = (beats as f64 * f64::from(rate) * 60.0 / bpm) as usize;
    let (mut out, mut found) = (vec![0.0; block * 2], Vec::new());
    for n in 0..total / block {
        r.core.fill(&mut out, 2, TIME);
        let hits = out.chunks_exact(2).enumerate().filter(|(_, f)| f[0] == 1.0);
        found.extend(hits.map(|(i, _)| n * block + i));
    }
    found
}

#[test]
fn a_thousand_beats_never_slip() {
    for (rate, bpm) in [(48_000, 120.0), (48_000, 124.0), (44_100, 127.5)] {
        // 장치마다 다를 블록 길이. 마지막 것은 엔진이 나눠서 만든다
        for (block, beats) in [(480, 1000), (64, 40), (441, 40), (3000, 40)] {
            let found = starts(rate, bpm, block, beats);
            assert!(
                found.len() + 1 >= beats,
                "{rate} {bpm} {block}: {}",
                found.len()
            );
            for (beat, at) in found.iter().enumerate() {
                let exact = beat as f64 * f64::from(rate) * 60.0 / bpm;
                assert_eq!(*at, exact.round() as usize, "{rate} {bpm} {block} {beat}");
            }
        }
    }
}

#[test]
fn stop_rewinds_and_play_starts_on_the_first_sample() {
    let mut r = rig(48_000, 124.0);
    let mut out = [0.0; 960];
    let play = ControlMsg::Transport(TransportCmd::Play);
    r.control.push(play).unwrap();
    for _ in 0..30 {
        r.core.fill(&mut out, 2, TIME);
    }
    assert!(r.meters.playing() && r.meters.position() == 30 * 480);
    r.control.push(ControlMsg::Stop).unwrap();
    r.core.fill(&mut out, 2, TIME);
    assert_eq!(
        (r.meters.playing(), r.meters.position(), r.meters.notes()),
        (false, 0, 0)
    );
    r.control.push(play).unwrap();
    r.core.fill(&mut out, 2, TIME);
    assert_eq!(out[0], 1.0);
}

#[test]
fn mono_and_surround_get_the_right_channels() {
    for channels in [1, 2, 6] {
        let mut r = rig(48_000, 124.0);
        r.control
            .push(ControlMsg::Transport(TransportCmd::Play))
            .unwrap();
        let mut out = vec![9.0; 480 * channels];
        r.core.fill(&mut out, channels, TIME);
        let first = &out[..channels];
        assert!(first.iter().take(2).all(|s| *s == 1.0), "{channels}");
        assert!(first.iter().skip(2).all(|s| *s == 0.0), "{channels}");
        assert!(out[channels..].iter().all(|s| *s == 0.0), "{channels}");
    }
}
