use crate::audio::Opened;
use std::time::Duration;
use tunedora_base::hist::Histogram;
use tunedora_base::rt::violations;
use tunedora_engine::beat::Tempo;
use tunedora_engine::{EngineCore, MeterBoard};

/// 처음 이만큼은 끊김을 따로 센다. 다른 앱이 함께 뜨는 때라 믿을 수 없다
pub const SETTLE: Duration = Duration::from_secs(10);

pub fn device(o: &Opened) -> String {
    let ms = |frames: u32| f64::from(frames) * 1e3 / f64::from(o.rate.max(1));
    format!(
        "{}\n  {} Hz, {} ch, Block {} ({:.1} ms)  [default {}, step {}, min {}, max {}]",
        o.name,
        o.rate,
        o.channels,
        o.period,
        ms(o.period),
        o.periods.default,
        o.periods.step,
        o.periods.min,
        o.periods.max
    )
}

pub fn status(m: &MeterBoard, tempo: Tempo) -> String {
    let state = if m.playing() { "Play" } else { "Stop" };
    format!(
        "{state}  {} BPM  Notes {}  Underruns {}",
        tempo.bpm(),
        m.notes(),
        m.underruns()
    )
}

/// 끝난 뒤에 잰 것을 모두 적는다. `settled`는 처음 몇 초까지의 끊김 수다
pub fn print(core: &EngineCore, m: &MeterBoard, settled: Option<u32>, midi_lost: u32) {
    let s = &core.stats;
    println!("{:<18}{:>10}{:>10}{:>10}", "ms", "p50", "p99.9", "max");
    for (name, h) in [
        ("Block time", &s.process),
        ("Wake-up delay", &s.wake),
        ("Clock call", &s.clock_call),
        ("Output latency", &s.output),
        ("Key to sound", &s.live),
    ] {
        row(name, h);
    }
    println!("{:<18}{:>10}", "Blocks", m.blocks());
    let after = settled.map_or_else(String::new, |early| {
        let rest = m.underruns() - early;
        format!("  (first 10 s: {early}, after: {rest})")
    });
    println!("{:<18}{:>10}{after}", "Underruns", m.underruns());
    println!("{:<18}{:>10}", "Late blocks", s.late_blocks);
    println!("{:<18}{:>10}", "Notes left", m.notes());
    println!("{:<18}{:>10}", "Notes dropped", m.dropped() + midi_lost);
    if cfg!(feature = "rt-check") {
        println!("{:<18}{:>10}", "Allocations", violations());
    }
    if m.no_priority() {
        println!("{:<18}{:>10}", "Priority", "normal");
    }
}

fn row(name: &str, h: &Histogram) {
    if h.count() == 0 {
        println!("{name:<18}{:>10}{:>10}{:>10}", "-", "-", "-");
        return;
    }
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    println!(
        "{name:<18}{:>10.3}{:>10.3}{:>10.3}",
        ms(h.quantile(0.5)),
        ms(h.quantile(0.999)),
        ms(h.max())
    );
}
