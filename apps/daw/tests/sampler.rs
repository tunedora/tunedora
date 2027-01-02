//! 내장 샘플러를 CLAP으로만 부른다. 밖에서 만든 플러그인이 지나는 길과 같다.

use std::sync::Arc;
use tunedora_base::Sample;
use tunedora_base::rt::{CheckedAlloc, RtScope, violations};
use tunedora_engine::{EventKind, MAX_BLOCK, NodeEvent, RtProcessor};
use tunedora_plugin_host::{Module, Plugin, PluginError};
use tunedora_sampler::{PITCH, VOLUME};

#[global_allocator]
static ALLOC: CheckedAlloc = CheckedAlloc;

const RATE: u32 = 48_000;

fn sampler(sound: Option<Vec<[f32; 2]>>) -> Plugin {
    // SAFETY: 우리 것이라 CLAP의 약속을 지킨다
    let module = unsafe { Module::open(&tunedora_sampler::ENTRY) }.unwrap();
    let plugin = module.create().unwrap();
    let sound = sound.map(|frames| {
        Arc::new(Sample {
            rate: RATE,
            frames: frames.into(),
        })
    });
    assert!(plugin.lend(0, sound));
    plugin
}

fn on(at: u32, id: u32, key: u8) -> NodeEvent {
    let kind = EventKind::On { key, vel: 1.0 };
    NodeEvent { at, id, kind }
}

/// 블록 하나. 그동안 할당하지 않는지도 본다
fn block(node: &mut impl RtProcessor, frames: usize, events: &[NodeEvent]) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0; 2]; frames];
    let before = violations();
    {
        let _rt = RtScope::enter();
        node.process(&mut out, events);
    }
    assert_eq!(violations(), before);
    out
}

fn wave(frames: usize, cycles: f64) -> Vec<[f32; 2]> {
    let at = |n: usize| (n as f64 * cycles * std::f64::consts::TAU).sin() as f32 * 0.5;
    (0..frames).map(|n| [at(n), -at(n)]).collect()
}

#[test]
fn own_key_gives_the_sample_back_bit_for_bit() {
    let sound = wave(3000, 0.013);
    let mut node = sampler(Some(sound.clone())).activate(RATE).unwrap();
    let mut out = vec![];
    for (n, frames) in [7, 400, 1, MAX_BLOCK, 900, MAX_BLOCK]
        .into_iter()
        .enumerate()
    {
        let events = if n == 1 { vec![on(33, 1, 60)] } else { vec![] };
        out.extend(block(&mut node, frames, &events));
    }
    assert!(out[..40].iter().all(|s| *s == [0.0; 2]));
    assert_eq!(out[40..3040], sound);
    assert!(out[3040..].iter().all(|s| *s == [0.0; 2]));
}

#[test]
fn keys_pitch_and_volume_do_what_they_say() {
    let at = |key: u8, values: &[(u32, f64)]| {
        let plugin = sampler(Some(wave(20_000, 0.01)));
        assert!(plugin.set(values));
        let mut node = plugin.activate(RATE).unwrap();
        let mut out = block(&mut node, 500, &[on(0, 1, key)]);
        out.extend(block(&mut node, 1000, &[]));
        out
    };
    let near = |a: &[[f32; 2]], b: &[[f32; 2]], gain: f32| {
        let pairs = a[100..].iter().zip(&b[100..]);
        pairs.fold(0.0, |w, (a, b)| f32::max(w, (a[0] - b[0] * gain).abs())) < 1e-3
    };
    let octave_up = wave(1500, 0.02);
    assert!(near(&at(72, &[]), &octave_up, 1.0));
    assert!(near(&at(60, &[(PITCH, 12.0)]), &octave_up, 1.0));
    assert!(near(&at(48, &[(PITCH, 24.0)]), &octave_up, 1.0));
    assert!(near(&at(60, &[(VOLUME, -20.0)]), &wave(1500, 0.01), 0.1));
}

#[test]
fn a_crowd_of_notes_neither_clicks_nor_allocates() {
    // 부드러운 소리를 한 박자에 500번 친다. 밀려난 것도 천천히 줄어야 한다
    let plugin = sampler(Some(vec![[0.01; 2]; 100_000]));
    let mut node = plugin.activate(RATE).unwrap();
    let mut left = vec![0.0f32];
    for n in 0..500 {
        let out = block(&mut node, 48, &[on(5, n, 60)]);
        left.extend(out.iter().map(|s| s[0]));
    }
    let jump = left.windows(2).map(|w| (w[1] - w[0]).abs());
    // 새로 치는 것은 바로 나므로 0.01은 뛴다. 그보다 크면 밀려난 것이 끊긴 것이다
    assert!(jump.fold(0.0, f32::max) < 0.0111);
    assert!(left.iter().all(|s| *s < 0.01 * 97.0));
}

#[test]
fn it_sleeps_when_done_and_wakes_for_a_note() {
    let mut node = sampler(Some(wave(100, 0.01))).activate(RATE).unwrap();
    for _ in 0..3 {
        assert!(block(&mut node, 200, &[]).iter().all(|s| *s == [0.0; 2]));
        let out = block(&mut node, 200, &[on(20, 1, 60)]);
        assert_eq!(out[20..120], wave(100, 0.01));
        // 꺼진 뒤에 온 떼기는 아무 일도 하지 않는다
        let off = NodeEvent {
            at: 0,
            id: 1,
            kind: EventKind::Off { key: 60 },
        };
        assert!(block(&mut node, 200, &[off]).iter().all(|s| *s == [0.0; 2]));
    }
    block(&mut node, 50, &[on(0, 2, 60)]);
    node.reset();
    assert!(block(&mut node, 200, &[]).iter().all(|s| *s == [0.0; 2]));
}

#[test]
fn state_comes_back_and_junk_is_refused() {
    let plugin = sampler(None);
    let names: Vec<_> = plugin
        .params()
        .into_iter()
        .map(|p| (p.id, p.name))
        .collect();
    let want = [(VOLUME, "Volume"), (PITCH, "Pitch")];
    assert_eq!(names, want.map(|(id, name)| (id, name.to_string())));
    assert!(plugin.set(&[(VOLUME, -6.5), (PITCH, 99.0), (77, 1.0)]));
    assert_eq!(plugin.value(PITCH), Some(48.0));
    assert_eq!(plugin.value(77), None);
    assert_eq!(plugin.show(VOLUME, -6.5).as_deref(), Some("-6.50 dB"));

    let saved = plugin.save().unwrap();
    let other = sampler(None);
    assert!(other.load(&saved));
    assert_eq!(other.value(VOLUME), Some(-6.5));
    for junk in [
        &b""[..],
        b"TDPS",
        b"not ours at all",
        &saved[..saved.len() - 1],
    ] {
        assert!(!other.load(junk));
    }
    assert_eq!(other.value(VOLUME), Some(-6.5));
}

#[test]
fn a_running_plugin_is_not_turned_on_twice_or_given_another_sound() {
    let plugin = sampler(Some(wave(100, 0.01)));
    let node = plugin.activate(RATE).unwrap();
    assert_eq!(plugin.activate(RATE).err(), Some(PluginError::Activate));
    assert!(!plugin.lend(0, None) && !plugin.set(&[(VOLUME, 0.0)]));
    drop(node);
    assert!(plugin.lend(0, None) && !plugin.lend(1, None));
    assert_eq!(plugin.sounds(), 1);
    // 손잡이가 먼저 사라져도 노드는 산다
    let mut node = plugin.activate(RATE).unwrap();
    drop(plugin);
    assert!(
        block(&mut node, 64, &[on(0, 1, 60)])
            .iter()
            .all(|s| *s == [0.0; 2])
    );
}

#[test]
fn a_lent_sound_lives_as_long_as_it_is_used() {
    let sound = Arc::new(Sample {
        rate: RATE,
        frames: wave(100, 0.01).into(),
    });
    let plugin = sampler(None);
    assert!(plugin.lend(0, Some(Arc::clone(&sound))));
    assert_eq!(Arc::strong_count(&sound), 2);
    let node = plugin.activate(RATE).unwrap();
    drop(plugin);
    assert_eq!(Arc::strong_count(&sound), 2);
    drop(node);
    assert_eq!(Arc::strong_count(&sound), 1);
}

fn param(id: u32, value: f64) -> NodeEvent {
    let kind = EventKind::Param(value);
    NodeEvent { at: 0, id, kind }
}

/// 쉬는 동안, 또는 노트와 함께 돌린 음량은 첫 샘플부터 걸린다. 블록 길이와 상관없다
#[test]
fn a_volume_turned_in_silence_does_not_slide_into_the_next_note() {
    for frames in [64, 128, 480, MAX_BLOCK] {
        for together in [false, true] {
            let mut node = sampler(Some(vec![[1.0; 2]; 5000])).activate(RATE).unwrap();
            block(&mut node, frames, &[on(0, 1, 60)]);
            while block(&mut node, frames, &[])[frames - 1] != [0.0; 2] {}
            let turn = param(VOLUME, -60.0);
            let mut events = vec![turn, on(0, 2, 60)];
            if !together {
                block(&mut node, frames, &[turn]);
                events.remove(0);
            }
            let first = block(&mut node, frames, &events)[0][0];
            assert!((first - 0.001).abs() < 1e-6, "{frames} {together}: {first}");
        }
    }
}

/// 울리는 동안 돌리면 튀지 않게 미끄러진다
#[test]
fn a_volume_turned_while_sounding_slides() {
    let mut node = sampler(Some(vec![[1.0; 2]; 50_000]))
        .activate(RATE)
        .unwrap();
    let mut out = block(&mut node, 480, &[on(0, 1, 60)]);
    out.extend(block(&mut node, 480, &[param(VOLUME, -60.0)]));
    let steps = out.windows(2).map(|w| (w[1][0] - w[0][0]).abs());
    assert!(steps.fold(0.0, f32::max) < 1.1 / 240.0);
    assert!((out[959][0] - 0.001).abs() < 1e-6);
}
