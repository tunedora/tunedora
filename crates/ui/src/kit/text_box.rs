use super::edit::Edit;
use super::ui::Ui;
use super::{Id, Role, theme};
use std::rc::Rc;
use tunedora_platform::screen::{Cursor, Event, Key, Layout, Point, Rect};

/// 글자와 테두리 사이
const PAD: f32 = 8.0;

impl Ui<'_> {
    /// 글 한 줄을 고치는 칸. 다 고치면 새 글을 한 번 돌려준다.
    ///
    /// 누르거나 Enter로 시작한다. Enter를 치거나 다른 곳을 누르면 끝나고, Esc면 없던 일이 된다.
    pub fn text_box(&mut self, id: Id, rect: Rect, name: &str, value: &str) -> Option<String> {
        let t = self.touch(id, Role::Text, name, value, rect);
        if t.hovered {
            self.set_cursor(Cursor::Text);
        }
        let inner = rect.inset(1.0);
        let text = Rect::new(rect.x + PAD, rect.y, (rect.w - PAD * 2.0).max(0.0), rect.h);

        let editing = self.memory.edit.as_ref().is_some_and(|e| e.id == id);
        let starts = self.key(id).is_some_and(|k| k.code == Key::ENTER);
        if !editing {
            if t.pressed.is_none() && !starts {
                let back = if t.hovered { theme::G4 } else { theme::G3 };
                self.scene.fill(rect, 6.0, back);
                self.label(value, text, theme::BODY, theme::G8);
                self.focus_ring(id, rect, 6.0);
                return None;
            }
            self.memory.edit = Some(Edit::new(id, value));
        }
        let mut edit = self.memory.edit.take()?;
        if self.is_focused(id) {
            if editing {
                match self.typed(&mut edit) {
                    Typed::More => {}
                    Typed::Done => return changed(edit, value),
                    Typed::Cancelled => return None,
                }
            }
        } else {
            return changed(edit, value);
        }

        let line = self.line(&edit.shown(), theme::BODY, None);
        let left = text.x - edit.slide;
        // 조합 중에는 커서를 옮기지 않는다. 보이는 글의 자리가 진짜 글의 자리와 다르다
        let free = t.held && editing && edit.composing().is_empty();
        if let Some(at) = self.pointer().filter(|_| free) {
            let to = line.byte_at(at.x - left);
            match t.pressed {
                Some((_, 2)) => edit.select_all(),
                Some(_) => edit.go(to, self.mods.shift),
                None if t.dragged.is_some() => edit.go(to, true),
                None => {}
            }
        }
        // 커서가 칸을 벗어날 때만 민다. 늘 맞추면 끌어서 고르는 동안 글이 달아난다
        let caret = line.x_of(edit.shown_caret());
        edit.slide = edit.slide.clamp((caret - text.w).max(0.0), caret);
        let left = text.x - edit.slide;
        self.draw_edit(rect, inner, &edit, &line, left);
        self.memory.edit = Some(edit);
        None
    }

    fn typed(&mut self, edit: &mut Edit) -> Typed {
        match self.event() {
            Some(Event::Text(text)) => edit.insert(text),
            Some(Event::Compose { text, caret }) => edit.compose(text, *caret),
            _ => {}
        }
        let Some(key) = self.key(edit.id) else {
            return Typed::More;
        };
        let (ctrl, shift) = (self.mods.ctrl, self.mods.shift);
        let line = self.line(&edit.text, theme::BODY, None);
        let near = |forward: bool| {
            if ctrl {
                edit.word(forward)
            } else {
                line.next(edit.caret, forward)
            }
        };
        let picked = edit.selected();
        match key.code {
            Key::ENTER | Key::TAB => return Typed::Done,
            Key::ESCAPE => return Typed::Cancelled,
            // 고른 것이 있으면 그 끝으로 간다
            Key::LEFT if !picked.is_empty() && !shift => edit.go(picked.start, false),
            Key::RIGHT if !picked.is_empty() && !shift => edit.go(picked.end, false),
            Key::LEFT => edit.go(near(false), shift),
            Key::RIGHT => edit.go(near(true), shift),
            Key::HOME => edit.go(0, shift),
            Key::END => edit.go(edit.text.len(), shift),
            Key::BACKSPACE => edit.erase(near(false)),
            Key::DELETE => edit.erase(near(true)),
            code if ctrl => match u8::try_from(code) {
                Ok(b'A') => edit.select_all(),
                Ok(b'V') => self.wishes.paste = true,
                Ok(c @ (b'C' | b'X')) if !picked.is_empty() => {
                    self.wishes.copy = Some(edit.text[picked].to_owned());
                    self.wishes.cut = c == b'X';
                }
                _ => {}
            },
            _ => {}
        }
        Typed::More
    }

    fn draw_edit(&mut self, rect: Rect, inner: Rect, edit: &Edit, line: &Rc<Layout>, left: f32) {
        self.scene.fill(rect, 6.0, theme::G0);
        self.scene.stroke(rect, 6.0, 1.5, theme::FOCUS);
        let before = self.scene.push_clip(inner);
        let y = rect.y + (rect.h - line.height) / 2.0;
        let span = |a: usize, b: usize, y: f32, h: f32| {
            let (a, b) = (line.x_of(a), line.x_of(b));
            Rect::new(left + a, y, b - a, h)
        };
        let picked = edit.selected();
        if !picked.is_empty() {
            let back = theme::G0.mix(theme::FOCUS, 0.45);
            let area = span(picked.start, picked.end, y, line.height);
            self.scene.fill(area, 0.0, back);
        }
        self.scene.text(line, Point { x: left, y }, theme::G9);
        let composing = edit.composing();
        if !composing.is_empty() {
            // 아직 다 되지 않은 글자에는 밑줄을 긋는다
            let under = span(composing.start, composing.end, y + line.height - 1.0, 1.0);
            self.scene.fill(under, 0.0, theme::G9);
        }
        let caret = Rect::new(left + line.x_of(edit.shown_caret()), y, 1.0, line.height);
        self.scene.fill(caret, 0.0, theme::G9);
        self.scene.set_clip(before);
        self.wishes.typing = Some(caret);
    }
}

enum Typed {
    More,
    Done,
    Cancelled,
}

fn changed(edit: Edit, value: &str) -> Option<String> {
    (edit.text != value).then_some(edit.text)
}
