//! 합격 기준 2와 6. 장치가 늦거나 사라졌을 때 루프가 어떻게 되는지 본다.

mod common;

use common::{FakePort, Rig, click, four_on_the_floor, samplers};
use std::time::Duration;
use tunedora_engine::TransportCmd;
use tunedora_engine::device::{Exit, Lost, OutputPort, run};

fn rig() -> Rig {
    let mut r = Rig::new(&four_on_the_floor(124.0), 48_000, samplers());
    r = r.with_sound(5, &click(48_000)).ready();
    r.transport(TransportCmd::Play);
    r
}

/// 준비하느라 만든 블록은 빼고 센다
struct Ran {
    exit: Exit,
    rig: Rig,
    blocks: u64,
}

fn play(port: &mut FakePort) -> Ran {
    let mut rig = rig();
    let before = rig.meters.blocks();
    let exit = run(port, &mut rig.core);
    let blocks = rig.meters.blocks() - before;
    Ran { exit, rig, blocks }
}

#[test]
fn a_quiet_run_has_no_underruns() {
    let mut port = FakePort::new(6000);
    let Ran {
        exit,
        rig: r,
        blocks,
    } = play(&mut port);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!((r.meters.underruns(), r.core.stats.late_blocks), (0, 0));
    assert_eq!(blocks, 6000);
    assert!(r.core.stats.wake.max() < Duration::from_millis(1));
}

#[test]
fn skipped_and_late_writes_are_counted_once_each() {
    let mut port = FakePort::new(600);
    port.skip = vec![200, 300];
    assert_eq!(play(&mut port).rig.meters.underruns(), 2);

    let mut port = FakePort::new(600);
    port.late = vec![(200, 14), (400, 14)];
    let r = play(&mut port).rig;
    assert_eq!(r.meters.underruns(), 2);
    assert_eq!(r.core.stats.late_blocks, 2);
}

#[test]
fn a_little_late_is_late_but_not_broken() {
    let mut port = FakePort::new(600);
    port.late = vec![(200, 9)];
    let r = play(&mut port).rig;
    assert_eq!((r.meters.underruns(), r.core.stats.late_blocks), (0, 1));
}

#[test]
fn a_block_thrown_away_by_windows_is_not_our_underrun() {
    let mut port = FakePort::new(600);
    port.drop = vec![200, 400];
    let r = play(&mut port).rig;
    assert_eq!((r.meters.underruns(), r.meters.drops()), (0, 2));
}

#[test]
fn a_spare_block_hides_a_late_one() {
    let mut port = FakePort::new(600);
    port.spare = 1;
    port.late = vec![(200, 14), (400, 14)];
    let r = play(&mut port).rig;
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
    assert_eq!(play(&mut port).exit, Exit::TimedOut);
}

#[test]
fn a_lost_device_gives_the_engine_back() {
    let mut port = FakePort::new(u64::MAX);
    port.lost_at = 50;
    let Ran { exit, mut rig, .. } = play(&mut port);
    assert_eq!(exit, Exit::Lost(Lost(-1)));
    // 더 만들 블록이 없으니 재생 중이라고 하지 않는다
    assert_eq!((rig.meters.playing(), rig.meters.notes()), (false, 0));
    // 같은 엔진으로 다른 장치에서 이어 튼다
    let mut port = FakePort::new(10);
    assert_eq!(run(&mut port, &mut rig.core), Exit::Stopped);
}
