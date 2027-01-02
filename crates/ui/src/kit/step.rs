use super::ui::Ui;
use super::{Id, Role, theme};
use tunedora_platform::screen::{Button, Color, Key, Rect};

/// 스텝 시퀀서의 한 칸
#[derive(Copy, Clone, Debug)]
pub struct Step {
    /// 세기(0~1). 비어 있으면 없다
    pub vel: Option<f32>,
    pub color: Color,
    /// 지금 여기를 틀고 있다
    pub playing: bool,
    /// 박의 첫 칸이다
    pub strong: bool,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum StepAct {
    None,
    /// 이 세기로 채운다
    Set(f32),
    Clear,
}

/// 새로 찍는 세기
const FRESH: f32 = 0.8;
const NOTCH: f32 = 0.05;

impl Ui<'_> {
    /// 누르면 찍거나 지우고, 누른 채 지나가면 같은 일을 이어서 한다. 바퀴와 위아래 글쇠는 세기다.
    ///
    /// `row`는 이어서 칠할 수 있는 칸들이 함께 쓰는 번호다.
    pub fn step(&mut self, id: Id, row: Id, rect: Rect, name: &str, s: &Step) -> StepAct {
        let value = s
            .vel
            .map_or(String::new(), |v| format!("{:.0}%", v * 100.0));
        let t = self.touch(id, Role::Step, name, &value, rect);
        let mut act = StepAct::None;
        if let Some((Button::Left, _)) = t.pressed {
            // 처음 누른 칸이 찍을지 지울지를 정한다
            let fills = s.vel.is_none();
            if let Some(h) = self.hold(id) {
                (h.id, h.note) = (row, f64::from(u8::from(fills)));
            }
            act = if fills {
                StepAct::Set(FRESH)
            } else {
                StepAct::Clear
            };
        } else if self.swept(rect)
            && let Some(fills) = self.hold(row).map(|h| h.note == 1.0)
        {
            act = match (fills, s.vel) {
                (true, None) => StepAct::Set(FRESH),
                (false, Some(_)) => StepAct::Clear,
                _ => StepAct::None,
            };
        }
        let turn = match self.key(id).map(|k| k.code) {
            Some(Key::UP) => 1.0,
            Some(Key::DOWN) => -1.0,
            Some(Key::SPACE | Key::ENTER) => {
                act = match s.vel {
                    Some(_) => StepAct::Clear,
                    None => StepAct::Set(FRESH),
                };
                0.0
            }
            _ => self.wheel(id).unwrap_or(0.0),
        };
        if let Some(v) = s.vel
            && turn != 0.0
        {
            act = StepAct::Set((v + turn * NOTCH).clamp(NOTCH, 1.0));
        }

        let back = match (t.hovered, s.strong) {
            (true, _) => theme::G4,
            (_, true) => theme::G3,
            _ => theme::G2,
        };
        self.scene.fill(rect, 4.0, back);
        if let Some(v) = s.vel {
            // 세기만큼 아래에서 차오른다. 색은 세기와 상관없이 같아서 어느 채널인지 바로 보인다
            let full = rect.inset(3.0);
            let h = (full.h * v).max(3.0);
            let bar = Rect::new(full.x, full.bottom() - h, full.w, h);
            self.scene.fill(full, 2.0, theme::G1.mix(s.color, 0.28));
            self.scene.fill(bar, 2.0, s.color);
        }
        if s.playing {
            self.scene.stroke(rect, 4.0, 1.5, theme::PLAY);
        }
        self.focus_ring(id, rect, 4.0);
        act
    }
}
