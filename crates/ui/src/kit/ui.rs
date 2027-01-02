use super::edit::Edit;
use super::{Id, theme};
use std::rc::Rc;
use tunedora_platform::screen::{
    Button, Color, Cursor, Event, Font, Fonts, Key, Layout, Mods, Point, Rect, Scene, Window,
};

/// 화면을 읽는 프로그램과 시험이 보는 것. 그린 차례다
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: Id,
    pub role: Role,
    pub name: String,
    /// 사람이 읽는 값. 없으면 비어 있다
    pub value: String,
    pub rect: Rect,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Role {
    Button,
    Knob,
    Step,
    Clip,
    Text,
}

/// 사건이 오가는 사이에 남는 것
#[derive(Default)]
pub(super) struct Memory {
    pointer: Option<Point>,
    /// 바로 앞의 마우스 자리. 빨리 지나간 사이를 메운다
    before: Option<Point>,
    /// 마우스 바로 아래에 있는 것
    pub hot: Option<Id>,
    pub focus: Option<Id>,
    /// 키보드로 옮겨 왔다. 그때만 테두리를 보인다
    pub by_key: bool,
    pub hold: Option<Hold>,
    pub edit: Option<Edit>,
}

/// 누르고 있는 것
#[derive(Clone, Debug)]
pub(super) struct Hold {
    pub id: Id,
    pub button: Button,
    pub from: Point,
    /// 지금까지 움직인 만큼
    pub moved: (f32, f32),
    /// 이만큼 움직이기 전에는 끌기로 치지 않는다
    pub dragging: bool,
    /// 부품이 적어 두는 것. 노브면 처음 값이다
    pub note: f64,
    /// 할 일을 마쳤다. 뗄 때까지 움직여도 아무 일도 없다
    pub spent: bool,
}

/// 부품이 창에 바라는 것. 화면을 다 적은 뒤에 한꺼번에 부탁한다
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wishes {
    pub cursor: Cursor,
    /// 마우스를 그 자리에 잡아 둔다
    pub grab: bool,
    /// 글을 받고 있으면 커서가 있는 곳
    pub typing: Option<Rect>,
    pub copy: Option<String>,
    /// 복사했으면 고른 것을 지우게 빈 [`Event::Text`]를 달라
    pub cut: bool,
    /// 붙여 넣을 것을 [`Event::Text`]로 달라
    pub paste: bool,
}

/// 부품들을 돌리는 것. 창마다 하나다
#[derive(Default)]
pub struct Kit {
    memory: Memory,
    nodes: Vec<Node>,
    wishes: Wishes,
}

/// 끌기로 치는 거리
const SLACK: f32 = 3.0;

impl Kit {
    /// 화면을 한 번 적는다. `view`는 사건 하나에 두 번 불릴 수 있다
    pub fn run(
        &mut self,
        fonts: &mut Fonts,
        scene: &mut Scene,
        event: Option<&Event>,
        mods: Mods,
        mut view: impl FnMut(&mut Ui),
    ) {
        let place = match event {
            Some(
                Event::Move(at)
                | Event::Press { at, .. }
                | Event::Release { at, .. }
                | Event::Wheel { at, .. },
            ) => Some(*at),
            _ => None,
        };
        let m = &mut self.memory;
        if place.is_some() && m.pointer != place {
            m.before = m.pointer;
            m.pointer = place;
            // 무엇 위에 있는지 먼저 본다. 그러지 않으면 막 옮겨 와서 누른 것이 앞의 것에 간다
            self.pass(fonts, scene, None, mods, &mut view);
            scene.clear();
        }
        if let Some(Event::Press { .. }) = event {
            let m = &mut self.memory;
            m.before = m.pointer;
            if m.edit.as_ref().is_some_and(|e| m.hot != Some(e.id)) {
                // 고치던 글을 먼저 넣는다. 누른 것 때문에 글 칸이 바뀌거나 사라질 수 있다
                m.focus = None;
                self.pass(fonts, scene, None, mods, &mut view);
                scene.clear();
            }
        }
        match event {
            Some(Event::Drag { dx, dy }) => self.drag(*dx, *dy),
            Some(Event::Move(at)) => {
                let from = self.memory.before.unwrap_or(*at);
                self.drag(at.x - from.x, at.y - from.y);
            }
            Some(Event::Leave) if self.memory.hold.is_none() => self.memory.pointer = None,
            _ => {}
        }
        let before = (self.memory.hot, self.memory.edit.is_some());
        self.pass(fonts, scene, event, mods, &mut view);
        if event.is_none() && (self.memory.hot, self.memory.edit.is_some()) != before {
            // 마우스 아래의 것이 바뀌었거나 고치던 글이 막 들어갔다. 바뀐 대로 다시 적는다
            scene.clear();
            self.pass(fonts, scene, None, mods, &mut view);
        }
        match event {
            Some(Event::Release { button, .. }) => {
                self.memory.hold.take_if(|h| h.button == *button);
            }
            Some(Event::Cancel) => self.memory.hold = None,
            // 빈 곳을 눌렀다
            Some(Event::Press { .. }) if self.memory.hold.is_none() => self.memory.focus = None,
            Some(Event::Key {
                key, down: true, ..
            }) if key.code == Key::TAB => self.step_focus(!mods.shift),
            _ => {}
        }
        if event.is_some() {
            self.memory.before = self.memory.pointer;
        }
    }

    /// [`Kit::run`]을 하고, 부품이 바란 것을 창에 부탁한다
    pub fn run_in(
        &mut self,
        window: &Window,
        fonts: &mut Fonts,
        scene: &mut Scene,
        event: Option<&Event>,
        view: impl FnMut(&mut Ui),
    ) {
        let was = self.wishes.grab;
        self.run(fonts, scene, event, window.mods(), view);
        window.set_cursor(self.wishes.cursor);
        if self.wishes.grab != was {
            window.set_grab(self.wishes.grab);
        }
        window.set_typing(self.wishes.typing.is_some());
        if let Some(caret) = self.wishes.typing {
            window.set_caret(caret);
        }
        if let Some(text) = &self.wishes.copy
            && window.copy(text)
            && self.wishes.cut
        {
            // 고른 것 자리에 빈 글을 넣어 지운다. 복사하지 못했으면 지우지 않는다
            window.type_in(String::new());
        }
        if self.wishes.paste {
            window.paste();
        }
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn wishes(&self) -> &Wishes {
        &self.wishes
    }

    fn pass(
        &mut self,
        fonts: &mut Fonts,
        scene: &mut Scene,
        event: Option<&Event>,
        mods: Mods,
        view: &mut impl FnMut(&mut Ui),
    ) {
        self.nodes.clear();
        self.wishes = Wishes::default();
        let mut ui = Ui {
            fonts,
            scene,
            event,
            mods,
            memory: &mut self.memory,
            nodes: &mut self.nodes,
            wishes: &mut self.wishes,
            over: None,
        };
        view(&mut ui);
        let over = ui.over;
        let m = &mut self.memory;
        m.hot = match &m.hold {
            Some(h) => Some(h.id),
            None => over,
        };
        // 사라진 것에 머물러 있으면 안 된다
        let here = |id: Id| self.nodes.iter().any(|n| n.id == id);
        m.focus = m.focus.filter(|id| here(*id));
        m.edit.take_if(|e| !here(e.id));
    }

    fn drag(&mut self, dx: f32, dy: f32) {
        if let Some(h) = &mut self.memory.hold {
            h.moved.0 += dx;
            h.moved.1 += dy;
            h.dragging |= h.moved.0.hypot(h.moved.1) >= SLACK;
        }
    }

    fn step_focus(&mut self, forward: bool) {
        let count = self.nodes.len();
        if count == 0 || self.memory.edit.is_some() {
            return;
        }
        let now = self.memory.focus;
        let now = now.and_then(|id| self.nodes.iter().position(|n| n.id == id));
        let next = match (now, forward) {
            (Some(n), true) => (n + 1) % count,
            (Some(n), false) => (n + count - 1) % count,
            (None, true) => 0,
            (None, false) => count - 1,
        };
        (self.memory.focus, self.memory.by_key) = (Some(self.nodes[next].id), true);
    }
}

/// 화면 하나를 적는 동안 쓰는 것
pub struct Ui<'a> {
    pub fonts: &'a mut Fonts,
    pub scene: &'a mut Scene,
    event: Option<&'a Event>,
    pub mods: Mods,
    pub(super) memory: &'a mut Memory,
    nodes: &'a mut Vec<Node>,
    pub(super) wishes: &'a mut Wishes,
    /// 지금까지 적은 것 가운데 마우스 아래에서 가장 위에 있는 것
    over: Option<Id>,
}

/// 부품 하나에 이번에 일어난 일
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Touch {
    pub hovered: bool,
    /// 누르고 있다
    pub held: bool,
    /// 지금 눌렀다. 몇 번째 누름인지
    pub pressed: Option<(Button, u8)>,
    /// 지금 뗐다. 끌지 않았고 아직 그 위에 있다
    pub clicked: bool,
    /// 끌고 있으면 처음 누른 데서 움직인 만큼
    pub dragged: Option<(f32, f32)>,
    /// 끌던 것을 지금 놓았다
    pub dropped: bool,
    /// 끌던 것을 빼앗겼다. 없던 일로 한다
    pub cancelled: bool,
}

impl Ui<'_> {
    /// 이 번호의 것이 여기 있다고 적고, 마우스가 한 일을 돌려준다
    pub fn touch(&mut self, id: Id, role: Role, name: &str, value: &str, rect: Rect) -> Touch {
        let seen = rect.intersect(&self.scene.clip());
        self.nodes.push(Node {
            id,
            role,
            name: name.to_owned(),
            value: value.to_owned(),
            rect: seen,
        });
        let inside = self.memory.pointer.is_some_and(|p| seen.contains(p));
        if inside {
            self.over = Some(id);
        }
        let mut t = Touch {
            hovered: self.memory.hot == Some(id),
            ..Touch::default()
        };
        if let Some(Event::Press { button, at, clicks }) = self.event
            && t.hovered
            && self.memory.hold.is_none()
        {
            t.pressed = Some((*button, *clicks));
            (self.memory.focus, self.memory.by_key) = (Some(id), false);
            self.memory.hold = Some(Hold {
                id,
                button: *button,
                from: *at,
                moved: (0.0, 0.0),
                dragging: false,
                note: 0.0,
                spent: false,
            });
        }
        if let Some(h) = self.memory.hold.as_ref().filter(|h| h.id == id) {
            t.held = true;
            // 끄는 것은 왼쪽 단추만이다
            let drags = h.dragging && !h.spent && h.button == Button::Left;
            t.dragged = drags.then_some(h.moved);
            match self.event {
                Some(Event::Release { button, .. }) if *button == h.button => {
                    t.clicked = inside && !h.dragging && *button == Button::Left;
                    t.dropped = drags;
                }
                Some(Event::Cancel) => t.cancelled = true,
                _ => {}
            }
        }
        t
    }

    pub(super) fn hold(&mut self, id: Id) -> Option<&mut Hold> {
        self.memory.hold.as_mut().filter(|h| h.id == id)
    }

    pub fn is_focused(&self, id: Id) -> bool {
        self.memory.focus == Some(id)
    }

    /// 여기에 키보드가 와 있을 때 누른 글쇠
    pub fn key(&self, id: Id) -> Option<Key> {
        self.is_focused(id).then(|| self.any_key())?
    }

    /// 어디에 있든 누른 글쇠. 글을 쓰는 중이면 없다
    pub fn shortcut(&self) -> Option<Key> {
        self.any_key().filter(|_| self.memory.edit.is_none())
    }

    fn any_key(&self) -> Option<Key> {
        match self.event {
            Some(Event::Key {
                key, down: true, ..
            }) => Some(*key),
            _ => None,
        }
    }

    /// 마우스가 창 안에 있으면 그 자리
    pub fn pointer(&self) -> Option<Point> {
        self.memory.pointer
    }

    pub(super) fn event(&self) -> Option<&Event> {
        self.event
    }

    /// 마우스가 이 위에서 바퀴를 돌린 만큼. 위가 양수다
    pub fn wheel(&self, id: Id) -> Option<f32> {
        match self.event {
            Some(Event::Wheel { dy, .. }) if self.memory.hot == Some(id) => Some(*dy),
            _ => None,
        }
    }

    /// 앞의 자리에서 지금 자리까지 오면서 마우스가 이 위를 지났는가
    pub(super) fn swept(&self, rect: Rect) -> bool {
        let Some(to) = self.memory.pointer else {
            return false;
        };
        crosses(rect, self.memory.before.unwrap_or(to), to)
    }

    pub fn set_cursor(&mut self, cursor: Cursor) {
        self.wishes.cursor = cursor;
    }

    /// 키보드로 옮겨 온 것에 테두리를 두른다
    pub(super) fn focus_ring(&mut self, id: Id, rect: Rect, radius: f32) {
        if self.is_focused(id) && self.memory.by_key {
            let out = rect.inset(-2.0);
            self.scene.stroke(out, radius + 2.0, 2.0, theme::FOCUS);
        }
    }

    pub fn line(&mut self, text: &str, font: Font, max: Option<f32>) -> Rc<Layout> {
        self.fonts.line(text, font, max)
    }

    /// 왼쪽에 붙이고 위아래로는 가운데에 놓는다. 넘치면 줄임표로 자른다
    pub fn label(&mut self, text: &str, rect: Rect, font: Font, color: Color) {
        let line = self.fonts.line(text, font, Some(rect.w));
        let y = rect.y + (rect.h - line.height) / 2.0;
        self.scene.text(&line, Point { x: rect.x, y }, color);
    }

    pub fn centered(&mut self, text: &str, rect: Rect, font: Font, color: Color) {
        let line = self.fonts.line(text, font, Some(rect.w));
        let at = Point {
            x: rect.x + (rect.w - line.width) / 2.0,
            y: rect.y + (rect.h - line.height) / 2.0,
        };
        self.scene.text(&line, at, color);
    }
}

/// `a`에서 `b`로 그은 선이 네모를 지나는가
fn crosses(r: Rect, a: Point, b: Point) -> bool {
    let (mut enter, mut leave) = (0.0f32, 1.0f32);
    for (from, to, low, high) in [(a.x, b.x, r.x, r.right()), (a.y, b.y, r.y, r.bottom())] {
        let d = to - from;
        if d == 0.0 {
            if !(low..high).contains(&from) {
                return false;
            }
            continue;
        }
        let (one, other) = ((low - from) / d, (high - from) / d);
        enter = enter.max(one.min(other));
        leave = leave.min(one.max(other));
    }
    enter <= leave
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quick_stroke_touches_everything_on_its_way() {
        let cell = |n: f32| Rect::new(n * 30.0, 10.0, 24.0, 24.0);
        let (a, b) = (Point { x: 5.0, y: 20.0 }, Point { x: 200.0, y: 24.0 });
        assert!((0..7).all(|n| crosses(cell(n as f32), a, b)));
        assert!(!crosses(cell(8.0), a, b));
        let above = Point { x: 200.0, y: 5.0 };
        assert!(!crosses(cell(3.0), Point { x: 0.0, y: 5.0 }, above));
        assert!(crosses(cell(0.0), a, a));
    }
}
