//! 창과 거기로 들어오는 것.
//!
//! 창 함수는 들어온 것을 줄에 세우기만 한다. 앱은 줄에서 하나씩 꺼내 받는다. Windows는 우리가 부른 함수
//! 안에서 창 함수를 다시 부르는 일이 많아서, 그 자리에서 앱을 부르면 앱이 자기 안으로 다시 들어온다.

use super::clipboard;
use super::ime::{self, Composer};
use super::paint::Canvas;
use super::scene::{Color, Point, Rect, Scene};
use super::text::Fonts;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{
    COLORREF, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateSolidBrush, ScreenToClient, ValidateRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
    GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::Ime::ISC_SHOWUICOMPOSITIONWINDOW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

/// 함께 누르고 있는 글쇠
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// 글쇠. 글자를 넣는 데는 쓰지 않는다. 글자는 [`Event::Text`]로 온다
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Key {
    /// 글쇠에 적힌 것. `b'S'`나 [`Key::ENTER`] 같은 값이다
    pub code: u16,
    /// 자판에서의 자리. 글자판이 달라도 같다. 건반으로 쓸 때 본다
    pub place: u16,
}

impl Key {
    pub const BACKSPACE: u16 = 0x08;
    pub const TAB: u16 = 0x09;
    pub const ENTER: u16 = 0x0d;
    pub const ESCAPE: u16 = 0x1b;
    pub const SPACE: u16 = 0x20;
    pub const END: u16 = 0x23;
    pub const HOME: u16 = 0x24;
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
    pub const DELETE: u16 = 0x2e;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Move(Point),
    /// 두 번 누르면 `clicks`가 2다
    Press {
        button: Button,
        at: Point,
        clicks: u8,
    },
    Release {
        button: Button,
        at: Point,
    },
    /// 잡고 있는 동안([`Window::grab`]) 움직인 만큼. 화면 끝에서도 멈추지 않는다
    Drag {
        dx: f32,
        dy: f32,
    },
    /// 마우스가 창 밖으로 나갔다
    Leave,
    /// 누르고 있던 것을 빼앗겼다. 다른 창이 앞으로 왔을 때다
    Cancel,
    /// 한 칸이 1이다. 위와 왼쪽이 양수다
    Wheel {
        at: Point,
        dx: f32,
        dy: f32,
    },
    Key {
        key: Key,
        down: bool,
        /// 누르고 있어서 되풀이된 것이다
        repeat: bool,
    },
    /// 다 된 글자
    Text(String),
    /// 조합 중인 글자. 비어 있으면 조합이 없다
    Compose {
        text: String,
        /// 바이트 자리
        caret: usize,
    },
    Focus(bool),
    /// 크기나 배율이 바뀌었다
    Resize,
    /// 닫기 단추를 눌렀다. 그만두려면 [`Window::close`]를 부른다
    Close,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Arrow,
    Hand,
    Text,
    LeftRight,
    UpDown,
}

/// 다음에 언제 다시 그릴지
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// 무엇이 들어올 때까지 가만히 있는다
    Wait,
    /// 화면이 새로 그려질 때마다
    EveryFrame,
    After(Duration),
}

pub trait App {
    /// 사건 하나를 받고 화면을 적는다. 사건을 다 받으면 `None`으로 한 번 더 부르고, 그때 적은 것을 그린다.
    fn update(
        &mut self,
        window: &Window,
        fonts: &mut Fonts,
        scene: &mut Scene,
        event: Option<&Event>,
    ) -> Next;
}

/// 창을 만들 때 정하는 것
pub struct Options<'a> {
    pub title: &'a str,
    /// 배율 100%에서의 크기
    pub size: (f32, f32),
    pub background: Color,
    /// 거짓이면 화면에 띄우지 않는다. 시험에서 쓴다
    pub visible: bool,
}

/// 앱이 창에 부탁하는 것
pub struct Window {
    handle: HWND,
    scale: Cell<f32>,
    /// 픽셀
    size: Cell<(u32, u32)>,
    queue: RefCell<VecDeque<Event>>,
    composer: RefCell<Composer>,
    /// 두 번에 나눠 온 글자의 앞부분
    half: Cell<Option<u16>>,
    cursor: Cell<Cursor>,
    /// 마우스가 창 안에 있다
    inside: Cell<bool>,
    /// 누르고 있는 단추의 수
    held: Cell<u32>,
    /// 잡고 있으면 그 자리(화면 픽셀)
    grabbed: Cell<Option<POINT>>,
    typing: Cell<bool>,
    closed: Cell<bool>,
    /// 다시 그린 횟수
    painted: Cell<u64>,
}

impl Window {
    /// 배율 100%로 센 크기
    pub fn size(&self) -> (f32, f32) {
        let (w, h) = self.size.get();
        (w as f32 / self.scale.get(), h as f32 / self.scale.get())
    }

    pub fn scale(&self) -> f32 {
        self.scale.get()
    }

    pub fn mods(&self) -> Mods {
        // SAFETY: 이 스레드가 마지막으로 꺼낸 입력 때의 상태를 묻는다
        let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0.into()) } < 0;
        Mods {
            ctrl: down(VK_CONTROL),
            shift: down(VK_SHIFT),
            alt: down(VK_MENU),
        }
    }

    pub fn set_cursor(&self, cursor: Cursor) {
        if self.cursor.replace(cursor) != cursor && self.inside.get() {
            self.show_cursor();
        }
    }

    fn show_cursor(&self) {
        let name = match self.cursor.get() {
            Cursor::Arrow => IDC_ARROW,
            Cursor::Hand => IDC_HAND,
            Cursor::Text => IDC_IBEAM,
            Cursor::LeftRight => IDC_SIZEWE,
            Cursor::UpDown => IDC_SIZENS,
        };
        let hidden = self.grabbed.get().is_some();
        // SAFETY: Windows에 늘 있는 모양이다
        unsafe {
            let shape = LoadCursorW(None, name).ok().filter(|_| !hidden);
            SetCursor(shape);
        }
    }

    /// 마우스를 그 자리에 잡아 두고 움직인 만큼만 받는다. 단추를 떼면 풀린다
    pub fn grab(&self) {
        let mut at = POINT::default();
        // SAFETY: 자리를 적을 곳을 준다
        if unsafe { GetCursorPos(&raw mut at) }.is_ok() {
            self.grabbed.set(Some(at));
            self.show_cursor();
        }
    }

    /// 글을 받기 시작하거나 그친다. 받지 않는 동안에는 한글 상태여도 글쇠가 그대로 온다
    pub fn set_typing(&self, on: bool) {
        if self.typing.replace(on) != on {
            if !on {
                self.finish_typing();
            }
            ime::set_enabled(self.handle, on);
        }
    }

    /// 글 칸의 커서가 있는 곳. 한자를 고르는 창이 그 옆에 뜬다
    pub fn set_caret(&self, caret: Rect) {
        let s = self.scale.get();
        let (x, y) = (caret.x * s, caret.y * s);
        ime::place(self.handle, Rect::new(x, y, caret.w * s, caret.h * s));
    }

    /// 조합하던 글자를 지금 넣는다. 다음에 받을 사건에 [`Event::Text`]로 온다
    pub fn finish_typing(&self) {
        if !self.composer.borrow().is_empty() {
            ime::finish(self.handle);
            // 입력기가 답하지 않아도 조합하던 글자는 지금 들어가야 한다
            self.end_composing();
        }
    }

    pub fn copy(&self, text: &str) {
        clipboard::write(self.handle, text);
    }

    /// 복사해 둔 글이 있으면 [`Event::Text`]로 온다
    pub fn paste(&self) {
        if let Some(text) = clipboard::read(self.handle).filter(|t| !t.is_empty()) {
            self.push(Event::Text(text));
        }
    }

    /// 이번 일을 마치면 창을 닫는다
    pub fn close(&self) {
        self.closed.set(true);
    }

    /// 지금까지 화면을 다시 그린 횟수
    pub fn painted(&self) -> u64 {
        self.painted.get()
    }

    fn push(&self, event: Event) {
        let mut queue = self.queue.borrow_mut();
        // 밀린 움직임은 마지막 것만 본다
        match (queue.back_mut(), &event) {
            (Some(Event::Move(last)), Event::Move(now)) => *last = *now,
            (Some(Event::Drag { dx, dy }), Event::Drag { dx: x, dy: y }) => {
                *dx += x;
                *dy += y;
            }
            (Some(Event::Resize), Event::Resize) => {}
            _ => queue.push_back(event),
        }
    }

    fn compose(&self, flags: u32) {
        let read = ime::read(self.handle, flags);
        let events = self.composer.borrow_mut().take(read);
        events.into_iter().for_each(|e| self.push(e));
    }

    fn end_composing(&self) {
        let events = self.composer.borrow_mut().end();
        events.into_iter().for_each(|e| self.push(e));
    }

    /// 픽셀로 온 자리를 배율 100%로 바꾼다
    fn place(&self, x: i32, y: i32) -> Point {
        let s = self.scale.get();
        Point {
            x: x as f32 / s,
            y: y as f32 / s,
        }
    }

    fn measure(&self) {
        let mut r = RECT::default();
        // SAFETY: 살아 있는 창이고 적을 곳을 준다
        let dpi = unsafe {
            let _ = GetClientRect(self.handle, &raw mut r);
            GetDpiForWindow(self.handle)
        };
        self.scale.set(dpi.max(96) as f32 / 96.0);
        self.size
            .set((r.right.max(0) as u32, r.bottom.max(0) as u32));
        self.push(Event::Resize);
    }

    fn press(&self, button: Button, clicks: u8, l: LPARAM) {
        // 조합하던 글자를 먼저 넣는다. 그러지 않으면 누른 자리로 따라간다
        self.finish_typing();
        if self.held.replace(self.held.get() + 1) == 0 {
            // SAFETY: 살아 있는 우리 창이다
            unsafe { SetCapture(self.handle) };
        }
        let at = self.at(l);
        self.push(Event::Press { button, at, clicks });
    }

    fn release(&self, button: Button, l: LPARAM) {
        let held = self.held.get().saturating_sub(1);
        self.held.set(held);
        if held == 0 {
            self.let_go();
            // SAFETY: 잡은 것을 놓을 뿐이다
            let _ = unsafe { ReleaseCapture() };
        }
        let at = self.at(l);
        self.push(Event::Release { button, at });
    }

    /// 잡았던 마우스를 놓는다. 마우스는 잡은 자리에서 다시 보인다
    fn let_go(&self) {
        if self.grabbed.take().is_some() {
            self.show_cursor();
        }
    }

    fn at(&self, l: LPARAM) -> Point {
        let (x, y) = halves(l);
        self.place(x, y)
    }

    fn moved(&self, l: LPARAM) {
        if !self.inside.replace(true) {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.handle,
                dwHoverTime: 0,
            };
            // SAFETY: 살아 있는 창이다
            let _ = unsafe { TrackMouseEvent(&raw mut track) };
        }
        let Some(anchor) = self.grabbed.get() else {
            return self.push(Event::Move(self.at(l)));
        };
        let (x, y) = halves(l);
        let mut now = POINT { x, y };
        // SAFETY: 살아 있는 창이고 그 자리에 적는다
        let _ = unsafe { ClientToScreen(self.handle, &raw mut now) };
        let (dx, dy) = (now.x - anchor.x, now.y - anchor.y);
        if (dx, dy) != (0, 0) {
            let s = self.scale.get();
            self.push(Event::Drag {
                dx: dx as f32 / s,
                dy: dy as f32 / s,
            });
            // SAFETY: 잡은 자리로 되돌린다. 그래서 화면 끝에 닿지 않는다
            let _ = unsafe { SetCursorPos(anchor.x, anchor.y) };
        }
    }

    /// 두 번에 나눠 온 글자를 이어 붙인다
    fn character(&self, unit: u16) {
        let units = match self.half.take() {
            Some(high) => vec![high, unit],
            None if (0xd800..0xdc00).contains(&unit) => return self.half.set(Some(unit)),
            None => vec![unit],
        };
        let text: String = char::decode_utf16(units).filter_map(|c| c.ok()).collect();
        // 엔터나 지우기 같은 것은 글쇠로 온다
        if !text.is_empty() && !text.contains(char::is_control) {
            self.push(Event::Text(text));
        }
    }

    fn key(&self, w: WPARAM, l: LPARAM, down: bool) {
        let key = Key {
            code: w.0 as u16,
            place: (l.0 >> 16 & 0x1ff) as u16,
        };
        let repeat = down && l.0 >> 30 & 1 == 1;
        self.push(Event::Key { key, down, repeat });
    }

    fn lose_hold(&self) {
        if self.held.replace(0) > 0 {
            self.let_go();
            self.push(Event::Cancel);
        }
    }
}

fn halves(l: LPARAM) -> (i32, i32) {
    (i32::from(l.0 as i16), i32::from((l.0 >> 16) as i16))
}

/// 창과 앱을 이어서 돌리는 것
pub struct Stage {
    window: Rc<Window>,
    /// 도는 동안 빌려 둔다. 창 함수가 그 안에서 다시 부르면 아무것도 하지 않는다
    parts: RefCell<Parts>,
}

struct Parts {
    app: Box<dyn App>,
    canvas: Canvas,
    fonts: Fonts,
    scene: Scene,
    /// 장면을 다시 적어야 한다
    stale: bool,
    /// 다시 적었는데 아직 그리지 않았다
    unpainted: bool,
    /// 이때가 되면 다시 적는다
    due: Option<Instant>,
}

const CLASS: PCWSTR = w!("TunedoraWindow");
/// 창을 끌거나 크기를 바꾸는 동안 쓰는 타이머
const MODAL: usize = 1;

impl Stage {
    pub fn new(options: &Options, app: Box<dyn App>) -> Result<Box<Self>> {
        let window = Rc::new(Window {
            handle: create(options)?,
            scale: Cell::new(1.0),
            size: Cell::new((0, 0)),
            queue: RefCell::default(),
            composer: RefCell::default(),
            half: Cell::new(None),
            cursor: Cell::default(),
            inside: Cell::new(false),
            held: Cell::new(0),
            grabbed: Cell::new(None),
            typing: Cell::new(false),
            closed: Cell::new(false),
            painted: Cell::new(0),
        });
        window.measure();
        let stage = Box::new(Self {
            parts: RefCell::new(Parts {
                app,
                canvas: Canvas::new(window.handle, window.size.get())?,
                fonts: Fonts::new()?,
                scene: Scene::new(options.background),
                stale: true,
                unpainted: false,
                due: None,
            }),
            window,
        });
        let handle = stage.window.handle;
        // SAFETY: `stage`는 상자에 있어 움직이지 않고, 사라질 때 창을 먼저 없앤다
        unsafe {
            SetWindowLongPtrW(handle, GWLP_USERDATA, ptr::from_ref(&*stage) as isize);
        }
        ime::set_enabled(handle, false);
        stage.step()?;
        if options.visible {
            // SAFETY: 살아 있는 창이다. 첫 장을 그린 뒤에 띄워서 빈 창이 보이지 않는다
            let _ = unsafe { ShowWindow(handle, SW_SHOW) };
        }
        Ok(stage)
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    /// 쌓인 사건을 앱에 주고, 그릴 것이 있으면 그린다
    pub fn step(&self) -> Result<()> {
        let Ok(mut parts) = self.parts.try_borrow_mut() else {
            return Ok(());
        };
        parts.step(&self.window)
    }

    /// 사람이 한 것처럼 사건을 넣는다
    pub fn send(&self, event: Event) -> Result<()> {
        self.window.push(event);
        self.step()
    }

    /// 들어온 것을 꺼내 창 함수에 준다. 그만두라고 했으면 거짓
    fn pump() -> bool {
        let mut msg = MSG::default();
        // SAFETY: 이 스레드의 줄에서 꺼내 그대로 넘긴다
        unsafe {
            while PeekMessageW(&raw mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&raw const msg);
                DispatchMessageW(&raw const msg);
            }
        }
        true
    }

    /// 창을 닫을 때까지 돈다
    pub fn run(&self) -> Result<()> {
        while Self::pump() {
            self.step()?;
            if self.window.closed.get() {
                break;
            }
            self.wait();
        }
        Ok(())
    }

    /// 무엇이 들어오거나, 정한 때가 되거나, 밀린 그림을 낼 수 있을 때까지 잔다
    fn wait(&self) {
        let parts = self.parts.borrow();
        if !self.window.queue.borrow().is_empty() {
            return;
        }
        let late = (parts.stale || parts.unpainted) && self.window.size.get() != (0, 0);
        let ready = [parts.canvas.ready()];
        let handles = late.then_some(&ready[..]);
        let limit = parts.due.map_or(INFINITE, |due| {
            let left = due.saturating_duration_since(Instant::now());
            // 모자라게 자면 제자리를 돈다
            u32::try_from(left.as_micros().div_ceil(1000)).unwrap_or(INFINITE)
        });
        drop(parts);
        // SAFETY: 핸들은 창이 사는 동안 살아 있다
        unsafe {
            MsgWaitForMultipleObjectsEx(handles, limit, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
}

const INFINITE: u32 = u32::MAX;

impl Parts {
    fn step(&mut self, window: &Window) -> Result<()> {
        loop {
            // 받는 동안 새 사건이 생길 수 있다
            let event = window.queue.borrow_mut().pop_front();
            let Some(event) = event else { break };
            self.update(window, Some(&event));
            self.stale = true;
        }
        let (size, now) = (window.size.get(), Instant::now());
        let shown = size.0 > 0 && size.1 > 0;
        let due = self.due.is_some_and(|due| now >= due);
        // 창이 가려지면 그릴 차례가 오지 않는다. 그래도 정한 때에는 앱을 부른다. 소리 엔진을 돌보는 일이
        // 거기 얹혀 있다
        if due || (self.stale && shown && self.canvas.is_ready()) {
            let next = self.update(window, None);
            self.fonts.turn();
            (self.stale, self.unpainted) = (next == Next::EveryFrame, true);
            self.due = match next {
                Next::Wait => None,
                Next::After(wait) => Some(now + wait),
                Next::EveryFrame => Some(now + Duration::from_millis(50)),
            };
        }
        if self.unpainted && shown && self.canvas.is_ready() {
            self.unpainted = false;
            if self.canvas.paint(&self.scene, size, window.scale.get())? {
                window.painted.set(window.painted.get() + 1);
            }
        }
        Ok(())
    }

    fn update(&mut self, window: &Window, event: Option<&Event>) -> Next {
        self.scene.clear();
        let (fonts, scene) = (&mut self.fonts, &mut self.scene);
        self.app.update(window, fonts, scene, event)
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let handle = self.window.handle;
        // SAFETY: 창 함수가 사라진 것을 보지 않게 먼저 떼고 없앤다
        unsafe {
            SetWindowLongPtrW(handle, GWLP_USERDATA, 0);
            let _ = DestroyWindow(handle);
        }
    }
}

/// 창을 띄우고 닫을 때까지 돈다
pub fn run(options: &Options, app: Box<dyn App>) -> Result<()> {
    Stage::new(options, app)?.run()
}

fn create(options: &Options) -> Result<HWND> {
    let [r, g, b, _] = options.background.0;
    let back = COLORREF(u32::from_le_bytes([r, g, b, 0]));
    let title: Vec<u16> = options.title.encode_utf16().chain([0]).collect();
    // SAFETY: 이름은 끝이 0이고, 구조체는 부르는 동안 살아 있다
    unsafe {
        // 이미 정했으면 실패한다. 그래도 괜찮다
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hbrBackground: CreateSolidBrush(back),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&raw const class) == 0 {
            let e = GetLastError();
            if e != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS {
                return Err(e.into());
            }
        }
        let (dpi, style) = (GetDpiForSystem(), WS_OVERLAPPEDWINDOW);
        let pixels = |v: f32| (v * dpi as f32 / 96.0).round() as i32;
        let mut frame = RECT {
            right: pixels(options.size.0),
            bottom: pixels(options.size.1),
            ..Default::default()
        };
        AdjustWindowRectExForDpi(&raw mut frame, style, false, WINDOW_EX_STYLE(0), dpi)?;
        let handle = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            PCWSTR(title.as_ptr()),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            frame.right - frame.left,
            frame.bottom - frame.top,
            None,
            None,
            Some(instance),
            None,
        )?;
        // 제목 줄도 어둡게. 옛 Windows에서는 안 될 뿐이다
        let (dark, size) = (1u32, 4);
        let value = (&raw const dark).cast::<c_void>();
        let _ = DwmSetWindowAttribute(handle, DWMWA_USE_IMMERSIVE_DARK_MODE, value, size);
        let value = (&raw const back).cast::<c_void>();
        let _ = DwmSetWindowAttribute(handle, DWMWA_CAPTION_COLOR, value, size);
        Ok(handle)
    }
}

unsafe extern "system" fn window_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: `Stage::new`가 넣은 것이고, 사라지기 전에 0으로 되돌린다
    let stage = unsafe { (GetWindowLongPtrW(h, GWLP_USERDATA) as *const Stage).as_ref() };
    if let Some(stage) = stage
        && let Some(answer) = stage.take(msg, w, l)
    {
        return answer;
    }
    // SAFETY: 받은 것을 그대로 넘긴다
    unsafe { DefWindowProcW(h, msg, w, l) }
}

impl Stage {
    /// 우리가 맡는 것이면 답을 돌려준다
    fn take(&self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let window = &*self.window;
        let done = Some(LRESULT(0));
        match msg {
            WM_MOUSEMOVE => window.moved(l),
            WM_MOUSELEAVE => {
                window.inside.set(false);
                window.push(Event::Leave);
            }
            WM_LBUTTONDOWN => window.press(Button::Left, 1, l),
            WM_LBUTTONDBLCLK => window.press(Button::Left, 2, l),
            WM_LBUTTONUP => window.release(Button::Left, l),
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => window.press(Button::Right, 1, l),
            WM_RBUTTONUP => window.release(Button::Right, l),
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => window.press(Button::Middle, 1, l),
            WM_MBUTTONUP => window.release(Button::Middle, l),
            WM_CAPTURECHANGED => window.lose_hold(),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                // 바퀴만 화면의 자리로 온다
                let (x, y) = halves(l);
                let mut at = POINT { x, y };
                // SAFETY: 살아 있는 창이고 그 자리에 적는다
                let _ = unsafe { ScreenToClient(window.handle, &raw mut at) };
                let turns = f32::from((w.0 >> 16) as i16) / WHEEL_DELTA as f32;
                let (dx, dy) = match msg {
                    WM_MOUSEWHEEL => (0.0, turns),
                    _ => (-turns, 0.0),
                };
                let at = window.place(at.x, at.y);
                window.push(Event::Wheel { at, dx, dy });
            }
            WM_SETCURSOR if l.0 as u16 == HTCLIENT as u16 => {
                window.show_cursor();
                return Some(LRESULT(1));
            }
            WM_KEYDOWN => window.key(w, l, true),
            WM_KEYUP => window.key(w, l, false),
            WM_SYSKEYDOWN | WM_SYSKEYUP => {
                // Alt+F4처럼 Windows가 맡는 것도 있어서 끝까지 보낸다
                window.key(w, l, msg == WM_SYSKEYDOWN);
                return None;
            }
            WM_CHAR => window.character(w.0 as u16),
            WM_IME_SETCONTEXT => {
                // 조합 중인 글자는 우리가 그린다
                let shown = LPARAM(l.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
                // SAFETY: 표시 하나만 끄고 그대로 넘긴다
                return Some(unsafe { DefWindowProcW(window.handle, msg, w, shown) });
            }
            WM_IME_STARTCOMPOSITION => {}
            WM_IME_COMPOSITION => window.compose(l.0 as u32),
            WM_IME_ENDCOMPOSITION => window.end_composing(),
            WM_SETFOCUS => window.push(Event::Focus(true)),
            WM_KILLFOCUS => {
                window.finish_typing();
                window.push(Event::Focus(false));
            }
            WM_SIZE => {
                window.measure();
                let _ = self.step();
            }
            WM_DPICHANGED => {
                // SAFETY: Windows가 알맞은 자리를 여기에 담아 준다
                let r = unsafe { *(l.0 as *const RECT) };
                let (width, height) = (r.right - r.left, r.bottom - r.top);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                // SAFETY: 살아 있는 창이다
                let _ = unsafe {
                    SetWindowPos(window.handle, None, r.left, r.top, width, height, flags)
                };
                window.measure();
            }
            WM_PAINT => {
                // 그림은 우리가 낸 것이 남아 있다
                // SAFETY: 살아 있는 창이다
                let _ = unsafe { ValidateRect(Some(window.handle), None) };
            }
            WM_ERASEBKGND => return Some(LRESULT(1)),
            // 창을 끄는 동안에는 Windows가 줄을 대신 돌린다. 그동안에도 미터는 움직여야 한다
            WM_ENTERSIZEMOVE => {
                // SAFETY: 살아 있는 창이다
                unsafe { SetTimer(Some(window.handle), MODAL, 10, None) };
            }
            WM_EXITSIZEMOVE => {
                // SAFETY: 살아 있는 창이다
                let _ = unsafe { KillTimer(Some(window.handle), MODAL) };
            }
            WM_TIMER if w.0 == MODAL => {
                let _ = self.step();
            }
            WM_GETMINMAXINFO => {
                let s = window.scale.get();
                // SAFETY: Windows가 적을 곳을 준다
                let info = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize = POINT {
                    x: (640.0 * s) as i32,
                    y: (400.0 * s) as i32,
                };
            }
            WM_CLOSE => window.push(Event::Close),
            _ => return None,
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::Ime::{
        ImmGetContext, ImmReleaseContext, ImmSetCompositionStringW, SCS_SETSTR,
    };

    const INK: Color = Color::rgb(0xf0_8a_4b);

    /// 받은 것을 적어 두고, 글 칸처럼 글을 쌓아 네모로 그린다
    #[derive(Default)]
    struct Diary {
        seen: Vec<Event>,
        text: String,
        next: Option<Next>,
    }

    struct Shared(Rc<RefCell<Diary>>);

    impl App for Shared {
        fn update(
            &mut self,
            _window: &Window,
            _fonts: &mut Fonts,
            scene: &mut Scene,
            event: Option<&Event>,
        ) -> Next {
            let mut d = self.0.borrow_mut();
            if let Some(event) = event {
                d.seen.push(event.clone());
                if let Event::Text(t) = event {
                    d.text += t;
                }
            }
            scene.fill(
                Rect::new(10.0, 10.0, 5.0 * d.text.len() as f32, 20.0),
                0.0,
                INK,
            );
            d.next.unwrap_or(Next::Wait)
        }
    }

    fn stage() -> (Box<Stage>, Rc<RefCell<Diary>>) {
        let diary = Rc::new(RefCell::new(Diary::default()));
        let options = Options {
            title: "시험",
            size: (300.0, 200.0),
            background: Color::rgb(0x1c_1d_20),
            visible: false,
        };
        let stage = Stage::new(&options, Box::new(Shared(Rc::clone(&diary)))).unwrap();
        settle(&stage);
        diary.borrow_mut().seen.clear();
        (stage, diary)
    }

    /// 밀린 그림까지 다 낼 때까지 돈다
    fn settle(stage: &Stage) {
        for _ in 0..200 {
            Stage::pump();
            stage.step().unwrap();
            let idle = !stage.parts.borrow().stale && !stage.parts.borrow().unpainted;
            if idle && stage.window.queue.borrow().is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("그리기가 끝나지 않는다");
    }

    fn message(stage: &Stage, msg: u32, w: usize, l: isize) {
        // SAFETY: 우리 창에 Windows가 보내는 것과 같은 모양으로 보낸다
        unsafe { SendMessageW(stage.window.handle, msg, Some(WPARAM(w)), Some(LPARAM(l))) };
    }

    fn at(x: i32, y: i32) -> isize {
        (y << 16 | x) as isize
    }

    /// 가만히 있으면 한 번도 다시 그리지 않는다
    #[test]
    fn an_idle_window_never_paints() {
        let (stage, diary) = stage();
        let before = stage.window.painted();
        for n in 0..50 {
            // 움직여도 달라지는 것이 없으면 그리지 않는다
            message(&stage, WM_MOUSEMOVE, 0, at(50 + n, 60));
            stage.step().unwrap();
        }
        settle(&stage);
        assert_eq!(stage.window.painted(), before);
        assert!(!diary.borrow().seen.is_empty());
        stage.send(Event::Text("가".into())).unwrap();
        settle(&stage);
        assert_eq!(stage.window.painted(), before + 1);
    }

    /// 조합하다가 다른 곳을 누르면, 글자가 먼저 들어가고 그다음에 누른 것이 온다
    #[test]
    fn a_click_while_composing_keeps_the_syllable_in_its_place() {
        let (stage, diary) = stage();
        stage.window.set_typing(true);
        compose(&stage, "한");
        message(&stage, WM_LBUTTONDOWN, 1, at(40, 40));
        message(&stage, WM_LBUTTONUP, 0, at(40, 40));
        settle(&stage);
        let diary = diary.borrow();
        let text = diary
            .seen
            .iter()
            .position(|e| *e == Event::Text("한".into()));
        let press = diary
            .seen
            .iter()
            .position(|e| matches!(e, Event::Press { .. }));
        assert_eq!(diary.text, "한", "{:?}", diary.seen);
        assert!(text.unwrap() < press.unwrap(), "{:?}", diary.seen);
    }

    /// 진짜 입력기의 문맥에 글을 넣는다. 입력기가 받지 않으면 메시지만이라도 흉내 낸다
    fn compose(stage: &Stage, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let window = stage.window.handle;
        // SAFETY: 살아 있는 우리 창의 문맥이고, 글은 부르는 동안 살아 있다
        let set = unsafe {
            let context = ImmGetContext(window);
            let from = Some(units.as_ptr().cast());
            let bytes = units.len() as u32 * 2;
            let set = ImmSetCompositionStringW(context, SCS_SETSTR, from, bytes, None, 0);
            let _ = ImmReleaseContext(window, context);
            set.as_bool()
        };
        Stage::pump();
        if !set || stage.window.composer.borrow().is_empty() {
            let caret = text.len();
            let now = Some((text.to_owned(), caret));
            let c = ime::Composition { done: None, now };
            let events = stage.window.composer.borrow_mut().take(c);
            events.into_iter().for_each(|e| stage.window.push(e));
        }
    }

    #[test]
    fn halves_of_a_character_are_joined() {
        let (stage, diary) = stage();
        for unit in "a👍\r\u{8}글".encode_utf16() {
            message(&stage, WM_CHAR, unit.into(), 0);
        }
        settle(&stage);
        assert_eq!(diary.borrow().text, "a👍글");
    }

    #[test]
    fn losing_the_mouse_mid_press_is_told_once() {
        let (stage, diary) = stage();
        message(&stage, WM_LBUTTONDOWN, 1, at(40, 40));
        message(&stage, WM_CAPTURECHANGED, 0, 0);
        message(&stage, WM_CAPTURECHANGED, 0, 0);
        settle(&stage);
        let seen = &diary.borrow().seen;
        assert_eq!(seen.iter().filter(|e| **e == Event::Cancel).count(), 1);
    }

    #[test]
    fn it_paints_when_asked_and_stops_when_not() {
        let (stage, diary) = stage();
        diary.borrow_mut().next = Some(Next::After(Duration::from_millis(5)));
        stage.send(Event::Leave).unwrap();
        settle(&stage);
        let due = stage.parts.borrow().due;
        assert!(due.is_some());
        std::thread::sleep(Duration::from_millis(8));
        diary.borrow_mut().next = None;
        diary.borrow_mut().text = "x".into();
        let before = stage.window.painted();
        settle(&stage);
        assert!(stage.window.painted() > before || stage.parts.borrow().due.is_none());
    }
}
