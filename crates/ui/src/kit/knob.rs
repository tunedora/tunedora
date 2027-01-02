use super::ui::Ui;
use super::{Id, Role, theme};
use std::f32::consts::PI;
use tunedora_platform::screen::{Button, Color, Key, Point, Rect};

/// 노브 하나
pub struct Knob<'a> {
    pub name: &'a str,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    /// 두 번 누르면 돌아가는 값
    pub default: f64,
    /// 값을 사람이 읽는 글로. 단위까지 적는다
    pub show: &'a dyn Fn(f64) -> String,
}

/// 노브에 이번에 일어난 일
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Turn {
    Still,
    /// 돌리는 중이다. 소리에만 걸고 곡에는 아직 적지 않는다
    Moving(f64),
    /// 손을 뗐다. 곡에 적는다
    Done(f64),
    /// 없던 일로 한다. 소리도 곡의 값으로 되돌린다
    Cancelled,
}

/// 끝에서 끝까지 돌리는 데 움직이는 거리
const TRAVEL: f64 = 180.0;
/// Shift를 누르면 이만큼 천천히 돈다
const FINE: f64 = 0.1;
/// 바퀴 한 칸이나 글쇠 한 번
const NOTCH: f64 = 0.02;
/// 가운데 아래에서 양쪽으로 벌어진 각
const OPEN: f32 = PI * 0.25;

impl Ui<'_> {
    /// 위아래로 끌어 돌린다. 바퀴와 화살표로도 돌고, 두 번 누르면 기본값이 된다.
    ///
    /// `rect`는 이름과 값까지 들어가는 자리다. 너비 64, 높이 78쯤이 알맞다.
    pub fn knob(&mut self, id: Id, rect: Rect, k: &Knob) -> Turn {
        let range = k.max - k.min;
        let share = |v: f64| ((v - k.min) / range).clamp(0.0, 1.0);
        let at = |share: f64| k.min + range * share.clamp(0.0, 1.0);
        let t = self.touch(id, Role::Knob, k.name, &(k.show)(k.value), rect);

        let fine = if self.mods.shift { FINE } else { 1.0 };
        let mut turn = Turn::Still;
        if let Some((Button::Left, clicks)) = t.pressed {
            let start = share(k.value);
            if let Some(h) = self.hold(id) {
                h.note = start;
            }
            if clicks == 2 {
                if let Some(h) = self.hold(id) {
                    h.spent = true;
                }
                turn = Turn::Done(k.default);
            }
        } else if t.cancelled {
            turn = Turn::Cancelled;
        } else if t.held && t.dragged.is_some() {
            // 도중에 Shift를 눌러도 튀지 않게, 움직인 만큼을 바로 값에 옮기고 비운다
            if let Some(h) = self.hold(id) {
                h.note = (h.note - f64::from(h.moved.1) / TRAVEL * fine).clamp(0.0, 1.0);
                h.moved = (0.0, 0.0);
                turn = if t.dropped {
                    Turn::Done(at(h.note))
                } else {
                    Turn::Moving(at(h.note))
                };
            }
        }
        let step = match self.key(id).map(|k| k.code) {
            Some(Key::UP | Key::RIGHT) => 1.0,
            Some(Key::DOWN | Key::LEFT) => -1.0,
            _ => self.wheel(id).map_or(0.0, f64::from),
        };
        if step != 0.0 && !t.held {
            turn = Turn::Done(at(share(k.value) + step * NOTCH * fine));
        }
        if t.held && t.dragged.is_some() && !t.dropped {
            self.wishes.grab = true;
        }

        let now = match turn {
            Turn::Moving(v) | Turn::Done(v) => v,
            _ => k.value,
        };
        self.draw_knob(
            id,
            rect,
            k,
            share(now),
            share(k.default),
            now,
            t.hovered || t.held,
        );
        turn
    }

    #[expect(clippy::too_many_arguments, reason = "한 곳에서만 부른다")]
    fn draw_knob(
        &mut self,
        id: Id,
        rect: Rect,
        k: &Knob,
        share: f64,
        rest: f64,
        value: f64,
        lit: bool,
    ) {
        if lit {
            self.scene.fill(rect, 8.0, theme::G2);
        }
        self.focus_ring(id, rect, 8.0);
        let mut left = rect.inset(4.0);
        let text = left.cut_bottom(16.0);
        let name = left.cut_bottom(16.0);
        let r = left.w.min(left.h) / 2.0 - 2.0;
        let c = left.center();
        let on = |angle: f32, r: f32| Point {
            x: c.x + angle.sin() * r,
            y: c.y + angle.cos() * r,
        };
        // 가운데 아래에서 시계 방향으로 돈다
        let angle = |share: f64| -OPEN - (2.0 * PI - 2.0 * OPEN) * share as f32;
        let arc = |from: f64, to: f64| {
            const PIECES: u32 = 28;
            (0..=PIECES).map(move |n| {
                let share = from + (to - from) * f64::from(n) / f64::from(PIECES);
                on(angle(share), r)
            })
        };
        self.scene.line(arc(0.0, 1.0), 3.0, theme::G4);
        let ink: Color = if lit { theme::G9 } else { theme::G8 };
        // 기본값에서 얼마나 벗어났는지 보인다. 팬처럼 가운데가 기본인 것도 바로 읽힌다
        if (share - rest).abs() > 1e-4 {
            self.scene.line(arc(rest, share), 3.0, ink);
        }
        self.scene.line(
            [on(angle(share), r * 0.35), on(angle(share), r - 4.0)],
            2.0,
            ink,
        );
        self.centered(k.name, name, theme::SMALL, theme::G7);
        self.centered(&(k.show)(value), text, theme::VALUE, theme::G9);
    }
}
