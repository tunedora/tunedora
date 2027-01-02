//! 부품을 이름으로 찾아 사람처럼 만진다. 창은 쓰지 않는다.

use tunedora_platform::screen::{
    Button, Event, Font, Fonts, Key, Mods, Point, Rect, Scene, Typeface, Weight,
};
use tunedora_ui::kit::{
    Clip, ClipAct, Id, Inside, Kit, Knob, Look, Node, Part, Step, StepAct, Turn, Ui, theme,
};

/// 화면 하나와 거기에 일어난 일
struct Desk<S> {
    kit: Kit,
    fonts: Fonts,
    scene: Scene,
    state: S,
    view: fn(&mut S, &mut Ui),
    mods: Mods,
}

impl<S> Desk<S> {
    fn new(state: S, view: fn(&mut S, &mut Ui)) -> Self {
        let mut desk = Self {
            kit: Kit::default(),
            fonts: Fonts::new(&theme::TYPEFACE).unwrap(),
            scene: Scene::new(theme::G1),
            state,
            view,
            mods: Mods::default(),
        };
        desk.pass(None);
        desk
    }

    fn pass(&mut self, event: Option<&Event>) {
        self.scene.clear();
        let (state, view) = (&mut self.state, self.view);
        let (fonts, scene) = (&mut self.fonts, &mut self.scene);
        self.kit
            .run(fonts, scene, event, self.mods, |ui| view(state, ui));
    }

    /// 창이 하는 대로 사건을 주고, 그리려고 한 번 더 부른다
    fn send(&mut self, event: Event) {
        self.pass(Some(&event));
        self.pass(None);
    }

    fn node(&self, name: &str) -> &Node {
        let found = self.kit.nodes().iter().find(|n| n.name == name);
        found.unwrap_or_else(|| panic!("{name}이 없다"))
    }

    fn middle(&self, name: &str) -> Point {
        self.node(name).rect.center()
    }

    fn press(&mut self, at: Point, clicks: u8) {
        let button = Button::Left;
        self.send(Event::Press { button, at, clicks });
    }

    fn release(&mut self, at: Point) {
        let button = Button::Left;
        self.send(Event::Release { button, at });
    }

    fn click(&mut self, name: &str) {
        let at = self.middle(name);
        self.press(at, 1);
        self.release(at);
    }

    fn key(&mut self, code: u16) {
        let key = Key { code, place: 0 };
        for down in [true, false] {
            let repeat = false;
            self.send(Event::Key { key, down, repeat });
        }
    }

    fn type_in(&mut self, text: &str) {
        self.send(Event::Text(text.into()));
    }

    fn compose(&mut self, text: &str) {
        let (text, caret) = (text.to_owned(), text.len());
        self.send(Event::Compose { text, caret });
    }
}

fn buttons(hits: &mut Vec<&'static str>, ui: &mut Ui) {
    for (n, name) in ["One", "Two", "Three"].into_iter().enumerate() {
        let rect = Rect::new(10.0 + 70.0 * n as f32, 10.0, 60.0, 30.0);
        if ui.button(Id::new(name), rect, name, Look::Plain) {
            hits.push(name);
        }
    }
}

#[test]
fn a_button_answers_once_per_click() {
    let mut d = Desk::new(vec![], buttons);
    d.click("Two");
    assert_eq!(d.state, ["Two"]);
    // 누른 채 밖으로 나가서 떼면 누르지 않은 것이다
    d.press(d.middle("One"), 1);
    d.release(Point { x: 400.0, y: 300.0 });
    d.press(d.middle("One"), 1);
    d.send(Event::Cancel);
    assert_eq!(d.state, ["Two"]);
}

#[test]
fn everything_can_be_reached_with_the_keyboard() {
    let mut d = Desk::new(vec![], buttons);
    for _ in 0..4 {
        d.key(Key::TAB);
        d.key(Key::ENTER);
    }
    d.mods.shift = true;
    d.key(Key::TAB);
    d.key(Key::SPACE);
    assert_eq!(d.state, ["One", "Two", "Three", "One", "Three"]);
}

#[derive(Default)]
struct Dial {
    value: f64,
    heard: Vec<Turn>,
}

fn dial(s: &mut Dial, ui: &mut Ui) {
    let knob = Knob {
        name: "Cutoff",
        value: s.value,
        min: 0.0,
        max: 100.0,
        default: 50.0,
        show: &|v| format!("{v:.0}"),
    };
    let turn = ui.knob(Id::new("cutoff"), Rect::new(10.0, 10.0, 64.0, 78.0), &knob);
    if turn != Turn::Still {
        s.heard.push(turn);
    }
    if let Turn::Done(v) = turn {
        s.value = v;
    }
}

#[test]
fn a_knob_turns_while_dragged_and_settles_when_let_go() {
    let mut d = Desk::new(Dial::default(), dial);
    let at = d.middle("Cutoff");
    d.press(at, 1);
    assert!(d.state.heard.is_empty() && !d.kit.wishes().grab);
    d.send(Event::Move(Point {
        y: at.y - 18.0,
        ..at
    }));
    // 끌기 시작하면 마우스를 잡아 두고, 그 뒤로는 움직인 만큼만 온다
    assert!(d.kit.wishes().grab);
    for _ in 0..4 {
        d.send(Event::Drag { dx: 0.0, dy: -18.0 });
    }
    d.release(at);
    let moving = d
        .state
        .heard
        .iter()
        .filter(|t| matches!(t, Turn::Moving(_)));
    assert!(moving.count() >= 5);
    let Some(Turn::Done(v)) = d.state.heard.last() else {
        panic!("{:?}", d.state.heard);
    };
    assert!((v - 50.0).abs() < 1e-6, "{v}");
    assert!(!d.kit.wishes().grab);
    assert_eq!(d.node("Cutoff").value, "50");
}

#[test]
fn a_knob_goes_fine_resets_and_gives_up() {
    let mut d = Desk::new(Dial::default(), dial);
    let at = d.middle("Cutoff");
    // 도중에 Shift를 누르면 그 자리에서부터 천천히 돈다
    d.press(at, 1);
    d.send(Event::Move(Point {
        y: at.y - 90.0,
        ..at
    }));
    d.mods.shift = true;
    d.send(Event::Drag { dx: 0.0, dy: -18.0 });
    d.release(at);
    assert!((d.state.value - 51.0).abs() < 1e-6, "{}", d.state.value);
    d.mods.shift = false;

    d.press(at, 1);
    d.send(Event::Move(Point {
        y: at.y + 50.0,
        ..at
    }));
    d.send(Event::Cancel);
    assert_eq!(d.state.heard.last(), Some(&Turn::Cancelled));
    assert!((d.state.value - 51.0).abs() < 1e-6);

    d.press(at, 2);
    d.release(at);
    assert_eq!(d.state.value, 50.0);
    d.send(Event::Wheel {
        at,
        dx: 0.0,
        dy: 1.0,
    });
    d.key(Key::UP);
    d.key(Key::DOWN);
    assert!((d.state.value - 52.0).abs() < 1e-6, "{}", d.state.value);
}

fn row(steps: &mut [Option<f32>; 8], ui: &mut Ui) {
    for (n, vel) in steps.iter_mut().enumerate() {
        let rect = Rect::new(10.0 + 30.0 * n as f32, 10.0, 26.0, 26.0);
        let step = Step {
            vel: *vel,
            color: theme::PLAY,
            playing: false,
            strong: n % 4 == 0,
        };
        let name = format!("{}", n + 1);
        match ui.step(Id::new(n), Id::new("row"), rect, &name, &step) {
            StepAct::None => {}
            StepAct::Set(v) => *vel = Some(v),
            StepAct::Clear => *vel = None,
        }
    }
}

/// 누른 채 휙 지나가도 사이의 칸이 빠지지 않는다. 처음 누른 칸이 찍을지 지울지를 정한다
#[test]
fn steps_are_painted_in_one_stroke() {
    let mut d = Desk::new([None; 8], row);
    let (one, seven) = (d.middle("1"), d.middle("7"));
    d.press(one, 1);
    d.send(Event::Move(seven));
    d.release(seven);
    let filled = |d: &Desk<[Option<f32>; 8]>| d.state.map(|s| s.is_some());
    assert_eq!(
        filled(&d),
        [true, true, true, true, true, true, true, false]
    );
    d.press(d.middle("6"), 1);
    d.send(Event::Move(d.middle("3")));
    d.send(Event::Move(d.middle("8"))); // 되돌아가며 빈 칸을 지나도 찍지 않는다
    d.release(d.middle("8"));
    assert_eq!(
        filled(&d),
        [true, true, false, false, false, false, false, false]
    );
}

#[test]
fn a_step_takes_its_strength_from_the_wheel() {
    let mut d = Desk::new([None; 8], row);
    d.click("1");
    let (at, dx) = (d.middle("1"), 0.0);
    d.send(Event::Wheel { at, dx, dy: -2.0 });
    assert!((d.state[0].unwrap() - 0.7).abs() < 1e-6);
    for _ in 0..40 {
        d.key(Key::DOWN);
    }
    // 아무리 줄여도 지워지지는 않는다
    assert!((d.state[0].unwrap() - 0.05).abs() < 1e-6);
    d.send(Event::Wheel {
        at: d.middle("2"),
        dx,
        dy: 1.0,
    });
    assert_eq!(d.state[1], None);
}

fn one_clip(acts: &mut (Rect, Vec<ClipAct>), ui: &mut Ui) {
    let clip = Clip {
        name: "Verse",
        color: theme::PLAY,
        inside: Inside::Empty,
        selected: false,
        muted: false,
    };
    let act = ui.clip(Id::new("clip"), acts.0, &clip);
    if act != ClipAct::None {
        acts.1.push(act);
    }
    // 끄는 동안 클립이 손을 따라간다
    if let ClipAct::Drag(Part::Body, dx, _) = act {
        acts.0.x = 100.0 + dx;
    }
}

#[test]
fn a_clip_knows_where_it_was_taken() {
    let rect = Rect::new(100.0, 10.0, 80.0, 50.0);
    for (x, part) in [
        (103.0, Part::Start),
        (140.0, Part::Body),
        (177.0, Part::End),
    ] {
        let mut d = Desk::new((rect, vec![]), one_clip);
        let at = Point { x, y: 30.0 };
        d.press(at, 1);
        // 조금 흔들린 것은 끌기가 아니다
        d.send(Event::Move(Point {
            x: x + 2.0,
            y: 30.0,
        }));
        assert_eq!(d.state.1, [ClipAct::Pick(false)]);
        for n in 1..=5 {
            d.send(Event::Move(Point {
                x: x + 20.0 * n as f32,
                y: 30.0,
            }));
        }
        d.release(Point {
            x: x + 100.0,
            y: 30.0,
        });
        assert_eq!(d.state.1.last(), Some(&ClipAct::Drop(part, 100.0, 0.0)));
    }
}

#[test]
fn a_clip_opens_cancels_and_deletes() {
    let rect = Rect::new(100.0, 10.0, 80.0, 50.0);
    let mut d = Desk::new((rect, vec![]), one_clip);
    let at = d.middle("Verse");
    d.press(at, 2);
    d.release(at);
    d.press(at, 1);
    d.send(Event::Move(Point {
        x: at.x + 30.0,
        ..at
    }));
    d.send(Event::Cancel);
    d.key(Key::DELETE);
    let acts = &d.state.1;
    assert_eq!(acts.first(), Some(&ClipAct::Open));
    assert!(acts.contains(&ClipAct::Cancel));
    assert_eq!(acts.last(), Some(&ClipAct::Delete));
}

fn named((name, count): &mut (String, usize), ui: &mut Ui) {
    let rect = Rect::new(10.0, 10.0, 160.0, 28.0);
    if let Some(new) = ui.text_box(Id::new("name"), rect, "Name", name) {
        *name = new;
        *count += 1;
    }
    let _ = ui.button(
        Id::new("other"),
        Rect::new(10.0, 60.0, 60.0, 28.0),
        "Other",
        Look::Plain,
    );
}

/// 빠르게 치다가 다른 데를 눌러도 글자가 사라지거나 쪼개지지 않는다
#[test]
fn hangul_survives_fast_typing_and_sudden_clicks() {
    let words = ["킥 드럼", "보컬 찹", "한글 이름", "둥근 베이스"];
    for (n, word) in words.into_iter().enumerate() {
        let mut d = Desk::new((String::from("Old"), 0), named);
        d.click("Name");
        assert!(d.kit.wishes().typing.is_some());
        for c in word.chars() {
            // 입력기는 글자마다 조합을 거쳐 다 된 것을 준다
            if c != ' ' {
                d.compose("ㅎ");
                d.compose(&c.to_string());
            }
            d.type_in(&c.to_string());
            d.compose("");
        }
        match n % 2 {
            0 => d.key(Key::ENTER),
            _ => d.click("Other"),
        }
        assert_eq!(d.state, (word.to_owned(), 1));
        assert!(d.kit.wishes().typing.is_none());
    }
}

#[test]
fn a_name_can_be_edited_in_the_middle_or_left_alone() {
    let mut d = Desk::new((String::from("킥 드럼"), 0), named);
    d.key(Key::TAB);
    d.key(Key::ENTER); // 모두 고른 채 시작한다
    d.key(Key::HOME);
    d.key(Key::RIGHT);
    d.type_in("크");
    d.mods.shift = true;
    d.key(Key::END);
    d.mods.shift = false;
    d.key(Key::BACKSPACE);
    d.key(Key::ENTER);
    assert_eq!(d.state, ("킥크".into(), 1));
    // Esc는 없던 일로 하고, 바뀐 것이 없으면 알리지 않는다
    d.click("Name");
    d.type_in("x");
    d.key(Key::ESCAPE);
    d.click("Name");
    d.click("Other");
    assert_eq!(d.state, ("킥크".into(), 1));
}

#[test]
fn copying_and_pasting_are_asked_of_the_window() {
    let mut d = Desk::new((String::from("Kick"), 0), named);
    d.click("Name");
    d.mods.ctrl = true;
    let key = |c: u8| Event::Key {
        key: Key {
            code: c.into(),
            place: 0,
        },
        down: true,
        repeat: false,
    };
    d.pass(Some(&key(b'A')));
    d.pass(Some(&key(b'X')));
    assert_eq!(d.kit.wishes().copy.as_deref(), Some("Kick"));
    assert!(d.kit.wishes().cut);
    d.type_in(""); // 창이 복사를 마쳤다
    d.pass(Some(&key(b'V')));
    assert!(d.kit.wishes().paste);
    d.mods.ctrl = false;
    d.type_in("Kick 2");
    d.key(Key::ENTER);
    assert_eq!(d.state.0, "Kick 2");
}

/// 왼쪽이 아닌 단추로는 돌리거나 옮기지 않는다
#[test]
fn only_the_left_button_drags() {
    for button in [Button::Right, Button::Middle] {
        let value = 40.0;
        let mut d = Desk::new(
            Dial {
                value,
                heard: vec![],
            },
            dial,
        );
        let at = d.middle("Cutoff");
        d.send(Event::Press {
            button,
            at,
            clicks: 1,
        });
        d.send(Event::Move(Point {
            y: at.y + 60.0,
            ..at
        }));
        d.send(Event::Release { button, at });
        assert!(d.state.heard.is_empty(), "{:?}", d.state.heard);

        let rect = Rect::new(100.0, 10.0, 80.0, 50.0);
        let mut d = Desk::new((rect, vec![]), one_clip);
        let at = d.middle("Verse");
        d.send(Event::Press {
            button,
            at,
            clicks: 1,
        });
        d.send(Event::Move(Point {
            x: at.x + 60.0,
            ..at
        }));
        d.send(Event::Release { button, at });
        assert!(d.state.1.is_empty(), "{:?}", d.state.1);
    }
}

/// 클립 둘과, 고른 클립의 이름을 고치는 칸
fn two_names((names, picked): &mut ([String; 2], usize), ui: &mut Ui) {
    let rect = Rect::new(10.0, 10.0, 160.0, 28.0);
    let id = Id::new(("name", *picked));
    if let Some(new) = ui.text_box(id, rect, "Name", &names[*picked]) {
        names[*picked] = new;
    }
    for (n, name) in ["A", "B"].into_iter().enumerate() {
        let clip = Clip {
            name,
            color: theme::PLAY,
            inside: Inside::Empty,
            selected: false,
            muted: false,
        };
        let rect = Rect::new(10.0 + 100.0 * n as f32, 60.0, 90.0, 40.0);
        if let ClipAct::Pick(_) = ui.clip(Id::new(n), rect, &clip) {
            *picked = n;
        }
    }
}

/// 이름을 고치다가 다른 클립을 눌러도 고친 글은 고치던 클립에 남는다
#[test]
fn picking_another_clip_keeps_the_name_being_typed() {
    let names = [String::from("one"), String::from("two")];
    let mut d = Desk::new((names, 0), two_names);
    d.click("Name");
    d.type_in("새 이름");
    d.click("B");
    assert_eq!(d.state.0, ["새 이름", "two"]);
    assert_eq!(d.state.1, 1);
    // 막 그린 화면에도 글 칸이 바뀐 이름으로 있다
    assert_eq!(d.node("Name").value, "two");
}

/// 글을 끌어 고르는 도중에 한글을 조합해도 죽지 않는다
#[test]
fn composing_while_dragging_is_harmless() {
    let mut d = Desk::new((String::from("ab한"), 0), named);
    d.click("Name");
    let left = Point { x: 12.0, y: 24.0 };
    d.press(left, 1);
    for text in ["ㅎ", "하", "한"] {
        d.compose(text);
        d.send(Event::Move(Point { x: 90.0, y: 24.0 }));
        d.send(Event::Move(left));
    }
    d.type_in("한");
    d.compose("");
    d.release(left);
    d.key(Key::ENTER);
    assert!(d.state.0.contains('한'));
}

/// 칸보다 긴 이름을 끌어 고를 때, 조금 끌면 조금만 골라진다
#[test]
fn selecting_in_a_long_name_does_not_run_away() {
    let long = "x".repeat(200);
    let mut d = Desk::new((long.clone(), 0), named);
    d.click("Name");
    d.key(Key::END);
    let at = d.middle("Name");
    d.press(at, 1);
    d.send(Event::Move(Point {
        x: at.x + 10.0,
        ..at
    }));
    d.release(Point {
        x: at.x + 10.0,
        ..at
    });
    d.key(Key::DELETE);
    d.key(Key::ENTER);
    let gone = long.len() - d.state.0.len();
    assert!((1..=3).contains(&gone), "{gone}");
}

/// 마우스가 먼 데 있다가 바로 누른 것이면 사이의 칸을 칠하지 않는다
#[test]
fn a_tap_from_afar_paints_one_step() {
    let mut d = Desk::new([None; 8], row);
    d.send(Event::Move(d.middle("8")));
    d.click("1");
    assert_eq!(d.state.iter().flatten().count(), 1);
}

/// 값이 바뀌어도 숫자가 흔들리지 않는다
#[test]
fn numbers_keep_their_width() {
    let mut fonts = Fonts::new(&theme::TYPEFACE).unwrap();
    let mut width = |text: &str, font: Font| fonts.line(text, font, None).width;
    let digits: Vec<f32> = (0..10)
        .map(|n| width(&format!("-{n}{n}.{n} dB"), theme::VALUE))
        .collect();
    let same = digits.iter().all(|w| (w - digits[0]).abs() < 0.01);
    assert!(same, "{digits:?}");
    // 이름에서는 1이 제 폭대로 좁다
    assert!(width("111", theme::SMALL) < width("888", theme::SMALL) - 1.0);
    // 벌어져 보이는 짝은 당긴다
    let apart = width("A", theme::BODY) + width("V", theme::BODY);
    assert!(width("AV", theme::BODY) < apart - 0.2);
}

/// 세 굵기가 다 들어 있고, 6과 9는 8과 구별되는 곧은 모양이다
#[test]
fn typeface_has_what_we_chose() {
    let mut fonts = Fonts::new(&theme::TYPEFACE).unwrap();
    let mut width = |text: &str, weight| {
        let font = Font {
            weight,
            ..theme::BODY
        };
        fonts.line(text, font, None).width
    };
    for text in ["Sidechain", "둥근 베이스"] {
        let [a, b, c] = [Weight::Regular, Weight::Medium, Weight::Bold].map(|w| width(text, w));
        assert!(a != b && b != c, "{text} {a} {b} {c}");
    }
    let plain = Typeface {
        features: &[],
        ..theme::TYPEFACE
    };
    let mut plain = Fonts::new(&plain).unwrap();
    for digit in ["6", "9"] {
        let round = plain.line(digit, theme::BODY, None).width;
        assert!(width(digit, Weight::Regular) < round - 0.1, "{digit}");
    }
}
