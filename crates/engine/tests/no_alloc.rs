//! 합격 기준 7. 장치 루프 안에서 할당하거나 해제한 횟수를 센다.

mod common;

use common::{FakePort, rig};
use tunedora_base::midi::MidiMsg;
use tunedora_base::rt::{CheckedAlloc, violations};
use tunedora_engine::device::{Exit, run};
use tunedora_engine::{ControlMsg, TransportCmd};

#[global_allocator]
static ALLOC: CheckedAlloc = CheckedAlloc;

#[test]
fn the_loop_never_allocates() {
    let mut r = rig(48_000, 173.0);
    let (mut control, mut keys) = (r.control, r.keys);
    let mut port = FakePort::new(4000);
    port.skip = vec![900];
    port.late = vec![(1200, 14)];
    port.before_write = Box::new(move |n, now| {
        // 가짜 메인과 가짜 건반. 큐가 차면 그냥 버린다
        let _ = match n % 400 {
            0 => control.push(ControlMsg::Transport(TransportCmd::Play)),
            250 => control.push(ControlMsg::Stop),
            300 => control.push(ControlMsg::Panic),
            350 => control.push(ControlMsg::InputGone(0)),
            _ => Ok(()),
        };
        for k in 0..n % 7 {
            let key = ((n * 13 + k) % 128) as u8;
            let on = (n + k) % 3 != 0;
            let bytes = [if on { 0x90 } else { 0x80 }, key, 90];
            let _ = keys.push(MidiMsg { at: now, bytes });
        }
    });
    let before = violations();
    assert_eq!(run(&mut port, &mut r.core), Exit::Stopped);
    assert_eq!(violations() - before, 0);
    assert!(r.meters.blocks() == 4000 && r.core.stats.live.count() > 1000);
}
