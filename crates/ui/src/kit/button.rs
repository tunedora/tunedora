use super::ui::Ui;
use super::{Id, Role, theme};
use tunedora_platform::screen::{Cursor, Key, Rect};

/// 단추의 생김새
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Plain,
    /// 켜고 끄는 단추가 켜져 있다
    On,
    /// 바탕 없이 글자만
    Quiet,
}

impl Ui<'_> {
    /// 눌렀으면 참. 키보드로는 Enter와 Space다
    pub fn button(&mut self, id: Id, rect: Rect, name: &str, look: Look) -> bool {
        let value = match look {
            Look::On => "On",
            _ => "",
        };
        let t = self.touch(id, Role::Button, name, value, rect);
        let down = t.held && !t.cancelled;
        let (back, ink) = match look {
            Look::On if t.hovered => (Some(theme::G9), theme::G0),
            Look::On => (Some(theme::G8), theme::G0),
            _ if down => (Some(theme::G5), theme::G9),
            _ if t.hovered => (Some(theme::G4), theme::G9),
            Look::Plain => (Some(theme::G3), theme::G8),
            Look::Quiet => (None, theme::G7),
        };
        if let Some(back) = back {
            self.scene.fill(rect, 6.0, back);
        }
        self.focus_ring(id, rect, 6.0);
        let font = match look {
            Look::On => theme::STRONG,
            _ => theme::BODY,
        };
        self.centered(name, rect.inset(2.0), font, ink);
        if t.hovered {
            self.set_cursor(Cursor::Hand);
        }
        let pressed = |k: Key| matches!(k.code, Key::ENTER | Key::SPACE);
        t.clicked || self.key(id).is_some_and(pressed)
    }
}
