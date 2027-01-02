//! 부품을 만져 보는 창. `cargo run --release -p tunedora-ui --example gallery`
//!
//! `-- --shot FILE SCALE`을 붙이면 창 없이 그려서 BMP로 적는다.

#![allow(
    clippy::needless_range_loop,
    clippy::type_complexity,
    reason = "보여 주는 것이라 짧게 적는다"
)]

use std::time::Instant;
use tunedora_platform::screen::{
    App, Color, Event, Fonts, Next, Offscreen, Options, Point, Rect, Scene, Window, run,
};
use tunedora_ui::kit::{
    Clip, ClipAct, Id, Inside, Kit, Knob, Look, Part, Step, StepAct, Turn, Ui, theme,
};

const COLORS: [Color; 4] = [
    Color::rgb(0xd9a441),
    Color::rgb(0x4fb3a9),
    Color::rgb(0x9a7fd1),
    Color::rgb(0x6fa8dc),
];
const ROWS: [&str; 3] = ["Kick", "Clap", "Hat"];
/// 한 박의 너비
const BEAT: f32 = 22.0;
const LANE: f32 = 56.0;

struct Placed {
    name: String,
    at: f32,
    len: f32,
    lane: usize,
    wave: bool,
}

struct Gallery {
    playing: bool,
    began: Instant,
    knobs: [f64; 4],
    steps: [[Option<f32>; 16]; 3],
    clips: Vec<Placed>,
    picked: Option<usize>,
    /// 끄는 동안의 자리
    ghost: Option<(usize, f32, f32, usize)>,
    wave: Vec<f32>,
    painted: u64,
}

fn show_hz(v: f64) -> String {
    let hz = 20.0 * 1000f64.powf(v);
    if hz < 1000.0 {
        format!("{hz:.0} Hz")
    } else {
        format!("{:.2} kHz", hz / 1000.0)
    }
}

fn show_db(v: f64) -> String {
    format!("{v:.1} dB")
}

fn show_pan(v: f64) -> String {
    match (v * 100.0).round() {
        0.0 => "C".into(),
        v if v < 0.0 => format!("{:.0} L", -v),
        v => format!("{v:.0} R"),
    }
}

impl Gallery {
    fn new() -> Self {
        let mut steps = [[None; 16]; 3];
        for n in 0..16 {
            steps[0][n] = (n % 4 == 0).then_some(1.0);
            steps[1][n] = (n % 8 == 4).then_some(0.8);
            steps[2][n] = (n % 4 == 2).then_some(0.5);
        }
        let clip = |name: &str, at, len, lane, wave| Placed {
            name: name.into(),
            at,
            len,
            lane,
            wave,
        };
        Self {
            playing: false,
            began: Instant::now(),
            knobs: [0.62, 0.0, -6.0, 0.3],
            steps,
            clips: vec![
                clip("킥 Kick", 0.0, 8.0, 0, false),
                clip("킥 Kick 2", 9.0, 7.0, 0, false),
                clip("Vocal Chop", 4.0, 12.0, 1, true),
            ],
            picked: None,
            ghost: None,
            wave: (0..200)
                .map(|n| {
                    let n = n as f32;
                    (n * 0.07).sin().abs() * (0.4 + 0.6 * (n * 0.9).sin().abs())
                })
                .collect(),
            painted: 0,
        }
    }

    fn view(&mut self, ui: &mut Ui, size: (f32, f32)) {
        let mut all = Rect::new(0.0, 0.0, size.0, size.1);
        let mut top = all.cut_top(52.0);
        ui.scene
            .fill(Rect::new(0.0, 51.0, size.0, 1.0), 0.0, theme::G3);
        top.cut_left(18.0);
        let title = top.cut_left(140.0);
        ui.label("Tunedora Kit", title, theme::TITLE, theme::G9);
        let mut button = |width: f32| {
            let r = top.cut_left(width);
            top.cut_left(8.0);
            Rect::new(r.x, r.y + 11.0, r.w, 30.0)
        };
        let look = if self.playing { Look::On } else { Look::Plain };
        if ui.button(Id::new("play"), button(64.0), "Play", look) {
            self.playing = !self.playing;
            self.began = Instant::now();
        }
        if ui.button(Id::new("reset"), button(64.0), "Reset", Look::Quiet) {
            *self = Self::new();
        }
        let count = top.cut_right(160.0);
        let painted = format!("Painted {}", self.painted);
        ui.label(&painted, count, theme::VALUE, theme::G6);

        all.cut_left(18.0);
        all.cut_right(18.0);
        all.cut_top(14.0);
        self.knobs(ui, all.cut_top(84.0));
        all.cut_top(14.0);
        self.steps(ui, all.cut_top(ROWS.len() as f32 * 34.0));
        all.cut_top(18.0);
        self.name(ui, all.cut_top(30.0));
        all.cut_top(10.0);
        self.lanes(ui, all.cut_top(LANE * 2.0 + 8.0));
    }

    fn knobs(&mut self, ui: &mut Ui, mut row: Rect) {
        let spec: [(&str, f64, f64, f64, &dyn Fn(f64) -> String); 4] = [
            ("Cutoff", 0.0, 1.0, 1.0, &show_hz),
            ("Pan", -1.0, 1.0, 0.0, &show_pan),
            ("Volume", -60.0, 12.0, 0.0, &show_db),
            ("Drive", 0.0, 1.0, 0.0, &|v| format!("{:.0}%", v * 100.0)),
        ];
        for (n, (name, min, max, default, show)) in spec.into_iter().enumerate() {
            let rect = row.cut_left(68.0);
            row.cut_left(8.0);
            let value = self.knobs[n];
            let knob = Knob {
                name,
                value,
                min,
                max,
                default,
                show,
            };
            match ui.knob(Id::new(("knob", n)), rect, &knob) {
                Turn::Moving(v) | Turn::Done(v) => self.knobs[n] = v,
                Turn::Still | Turn::Cancelled => {}
            }
        }
    }

    fn steps(&mut self, ui: &mut Ui, mut all: Rect) {
        let beat = self.began.elapsed().as_secs_f32() * 124.0 / 60.0;
        let now = self.playing.then_some((beat * 4.0) as usize % 16);
        for (row, name) in ROWS.into_iter().enumerate() {
            let mut line = all.cut_top(34.0);
            line.cut_bottom(6.0);
            ui.label(name, line.cut_left(70.0), theme::BODY, theme::G8);
            for n in 0..16 {
                let cell = line.cut_left(28.0);
                line.cut_left(if n % 4 == 3 { 10.0 } else { 4.0 });
                let step = Step {
                    vel: self.steps[row][n],
                    color: COLORS[row],
                    playing: now == Some(n),
                    strong: n % 4 == 0,
                };
                let id = Id::new(("step", row, n));
                let name = format!("{name} {}", n + 1);
                match ui.step(id, Id::new(("row", row)), cell, &name, &step) {
                    StepAct::None => {}
                    StepAct::Set(v) => self.steps[row][n] = Some(v),
                    StepAct::Clear => self.steps[row][n] = None,
                }
            }
        }
    }

    fn name(&mut self, ui: &mut Ui, mut row: Rect) {
        ui.label("Name", row.cut_left(70.0), theme::BODY, theme::G7);
        let Some(clip) = self.picked.and_then(|n| self.clips.get_mut(n)) else {
            ui.label("Pick a clip to rename it", row, theme::BODY, theme::G6);
            return;
        };
        let id = Id::new(("name", self.picked));
        if let Some(name) = ui.text_box(id, row.cut_left(260.0), "Name", &clip.name) {
            clip.name = name;
        }
    }

    fn lanes(&mut self, ui: &mut Ui, all: Rect) {
        for lane in 0..2 {
            let y = all.y + lane as f32 * (LANE + 8.0);
            ui.scene
                .fill(Rect::new(all.x, y, all.w, LANE), 4.0, theme::G0);
        }
        for n in 0..=(all.w / (BEAT * 4.0)) as usize {
            let x = all.x + n as f32 * BEAT * 4.0;
            ui.scene
                .fill(Rect::new(x, all.y, 1.0, all.h), 0.0, theme::G3);
        }
        let notes: Vec<(f32, f32, f32)> = (0..8).map(|n| (n as f32 / 8.0, 0.06, 0.5)).collect();
        for n in 0..self.clips.len() {
            let c = &self.clips[n];
            let (mut at, mut len, mut lane) = (c.at, c.len, c.lane);
            if let Some((who, a, l, k)) = self.ghost.filter(|g| g.0 == n) {
                debug_assert_eq!(who, n);
                (at, len, lane) = (a, l, k);
            }
            let rect = Rect::new(
                all.x + at * BEAT,
                all.y + lane as f32 * (LANE + 8.0) + 2.0,
                len * BEAT - 1.0,
                LANE - 4.0,
            );
            let clip = Clip {
                name: &c.name,
                color: COLORS[n],
                inside: if c.wave {
                    Inside::Wave(&self.wave)
                } else {
                    Inside::Notes(&notes)
                },
                selected: self.picked == Some(n),
                muted: false,
            };
            let moved = |part, dx: f32, dy: f32| {
                let beats = (dx / BEAT).round();
                match part {
                    Part::Body => {
                        let down = (dy / (LANE + 8.0)).round() as isize;
                        let lane = c.lane.saturating_add_signed(down).min(1);
                        ((c.at + beats).max(0.0), c.len, lane)
                    }
                    Part::Start => {
                        let by = beats.clamp(-c.at, c.len - 1.0);
                        (c.at + by, c.len - by, c.lane)
                    }
                    Part::End => (c.at, (c.len + beats).max(1.0), c.lane),
                }
            };
            match ui.clip(Id::new(("clip", n)), rect, &clip) {
                ClipAct::Pick(_) | ClipAct::Open => self.picked = Some(n),
                ClipAct::Drag(part, dx, dy) => {
                    let (at, len, lane) = moved(part, dx, dy);
                    self.ghost = Some((n, at, len, lane));
                }
                ClipAct::Drop(part, dx, dy) => {
                    let (at, len, lane) = moved(part, dx, dy);
                    let c = &mut self.clips[n];
                    (c.at, c.len, c.lane) = (at, len, lane);
                    self.ghost = None;
                }
                ClipAct::Cancel => self.ghost = None,
                ClipAct::None | ClipAct::Delete => {}
            }
        }
        if self.playing {
            let beat = self.began.elapsed().as_secs_f32() * 124.0 / 60.0;
            let x = all.x + beat * BEAT % all.w;
            let (top, bottom) = (all.y, all.bottom());
            ui.scene.line(
                [(x, top), (x, bottom)].map(|(x, y)| Point { x, y }),
                1.5,
                theme::PLAY,
            );
        }
    }
}

struct Show {
    kit: Kit,
    gallery: Gallery,
}

impl App for Show {
    fn update(
        &mut self,
        window: &Window,
        fonts: &mut Fonts,
        scene: &mut Scene,
        event: Option<&Event>,
    ) -> Next {
        if event == Some(&Event::Close) {
            window.close();
        }
        // 이것을 적는 일 때문에 다시 그리지는 않게, 사건이 있을 때만 새로 읽는다
        if event.is_some() {
            self.gallery.painted = window.painted();
        }
        let (gallery, size) = (&mut self.gallery, window.size());
        self.kit
            .run_in(window, fonts, scene, event, |ui| gallery.view(ui, size));
        if self.gallery.playing {
            Next::EveryFrame
        } else {
            Next::Wait
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, file, scale] = &args[..]
        && flag == "--shot"
    {
        return shot(file, scale.parse().expect("배율"));
    }
    let options = Options {
        title: "Tunedora Kit",
        size: (760.0, 480.0),
        background: theme::G1,
        typeface: theme::TYPEFACE,
        visible: true,
    };
    let show = Show {
        kit: Kit::default(),
        gallery: Gallery::new(),
    };
    run(&options, Box::new(show)).expect("창을 연다");
}

/// 창 없이 그려 본다
fn shot(file: &str, scale: f32) {
    let size = (760.0, 480.0);
    let pixels = ((size.0 * scale) as u32, (size.1 * scale) as u32);
    let (mut fonts, mut scene) = (
        Fonts::new(&theme::TYPEFACE).expect("글꼴"),
        Scene::new(theme::G1),
    );
    let (mut kit, mut gallery) = (Kit::default(), Gallery::new());
    gallery.picked = Some(2);
    let mut play = |event: Option<&Event>| {
        scene.clear();
        let mods = Default::default();
        kit.run(&mut fonts, &mut scene, event, mods, |ui| {
            gallery.view(ui, size);
        });
    };
    // 이름을 고치는 중에 한글을 조합하고, 마우스는 노브 위에 있다
    let at = Point { x: 120.0, y: 286.0 };
    let button = tunedora_platform::screen::Button::Left;
    play(None);
    play(Some(&Event::Press {
        button,
        at,
        clicks: 1,
    }));
    play(Some(&Event::Release { button, at }));
    play(Some(&Event::Text("보컬".into())));
    play(Some(&Event::Compose {
        text: "찹".into(),
        caret: 3,
    }));
    play(Some(&Event::Move(Point { x: 50.0, y: 100.0 })));
    play(None);
    let mut sheet = Offscreen::new(pixels, scale).expect("종이");
    sheet.paint(&scene).expect("그린다");
    let found = sheet.pixels().expect("읽는다");
    // 24비트 BMP. 아래 줄부터 적고, 줄마다 4바이트에 맞춘다
    let (w, h) = (pixels.0 as usize, pixels.1 as usize);
    let row = (w * 3).next_multiple_of(4);
    let mut out = b"BM".to_vec();
    for v in [54 + row * h, 0, 54, 40, w, h] {
        out.extend((v as u32).to_le_bytes());
    }
    out.extend([1, 0, 24, 0]);
    out.extend([0; 24]);
    for y in (0..h).rev() {
        let line = &found[y * w..(y + 1) * w];
        out.extend(line.iter().flat_map(|c| [c.0[2], c.0[1], c.0[0]]));
        out.resize(out.len() + row - w * 3, 0);
    }
    std::fs::write(file, out).expect("적는다");
}
