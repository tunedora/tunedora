//! 합격 기준 2와 6. 장치가 늦거나 사라졌을 때 루프가 어떻게 되는지 본다.

mod common;

use common::{FakePort, rig};
use std::time::Duration;
use tunedora_engine::device::{Exit, Lost, OutputPort, run};
use tunedora_engine::{ControlMsg, TransportCmd};

fn play(port: &mut FakePort) -> (Exit, common::Rig) {
    let mut r = rig(48_000, 124.0);
    r.control
        .push(ControlMsg::Transport(TransportCmd::Play))
        .unwrap();
    (run(port, &mut r.core), r)
}

#[test]
fn a_quiet_run_has_no_underruns() {
    let mut port = FakePort::new(6000);
    let (exit, r) = play(&mut port);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!((r.meters.underruns(), r.core.stats.late_blocks), (0, 0));
    assert_eq!(r.meters.blocks(), 6000);
    assert!(r.core.stats.wake.max() < Duration::from_millis(1));
}

#[test]
fn skipped_and_late_writes_are_counted_once_each() {
    let mut port = FakePort::new(600);
    port.skip = vec![200, 300];
    assert_eq!(play(&mut port).1.meters.underruns(), 2);

    let mut port = FakePort::new(600);
    port.late = vec![(200, 14), (400, 14)];
    let (_, r) = play(&mut port);
    assert_eq!(r.meters.underruns(), 2);
    assert_eq!(r.core.stats.late_blocks, 2);
}

#[test]
fn a_little_late_is_late_but_not_broken() {
    let mut port = FakePort::new(600);
    port.late = vec![(200, 9)];
    let (_, r) = play(&mut port);
    assert_eq!((r.meters.underruns(), r.core.stats.late_blocks), (0, 1));
}

#[test]
fn a_block_thrown_away_by_windows_is_not_our_underrun() {
    let mut port = FakePort::new(600);
    port.drop = vec![200, 400];
    let (_, r) = play(&mut port);
    assert_eq!((r.meters.underruns(), r.meters.drops()), (0, 2));
}

#[test]
fn a_spare_block_hides_a_late_one() {
    let mut port = FakePort::new(600);
    port.spare = 1;
    port.late = vec![(200, 14), (400, 14)];
    let (_, r) = play(&mut port);
    assert_eq!(r.meters.underruns(), 0);
    assert_eq!(port.padding().unwrap(), 960);
}

#[test]
fn being_late_once_does_not_add_delay_for_good() {
    let waiting = |late: Vec<(u64, i64)>| {
        let mut port = FakePort::new(600);
        port.late = late;
        play(&mut port);
        port.padding().unwrap()
    };
    assert_eq!(waiting(vec![]), waiting(vec![(200, 14)]));
}

#[test]
fn a_silent_device_ends_the_loop() {
    let mut port = FakePort::new(u64::MAX);
    port.silent_from = 50;
    assert_eq!(play(&mut port).0, Exit::TimedOut);
}

#[test]
fn a_lost_device_gives_the_engine_back() {
    let mut port = FakePort::new(u64::MAX);
    port.lost_at = 50;
    let (exit, mut r) = play(&mut port);
    assert_eq!(exit, Exit::Lost(Lost(-1)));
    assert_eq!((r.meters.playing(), r.meters.notes()), (false, 0));
    // 다른 장치로 옮기면 처음부터 다시 튼다
    r.core.move_to(48_000);
    let mut port = FakePort::new(10);
    let meters = std::sync::Arc::clone(&r.meters);
    port.before_write = Box::new(move |n, _| assert_eq!(meters.playing(), n > 0));
    assert_eq!(run(&mut port, &mut r.core), Exit::Stopped);
    assert_eq!(port.heard[0], 1.0);
}
