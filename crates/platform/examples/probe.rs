//! 장치가 이벤트와 재생 위치를 어떻게 주는지 적는다. 쓰기를 일부러 거르고 늦춰 본다.
//!
//! cargo run --release -p tunedora-platform --example probe -- default 200,300 400

use std::time::Duration;
use tunedora_platform::audio::{Com, Output, Period, Wake};
use tunedora_platform::{event::Event, now, thread::RealtimeThread};

fn main() -> windows_core::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize| args.get(n).map_or("", String::as_str);
    let list = |s: &str| {
        s.split(',')
            .filter_map(|n| n.parse().ok())
            .collect::<Vec<usize>>()
    };
    let want = match arg(0) {
        "min" => Period::Min,
        s => s.parse().map_or(Period::Default, Period::Near),
    };
    let (skip, late) = (list(arg(1)), list(arg(2)));
    let _com = Com::enter()?;
    let mut out = Output::open(want, true)?;
    eprintln!(
        "{} {}Hz {}ch {:?} period {} buffer {}",
        out.name, out.rate, out.channels, out.periods, out.period, out.buffer
    );
    let stop = Event::new()?;
    let rt = RealtimeThread::enter();
    eprintln!("mmcss {}", rt.has_priority());
    let (period, channels) = (out.period, out.channels as usize);
    let mut log = Vec::with_capacity(4096);
    let (mut written, mut phase) = (i64::from(period), 0.0f32);
    out.start(out.period)?;
    for n in 0..600 {
        if out.wait(&stop, Duration::from_millis(500))? != Wake::Ready {
            break;
        }
        let wake = now();
        let padding = out.padding()?;
        let played = out.played();
        if late.contains(&n) {
            std::thread::sleep(Duration::from_millis(
                u64::from(period) * 1400 / u64::from(out.rate),
            ));
        }
        if !skip.contains(&n) {
            let step = std::f32::consts::TAU * 220.0 / out.rate as f32;
            out.write(period, |buf| {
                for frame in buf.chunks_exact_mut(channels) {
                    phase = (phase + step) % std::f32::consts::TAU;
                    frame.fill(phase.sin() * 0.01);
                }
            })?;
            written += i64::from(period);
        }
        log.push((n, wake, padding, played, now(), written));
    }
    drop((rt, out));
    let zero = log[0].1;
    println!("n,wake_ms,padding,played,played_age_ms,zero_ms,done_ms,written");
    for (n, wake, padding, played, done, written) in log {
        let ms = |t: tunedora_base::Qpc| (t.0 - zero.0) as f64 / 1e6;
        let (p, age, z) = played.map_or((f64::NAN, f64::NAN, f64::NAN), |p| {
            let rate = 48_000.0;
            (
                p.frames,
                ms(wake) - ms(p.at),
                ms(p.at) - p.frames / rate * 1e3,
            )
        });
        println!(
            "{n},{:.3},{padding},{p:.1},{age:.3},{z:.3},{:.3},{written}",
            ms(wake),
            ms(done)
        );
    }
    Ok(())
}
