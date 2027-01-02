//! 장치 루프 안에서 할당하거나 해제한 횟수를 센다.

mod common;

use common::{FakePort, Rig, click, four_on_the_floor, samplers};
use tunedora_base::midi::MidiMsg;
use tunedora_base::rt::{CheckedAlloc, violations};
use tunedora_engine::device::{Exit, run};
use tunedora_engine::{ControlMsg, TransportCmd};
use tunedora_model::ChannelId;

#[global_allocator]
static ALLOC: CheckedAlloc = CheckedAlloc;

#[test]
fn the_loop_never_allocates() {
    let mut r = Rig::new(&four_on_the_floor(173.0), 48_000, samplers());
    r = r.with_sound(5, &click(48_000)).ready();
    r.send(ControlMsg::Keys(Some(ChannelId(10))));
    let (mut conductor, mut keys) = (r.conductor, r.keys);
    let mut port = FakePort::new(4000);
    port.skip = vec![900];
    port.late = vec![(1200, 14)];
    port.before_write = Box::new(move |n, now| {
        // 가짜 메인과 가짜 건반. 큐가 차면 그냥 버린다
        match n % 400 {
            0 => conductor.transport(TransportCmd::Play),
            250 => conductor.transport(TransportCmd::Stop),
            300 => conductor.send(ControlMsg::Panic),
            350 => conductor.send(ControlMsg::InputGone(0)),
            _ => {}
        }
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
    assert!(r.core.stats.live.count() > 1000);
}
