//! 무거운 화면을 그리는 데 걸리는 시간을 잰다. 창은 띄우지 않는다.
//! `cargo run --release -p tunedora-ui --example load`
//!
//! `-- --spin SECONDS`를 붙이면 그동안 쉬지 않고 1초에 60번 그린다. 소리에 주는 영향을 잴 때 쓴다.

use std::time::{Duration, Instant};
use tunedora_platform::screen::{Color, Fonts, Offscreen, Point, Rect, Scene};
use tunedora_ui::kit::{Clip, Id, Inside, Kit, theme};

const SIZE: (f32, f32) = (1920.0, 1080.0);
const COLOR: Color = Color::rgb(0x4fb3a9);

/// 노트 5,000개와 세기 막대 5,000개, 격자, 이름 500개
fn piano_roll(fonts: &mut Fonts, scene: &mut Scene, t: f32) {
    for n in 0..60 {
        let back = if n % 2 == 0 { theme::G1 } else { theme::G2 };
        scene.fill(Rect::new(0.0, n as f32 * 15.0, SIZE.0, 15.0), 0.0, back);
    }
    for n in 0..120 {
        let x = (n as f32 * 16.0 - t * 200.0).rem_euclid(SIZE.0);
        scene.fill(Rect::new(x, 0.0, 1.0, SIZE.1), 0.0, theme::G3);
    }
    for n in 0..5000u32 {
        let (x, y) = ((n * 7919 % 1900) as f32, (n * 104_729 % 60) as f32 * 15.0);
        let x = (x - t * 200.0).rem_euclid(SIZE.0);
        let note = Rect::new(x, y + 1.0, 8.0 + (n % 5) as f32 * 6.0, 13.0);
        scene.fill(note, 2.5, COLOR);
        scene.fill(
            Rect::new(x, 1080.0 - (n % 97) as f32, 3.0, 97.0),
            0.0,
            COLOR,
        );
        if n % 10 == 0 {
            let name = fonts.line(["C4", "D#5", "A3"][n as usize % 3], theme::SMALL, None);
            scene.text(&name, Point { x, y }, theme::G9);
        }
    }
}

/// 클립 300개. 100개는 파형이다
fn playlist(kit: &mut Kit, fonts: &mut Fonts, scene: &mut Scene, t: f32, wave: &[f32]) {
    let notes: Vec<(f32, f32, f32)> = (0..16).map(|n| (n as f32 / 16.0, 0.05, 0.5)).collect();
    kit.run(fonts, scene, None, Default::default(), |ui| {
        for n in 0..300usize {
            let (row, column) = (n / 15, n % 15);
            let x = (column as f32 * 128.0 - t * 100.0).rem_euclid(SIZE.0) - 60.0;
            let rect = Rect::new(x, row as f32 * 54.0, 124.0, 50.0);
            let name = ["킥", "보컬 찹", "Bass", "리드 2"][n % 4];
            let inside = if n % 3 == 0 {
                Inside::Wave(wave)
            } else {
                Inside::Notes(&notes)
            };
            let clip = Clip {
                name,
                color: COLOR,
                inside,
                selected: n == 7,
                muted: false,
            };
            ui.clip(Id::new(n), rect, &clip);
        }
    });
}

/// 미터 64개. `t`에 따라 높이만 달라진다
fn meters(scene: &mut Scene, t: f32) {
    for n in 0..64 {
        let x = 12.0 + n as f32 * 29.0;
        scene.fill(Rect::new(x, 100.0, 24.0, 800.0), 4.0, theme::G2);
        for side in 0..2 {
            let level = ((t * 7.0 + n as f32 * 1.3 + side as f32 * 0.4).sin() * 0.4 + 0.5) * 300.0;
            let bar = Rect::new(x + 4.0 + side as f32 * 9.0, 500.0 - level, 7.0, level);
            scene.fill(bar, 0.0, theme::PLAY);
        }
        scene.fill(Rect::new(x, 560.0, 24.0, 300.0), 4.0, theme::G3);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let spin: Option<f32> = match &args[..] {
        [flag, seconds] if flag == "--spin" => seconds.parse().ok(),
        _ => None,
    };
    let wave: Vec<f32> = (0..120).map(|n| (n as f32 * 0.3).sin().abs()).collect();
    let (mut fonts, mut kit) = (Fonts::new(&theme::TYPEFACE).expect("글꼴"), Kit::default());
    let mut scene = Scene::new(theme::G1);
    let names = [
        "노트 5,000개를 민다",
        "클립 300개를 민다",
        "미터 64개가 움직인다",
    ];
    let mut draw = |what: usize, scene: &mut Scene, fonts: &mut Fonts, t: f32| {
        scene.clear();
        match what {
            0 => piano_roll(fonts, scene, t),
            1 => playlist(&mut kit, fonts, scene, t, &wave),
            _ => meters(scene, t),
        }
    };
    if let Some(seconds) = spin {
        let mut sheet = Offscreen::new((1920, 1080), 1.0).expect("종이");
        let began = Instant::now();
        while began.elapsed().as_secs_f32() < seconds {
            let now = Instant::now();
            draw(0, &mut scene, &mut fonts, began.elapsed().as_secs_f32());
            sheet.paint(&scene).expect("그린다");
            sheet.finish().expect("기다린다");
            std::thread::sleep(Duration::from_millis(16).saturating_sub(now.elapsed()));
        }
        return;
    }
    println!(
        "{:<24}{:>10}{:>10}{:>10}{:>10}",
        "ms", "적기", "맡기기", "끝 p50", "끝 p99"
    );
    for (size, scale) in [((1920, 1080), 1.0), ((3840, 2160), 2.0)] {
        println!("{}x{}", size.0, size.1);
        for (what, name) in names.into_iter().enumerate() {
            let mut sheet = Offscreen::new(size, scale).expect("종이");
            let (mut build, mut submit, mut all) = (vec![], vec![], vec![]);
            for n in 0..200 {
                let began = Instant::now();
                draw(what, &mut scene, &mut fonts, n as f32 / 60.0);
                build.push(began.elapsed());
                sheet.paint(&scene).expect("그린다");
                submit.push(began.elapsed() - build[n]);
                sheet.finish().expect("기다린다");
                all.push(began.elapsed());
            }
            let at = |v: &mut Vec<Duration>, q: f32| {
                v.sort();
                v[(v.len() as f32 * q) as usize].as_secs_f32() * 1000.0
            };
            let (b, s) = (at(&mut build, 0.5), at(&mut submit, 0.5));
            let (mid, high) = (at(&mut all, 0.5), at(&mut all, 0.99));
            println!("  {name:<20}{b:>10.2}{s:>10.2}{mid:>10.2}{high:>10.2}");
        }
    }
}
