//! 건반으로 치기. 누르고 떼고, 누른 채 정지와 패닉, 미디 입력이 사라지기.

mod common;

use common::{Playback, Rig, SamplePlayer, asset, song, steady};
use tunedora_base::Qpc;
use tunedora_base::midi::MidiMsg;
use tunedora_engine::{ControlMsg, Plugged, TransportCmd};
use tunedora_model::{ChannelId, Project};

const BLOCK_NS: i64 = 10_000_000;

struct Hands {
    rig: Rig,
    block: i64,
}

/// 누르는 동안 이어지는 소리를 내는 채널 둘. 둘째에는 박마다 치는 패턴이 있다
fn two_channels() -> Project {
    let channel =
        |id| format!(r#"{{"id":{id},"name":"c","out":1,"source":{{"kind":"sample","asset":5}}}}"#);
    let rest = format!(
        r#","assets":[{}],"channels":[{},{}],
        "patterns":[{{"id":20,"name":"p","len":40320,"parts":[{{"id":11,"notes":[
            {{"id":1,"at":0,"len":20000,"key":60,"vel":0.5}}]}}]}}]"#,
        asset(5),
        channel(10),
        channel(11)
    );
    song(124.0, "", &rest)
}

impl Hands {
    fn new() -> Self {
        let make = |_: &_, sound: Option<&_>, rate| {
            let sound = std::sync::Arc::clone(sound?);
            Some(Plugged::new(SamplePlayer::new(
                sound,
                Playback::Loop,
                60,
                rate,
            )))
        };
        let mut rig = Rig::new(&two_channels(), 48_000, Box::new(make));
        rig = rig.with_sound(5, &steady(48_000, 64, 1.0));
        rig.now = Qpc(0);
        rig = rig.ready();
        rig.send(ControlMsg::Keys(Some(ChannelId(10))));
        // 블록이 딱 떨어지는 때부터 센다
        let block = rig.now.0 / BLOCK_NS + 1;
        let mut hands = Self { rig, block };
        hands.turn();
        hands
    }

    /// 지난 블록이 시작하고 `ms` 뒤에 들어온 것으로 한다
    fn send(&mut self, ms: f64, bytes: [u8; 3]) {
        let at = Qpc((self.block - 1) * BLOCK_NS + (ms * 1e6) as i64);
        self.rig.keys.push(MidiMsg { at, bytes }).unwrap();
    }

    fn turn(&mut self) -> Vec<f32> {
        self.rig.now = Qpc(self.block * BLOCK_NS);
        self.block += 1;
        self.rig.block(480)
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
    h.rig.transport(TransportCmd::Mode(common::PATTERN));
    h.rig.transport(TransportCmd::Play);
    h.send(0.0, ON);
    h.turn();
    assert_eq!(h.notes(), 2);
    // 일시정지한 다음의 정지는 처음 누른 것이라 건반을 끄지 않는다
    for cmd in [TransportCmd::Pause, TransportCmd::Stop] {
        h.rig.transport(cmd);
        assert!(h.turn().iter().all(|s| *s != 0.0));
        assert_eq!(h.notes(), 1);
    }
    h.rig.send(ControlMsg::Panic);
    assert!(h.silent_after_fade());
    assert_eq!(h.notes(), 0);
    // 패닉 뒤에도 칠 수 있다
    h.turn();
    h.send(0.0, ON);
    assert!(h.turn().iter().all(|s| *s == 1.0));
}

#[test]
fn letting_go_after_choosing_another_channel() {
    let mut h = Hands::new();
    h.send(0.0, ON);
    h.turn();
    h.rig.send(ControlMsg::Keys(Some(ChannelId(11))));
    h.send(0.0, ON);
    h.turn();
    assert_eq!(h.notes(), 2);
    h.send(0.0, OFF);
    h.send(0.0, OFF);
    h.turn();
    assert_eq!(h.notes(), 0);
    assert!(h.silent_after_fade());
}

#[test]
fn unplugging_the_keyboard_releases_its_keys() {
    let mut h = Hands::new();
    for key in 60..70 {
        h.send(0.0, [0x90, key, 100]);
    }
    h.turn();
    assert_eq!(h.notes(), 10);
    h.rig.send(ControlMsg::InputGone(1));
    h.turn();
    assert_eq!(h.notes(), 10);
    h.rig.send(ControlMsg::InputGone(0));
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
    h.rig.send(ControlMsg::Panic);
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
    h.rig.send(ControlMsg::InputGone(0));
    assert!(gone(&mut h));
    // 블록을 넘어 미뤄 둔 것도 버린다
    h.send(12.0, ON);
    h.turn();
    h.rig.send(ControlMsg::InputGone(0));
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
        let mut h = Hands::new();
        h.rig.now = Qpc(1000 * BLOCK_NS);
        h.rig.rate = 48_000;
        let found = |r: &mut Rig| r.block(FRAMES).iter().position(|s| *s != 0.0);
        assert_eq!(found(&mut h.rig), None);
        let begun = h.rig.now.plus_frames(at - FRAMES as i64, 48_000);
        let msg = MidiMsg {
            at: begun,
            bytes: ON,
        };
        h.rig.keys.push(msg).unwrap();
        let found = found(&mut h.rig).unwrap() as i64;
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
                0 => h.rig.send(ControlMsg::Panic),
                1 => h.rig.send(ControlMsg::InputGone(0)),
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
