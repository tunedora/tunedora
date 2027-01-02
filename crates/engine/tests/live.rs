//! 합격 기준 5. 누르고 떼고, 누른 채 정지와 패닉, 미디 입력이 사라지기.

mod common;

use common::{Rig, rig};
use tunedora_base::Qpc;
use tunedora_base::midi::MidiMsg;
use tunedora_engine::{BlockTime, ControlMsg, TransportCmd};

const BLOCK_NS: i64 = 10_000_000;

struct Hands {
    rig: Rig,
    block: i64,
}

impl Hands {
    fn new() -> Self {
        let mut hands = Self {
            rig: rig(48_000, 124.0),
            block: 0,
        };
        hands.turn();
        hands
    }

    /// 지난 블록이 시작하고 `ms` 뒤에 들어온 것으로 한다
    fn send(&mut self, ms: f64, bytes: [u8; 3]) {
        let at = Qpc((self.block - 1) * BLOCK_NS + (ms * 1e6) as i64);
        self.rig.keys.push(MidiMsg { at, bytes }).unwrap();
    }

    fn turn(&mut self) -> Vec<f32> {
        let mut out = vec![0.0; 960];
        let start = Qpc(self.block * BLOCK_NS);
        let heard = Some(start.plus_frames(1200, 48_000));
        self.rig.core.fill(&mut out, 2, BlockTime { start, heard });
        self.block += 1;
        out.chunks_exact(2).map(|f| f[0]).collect()
    }

    fn silent_after_fade(&mut self) -> bool {
        self.turn();
        self.turn().iter().all(|s| *s == 0.0)
    }

    fn notes(&self) -> u32 {
        self.rig.meters.notes()
    }
}

const ON: [u8; 3] = [0x90, 60, 127];
const OFF: [u8; 3] = [0x80, 60, 0];

#[test]
fn a_key_sounds_exactly_one_block_later() {
    let mut h = Hands::new();
    h.send(2.5, ON);
    let out = h.turn();
    assert_eq!(out.iter().position(|s| *s != 0.0), Some(120));
    assert_eq!(h.notes(), 1);
    // 눌린 때부터 들릴 때까지: 한 블록 10ms와 장치의 25ms
    let live = h.rig.core.stats.live.max().as_secs_f64() * 1e3;
    assert!((live - 35.0).abs() < 0.1, "{live}");
}

#[test]
fn overlapping_presses_all_end() {
    let mut h = Hands::new();
    for n in 0..50 {
        h.send(1.0, ON);
        h.send(3.0, ON);
        if n % 2 == 0 {
            h.turn();
        }
        h.send(4.0, OFF);
        h.send(4.0, OFF);
        h.turn();
    }
    assert_eq!(h.notes(), 0);
    assert!(h.silent_after_fade());
    // 짝이 없는 떼기는 아무 일도 하지 않는다
    h.send(1.0, OFF);
    h.turn();
    assert_eq!(h.notes(), 0);
}

#[test]
fn press_and_release_in_one_block_still_sounds() {
    let mut h = Hands::new();
    h.send(1.0, ON);
    h.send(6.0, OFF);
    let out = h.turn();
    assert_eq!(out[47], 0.0);
    assert!(out[48..288].iter().all(|s| *s == 1.0));
    assert!(h.silent_after_fade());
    assert_eq!(h.notes(), 0);
}

#[test]
fn stop_keeps_held_keys_and_panic_does_not() {
    let mut h = Hands::new();
    let play = ControlMsg::Transport(TransportCmd::Play);
    h.rig.control.push(play).unwrap();
    h.send(0.0, ON);
    h.turn();
    assert_eq!(h.notes(), 2);
    h.rig.control.push(ControlMsg::Stop).unwrap();
    assert!(h.turn().iter().all(|s| *s != 0.0));
    assert_eq!(h.notes(), 1);
    h.rig.control.push(ControlMsg::Panic).unwrap();
    assert!(h.silent_after_fade());
    assert_eq!(h.notes(), 0);
}

#[test]
fn unplugging_the_keyboard_releases_its_keys() {
    let mut h = Hands::new();
    for key in 60..70 {
        h.send(0.0, [0x90, key, 100]);
    }
    h.turn();
    assert_eq!(h.notes(), 10);
    h.rig.control.push(ControlMsg::InputGone(1)).unwrap();
    h.turn();
    assert_eq!(h.notes(), 10);
    h.rig.control.push(ControlMsg::InputGone(0)).unwrap();
    assert!(h.silent_after_fade());
    assert_eq!(h.notes(), 0);
}

#[test]
fn all_notes_off_from_the_keyboard() {
    let mut h = Hands::new();
    h.send(0.0, ON);
    h.turn();
    h.send(0.0, [0xb0, 123, 0]);
    assert!(h.silent_after_fade());
    assert_eq!(h.notes(), 0);
}

#[test]
fn a_flood_of_keys_ends_clean() {
    let mut h = Hands::new();
    for n in 0..1000u32 {
        h.send(f64::from(n % 10), [0x90, (n % 128) as u8, 100]);
    }
    h.turn();
    assert_eq!(h.notes(), 256);
    h.rig.control.push(ControlMsg::Panic).unwrap();
    h.turn();
    assert!(h.silent_after_fade());
    assert_eq!(h.notes(), 0);
}

/// 셀 수는 0인데 소리가 남는 일이 없어야 한다
fn gone(h: &mut Hands) -> bool {
    h.turn();
    h.silent_after_fade() && h.notes() == 0
}

#[test]
fn press_and_release_on_one_sample_does_not_hang() {
    let mut h = Hands::new();
    h.send(3.0, ON);
    h.send(3.0, OFF);
    assert!(gone(&mut h));
}

#[test]
fn a_tap_while_the_engine_was_late_does_not_hang() {
    let mut h = Hands::new();
    h.send(1.0, ON);
    h.send(4.0, OFF);
    h.block += 3; // 그동안 블록을 만들지 못했다
    assert!(gone(&mut h));
}

#[test]
fn all_notes_off_catches_notes_from_the_same_block() {
    for ms in [1.0, 5.0] {
        let mut h = Hands::new();
        h.send(1.0, ON);
        h.send(ms, [0xb0, 123, 0]);
        assert!(gone(&mut h), "{ms}");
    }
}

#[test]
fn unplugging_drops_keys_that_were_not_read_yet() {
    let mut h = Hands::new();
    h.send(1.0, ON);
    h.rig.control.push(ControlMsg::InputGone(0)).unwrap();
    assert!(gone(&mut h));
    // 블록을 넘어 미뤄 둔 것도 버린다
    h.send(12.0, ON);
    h.turn();
    h.rig.control.push(ControlMsg::InputGone(0)).unwrap();
    assert!(gone(&mut h));
}

#[test]
fn a_key_after_the_block_began_waits_for_the_next_one() {
    let mut h = Hands::new();
    h.send(12.0, ON);
    assert!(h.turn().iter().all(|s| *s == 0.0));
    assert_eq!(h.turn().iter().position(|s| *s != 0.0), Some(96));
    let live = h.rig.core.stats.live.max().as_secs_f64() * 1e3;
    assert!((live - 35.0).abs() < 0.1, "{live}");
}

#[test]
fn blocks_longer_than_the_engine_keep_the_delay_steady() {
    const FRAMES: usize = 1920; // 192kHz에서 10ms
    for at in [0, 500, 895, 1023, 1024, 1500, 1919] {
        let mut r = rig(192_000, 124.0);
        let mut out = vec![0.0; FRAMES * 2];
        let mut block = |r: &mut Rig, n: i64| {
            let start = Qpc(n * BLOCK_NS);
            r.core.fill(&mut out, 2, BlockTime { start, heard: None });
            out.chunks_exact(2).position(|f| f[0] != 0.0)
        };
        assert_eq!(block(&mut r, 1), None);
        let msg = MidiMsg {
            at: Qpc(BLOCK_NS).plus_frames(at, 192_000),
            bytes: ON,
        };
        r.keys.push(msg).unwrap();
        let found = block(&mut r, 2).unwrap() as i64;
        assert!((found - at).abs() <= 1, "{at} -> {found}");
    }
}

#[test]
fn whatever_is_played_ends_in_silence() {
    for seed in 1..=300u64 {
        let mut h = Hands::new();
        let (mut x, mut held) = (seed.wrapping_mul(0x9e37_79b9_7f4a_7c15), Vec::new());
        let mut dice = |sides: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % sides
        };
        for _ in 0..60 {
            let mut ms = 0.0;
            for _ in 0..dice(6) {
                ms += dice(5) as f64; // 같은 때에 겹치기도 하고 블록을 넘기도 한다
                if dice(3) > 0 {
                    let key = 60 + dice(4) as u8;
                    held.push(key);
                    h.send(ms, [0x90, key, 100]);
                } else if let Some(key) = held.pop() {
                    h.send(ms, [0x80, key, 0]);
                }
            }
            match dice(40) {
                0 => h.rig.control.push(ControlMsg::Panic).unwrap(),
                1 => h.rig.control.push(ControlMsg::InputGone(0)).unwrap(),
                2 => h.send(ms, [0xb0, 123, 0]),
                3 => h.block += 3,
                _ => {}
            }
            h.turn();
            h.block += 2; // 블록을 넘긴 것이 다음 것과 뒤섞이지 않게 한다
            h.turn();
        }
        for key in held {
            h.send(0.0, [0x80, key, 0]);
        }
        h.turn();
        assert!(h.silent_after_fade(), "{seed}");
        assert_eq!(h.notes(), 0, "{seed}");
    }
}
