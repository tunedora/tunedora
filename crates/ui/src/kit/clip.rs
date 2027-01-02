use super::ui::Ui;
use super::{Id, Role, theme};
use tunedora_platform::screen::{Button, Color, Cursor, Key, Point, Rect};

/// 줄에 놓인 클립 하나
pub struct Clip<'a> {
    pub name: &'a str,
    pub color: Color,
    pub inside: Inside<'a>,
    pub selected: bool,
    pub muted: bool,
}

/// 클립 안에 그릴 것. 가로와 세로는 모두 0~1이다
pub enum Inside<'a> {
    Empty,
    /// 시작, 길이, 높이(위가 0)
    Notes(&'a [(f32, f32, f32)]),
    /// 고른 간격으로 잰 크기
    Wave(&'a [f32]),
}

/// 클립의 어디를 잡았는가
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Body,
    /// 앞을 당겨 자른다
    Start,
    /// 뒤를 당겨 자르거나 늘인다
    End,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ClipAct {
    None,
    /// 골랐다. 더해서 고르면 참이다
    Pick(bool),
    /// 끄는 중이다. 처음 누른 데서 움직인 만큼이다
    Drag(Part, f32, f32),
    Drop(Part, f32, f32),
    Cancel,
    /// 안을 열어 본다
    Open,
    Delete,
}

/// 가장자리를 잡을 수 있는 너비
const GRIP: f32 = 7.0;
/// 이보다 좁으면 가장자리를 나누지 않는다. 옮길 자리가 없어진다
const NARROW: f32 = 26.0;
/// 이름이 들어가는 크기
const NAMED: (f32, f32) = (34.0, 30.0);

impl Ui<'_> {
    pub fn clip(&mut self, id: Id, rect: Rect, c: &Clip) -> ClipAct {
        let value = if c.selected { "Selected" } else { "" };
        let t = self.touch(id, Role::Clip, c.name, value, rect);
        let part = self.clip_part(id, rect);
        let mut act = ClipAct::None;
        match t.pressed {
            Some((Button::Left, 2)) => act = ClipAct::Open,
            Some((Button::Left, _)) => act = ClipAct::Pick(self.mods.shift || self.mods.ctrl),
            _ => {}
        }
        if t.cancelled {
            act = ClipAct::Cancel;
        } else if let Some((dx, dy)) = t.dragged {
            act = if t.dropped {
                ClipAct::Drop(part, dx, dy)
            } else {
                ClipAct::Drag(part, dx, dy)
            };
        }
        act = match self.key(id).map(|k| k.code) {
            Some(Key::ENTER) => ClipAct::Open,
            Some(Key::DELETE | Key::BACKSPACE) => ClipAct::Delete,
            _ => act,
        };
        if t.hovered || t.held {
            self.set_cursor(match part {
                Part::Body => Cursor::Hand,
                _ => Cursor::LeftRight,
            });
        }
        self.draw_clip(rect, c, t.hovered);
        self.focus_ring(id, rect, 5.0);
        act
    }

    /// 잡고 있으면 처음 누른 데, 아니면 지금 마우스가 있는 데
    fn clip_part(&mut self, id: Id, rect: Rect) -> Part {
        let pointer = self.pointer();
        let Some(at) = self.hold(id).map(|h| h.from).or(pointer) else {
            return Part::Body;
        };
        // 끄는 동안 클립이 따라 움직여도 잡은 데는 그대로다
        if let Some(h) = self.hold(id) {
            if h.note == 0.0 {
                h.note = f64::from(match edge(rect, at) {
                    Part::Body => 1u8,
                    Part::Start => 2,
                    Part::End => 3,
                });
            }
            return match h.note as u8 {
                2 => Part::Start,
                3 => Part::End,
                _ => Part::Body,
            };
        }
        edge(rect, at)
    }

    fn draw_clip(&mut self, rect: Rect, c: &Clip, hovered: bool) {
        let color = if c.muted { theme::G5 } else { c.color };
        let depth = match (c.selected, hovered) {
            (true, _) => 0.5,
            (_, true) => 0.42,
            _ => 0.3,
        };
        self.scene.fill(rect, 5.0, theme::G1.mix(color, depth));
        let before = self.scene.push_clip(rect.inset(1.0));
        let mut inner = rect.inset(3.0);
        if rect.w > NAMED.0 && rect.h > NAMED.1 {
            let mut name = inner.cut_top(15.0);
            name.cut_left(3.0);
            self.label(c.name, name, theme::SMALL, theme::G9);
        }
        let ink = theme::G1.mix(color, 0.95);
        match c.inside {
            Inside::Empty => {}
            Inside::Notes(notes) => {
                for (x, w, y) in notes {
                    let h = (inner.h / 12.0).clamp(1.5, 5.0);
                    let note = Rect::new(
                        inner.x + x * inner.w,
                        inner.y + y * (inner.h - h),
                        (w * inner.w - 0.5).max(1.0),
                        h,
                    );
                    self.scene.fill(note, 0.0, ink);
                }
            }
            Inside::Wave(levels) => self.wave(levels, inner, ink),
        }
        self.scene.set_clip(before);
        if c.selected {
            self.scene.stroke(rect, 5.0, 1.5, theme::G9);
        }
    }

    /// 가운데 줄에서 위아래로 벌어진 모양
    fn wave(&mut self, levels: &[f32], rect: Rect, color: Color) {
        let last = levels.len().saturating_sub(1).max(1) as f32;
        let middle = rect.center().y;
        let at = |n: usize, side: f32| Point {
            x: rect.x + rect.w * n as f32 / last,
            // 무음도 선으로는 보인다
            y: middle + side * (levels[n].clamp(0.0, 1.0) * rect.h / 2.0).max(0.5),
        };
        let top = (0..levels.len()).map(|n| at(n, -1.0));
        let bottom = (0..levels.len()).rev().map(|n| at(n, 1.0));
        self.scene.area(top.chain(bottom), color);
    }
}

fn edge(rect: Rect, at: Point) -> Part {
    if rect.w <= NARROW {
        Part::Body
    } else if at.x < rect.x + GRIP {
        Part::Start
    } else if at.x >= rect.right() - GRIP {
        Part::End
    } else {
        Part::Body
    }
}
