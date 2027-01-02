//! 한글 조합. 글자가 사라지거나 쪼개지지 않게 하는 규칙은 모두 여기 있다.

use super::scene::Rect;
use super::window::Event;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, CPS_COMPLETE, GCS_COMPSTR,
    GCS_CURSORPOS, GCS_RESULTSTR, HIMC, IACE_DEFAULT, IME_COMPOSITION_STRING,
    ImmAssociateContextEx, ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME,
    ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow, NI_COMPOSITIONSTR,
};

/// 조합 중인 글을 기억했다가, 끝나는 모양이 어떻든 잃지 않고 넘긴다
#[derive(Default)]
pub(super) struct Composer {
    text: String,
    /// 우리가 먼저 넣은 글. 입력기가 뒤늦게 같은 것을 주면 한 번 버린다
    ahead: Option<String>,
}

/// 조합 창이 한 번에 알려 준 것
#[derive(Debug, Default, PartialEq)]
pub(super) struct Composition {
    /// 다 된 글
    pub done: Option<String>,
    /// 아직 조합 중인 글과 그 안의 커서(바이트)
    pub now: Option<(String, usize)>,
}

impl Composer {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// 새 조합이 시작됐다. 이제부터 오는 것은 모두 새 글이다
    pub fn start(&mut self) {
        self.ahead = None;
    }

    /// 다 된 글이 먼저다. "한" 다음에 "ㄱ"을 치면 둘이 함께 온다
    pub fn take(&mut self, c: Composition) -> Vec<Event> {
        let mut out = Vec::new();
        if let Some(done) = c.done {
            self.text.clear();
            if self.ahead.take().as_ref() != Some(&done) {
                out.push(Event::Text(done));
            }
        }
        if let Some((text, caret)) = c.now {
            self.text.clone_from(&text);
            out.push(Event::Compose { text, caret });
        }
        out
    }

    /// 조합이 끝났다. 다 된 글을 주지 않고 끝났으면 조합하던 글을 그대로 넣는다.
    ///
    /// 창을 벗어나거나 다른 곳을 누를 때 입력기가 마지막 글자를 말없이 버리는 일이 있다.
    /// 지우거나 취소한 것이면 그 전에 빈 글을 알려 주므로 여기서 되살아나지 않는다.
    pub fn end(&mut self) -> Vec<Event> {
        let left = std::mem::take(&mut self.text);
        let caret = 0;
        let clear = Event::Compose {
            text: String::new(),
            caret,
        };
        if left.is_empty() {
            vec![clear]
        } else {
            self.ahead = Some(left.clone());
            vec![Event::Text(left), clear]
        }
    }
}

/// 입력기의 문맥. 버리면 돌려준다
struct Context(HWND, HIMC);

impl Context {
    fn of(window: HWND) -> Option<Self> {
        // SAFETY: 살아 있는 우리 창이다
        let context = unsafe { ImmGetContext(window) };
        (!context.is_invalid()).then_some(Self(window, context))
    }

    fn text(&self, kind: IME_COMPOSITION_STRING) -> Option<String> {
        // SAFETY: 길이를 먼저 묻는다
        let bytes = unsafe { ImmGetCompositionStringW(self.1, kind, None, 0) };
        let bytes = u32::try_from(bytes).ok()?;
        let mut units = vec![0u16; bytes as usize / 2];
        // SAFETY: `units`에 들은 만큼 자리가 있다
        unsafe {
            let to = Some(units.as_mut_ptr().cast());
            ImmGetCompositionStringW(self.1, kind, to, bytes);
        }
        Some(String::from_utf16_lossy(&units))
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: `of`에서 받은 것을 한 번만 돌려준다
        let _ = unsafe { ImmReleaseContext(self.0, self.1) };
    }
}

/// `WM_IME_COMPOSITION`이 가리키는 것을 읽는다
pub(super) fn read(window: HWND, flags: u32) -> Composition {
    let Some(context) = Context::of(window) else {
        return Composition::default();
    };
    let has = |kind: IME_COMPOSITION_STRING| flags & kind.0 != 0;
    let done = has(GCS_RESULTSTR).then(|| context.text(GCS_RESULTSTR));
    // 조합을 다 지우면 표시 없이 오기도 한다
    let now = (has(GCS_COMPSTR) || flags == 0).then(|| context.text(GCS_COMPSTR));
    // SAFETY: 커서 자리는 값으로 돌려받는다
    let caret = unsafe { ImmGetCompositionStringW(context.1, GCS_CURSORPOS, None, 0) };
    Composition {
        done: done.flatten().filter(|t| !t.is_empty()),
        now: now.map(|text| {
            let text = text.unwrap_or_default();
            let caret = byte_of(&text, usize::try_from(caret & 0xffff).unwrap_or(0));
            (text, caret)
        }),
    }
}

/// UTF-16으로 센 자리를 바이트로 바꾼다
fn byte_of(text: &str, unit: usize) -> usize {
    let mut seen = 0;
    for (byte, c) in text.char_indices() {
        if seen >= unit {
            return byte;
        }
        seen += c.len_utf16();
    }
    text.len()
}

/// 조합하던 것을 지금 끝낸다. 부르는 동안 창이 `WM_IME_COMPOSITION`을 받는다
pub(super) fn finish(window: HWND) {
    if let Some(context) = Context::of(window) {
        // SAFETY: 받은 문맥이다
        let _ = unsafe { ImmNotifyIME(context.1, NI_COMPOSITIONSTR, CPS_COMPLETE, 0) };
    }
}

/// 글을 받지 않는 동안에는 입력기를 떼어 둔다. 한글 상태여도 단축키와 건반이 그대로 온다
pub(super) fn set_enabled(window: HWND, on: bool) {
    let flags = if on { IACE_DEFAULT } else { 0 };
    // SAFETY: 살아 있는 우리 창이다
    let _ = unsafe { ImmAssociateContextEx(window, HIMC::default(), flags) };
}

/// 한자 창이 커서를 가리지 않고 그 옆에 뜨게 한다. `caret`은 픽셀이다
pub(super) fn place(window: HWND, caret: Rect) {
    let Some(context) = Context::of(window) else {
        return;
    };
    let at = POINT {
        x: caret.x as i32,
        y: caret.y as i32,
    };
    let area = RECT {
        left: at.x,
        top: at.y,
        right: caret.right() as i32,
        bottom: caret.bottom() as i32,
    };
    let composition = COMPOSITIONFORM {
        dwStyle: CFS_POINT,
        ptCurrentPos: at,
        rcArea: area,
    };
    let candidate = CANDIDATEFORM {
        dwIndex: 0,
        dwStyle: CFS_EXCLUDE,
        ptCurrentPos: at,
        rcArea: area,
    };
    // SAFETY: 받은 문맥과 살아 있는 구조체다
    unsafe {
        let _ = ImmSetCompositionWindow(context.1, &raw const composition);
        let _ = ImmSetCandidateWindow(context.1, &raw const candidate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(done: &str, now: Option<&str>) -> Composition {
        Composition {
            done: (!done.is_empty()).then(|| done.to_owned()),
            now: now.map(|t| (t.to_owned(), t.len())),
        }
    }

    /// 사건을 받아 글 칸처럼 쌓는다
    fn typed(events: &[Event]) -> (String, String) {
        let (mut text, mut now) = (String::new(), String::new());
        for e in events {
            match e {
                Event::Text(t) => {
                    text += t;
                    now.clear();
                }
                Event::Compose { text, .. } => now.clone_from(text),
                _ => {}
            }
        }
        (text, now)
    }

    #[test]
    fn two_set_hangul_comes_through_whole() {
        let mut c = Composer::default();
        // ㅎ 하 한 | 그 글 | 끝
        let steps = [
            step("", Some("ㅎ")),
            step("", Some("하")),
            step("", Some("한")),
            step("한", Some("ㄱ")),
            step("", Some("그")),
            step("", Some("글")),
            step("글", None),
        ];
        let mut events: Vec<Event> = steps.into_iter().flat_map(|s| c.take(s)).collect();
        events.extend(c.end());
        assert_eq!(typed(&events), ("한글".into(), String::new()));
    }

    /// 입력기가 마지막 글자를 주지 않고 끝내도 잃지 않는다
    #[test]
    fn the_last_syllable_survives_an_abrupt_end() {
        let mut c = Composer::default();
        let mut events = c.take(step("", Some("한")));
        events.extend(c.end());
        events.extend(c.end()); // 두 번 끝나도 한 번만 넣는다
        assert_eq!(typed(&events), ("한".into(), String::new()));
    }

    /// 우리가 먼저 넣은 글자를 입력기가 뒤늦게 주어도 한 번만 들어간다. 그 뒤에 같은 글자를 새로 치면 들어간다
    #[test]
    fn a_late_answer_does_not_type_twice() {
        let mut c = Composer::default();
        let mut events = c.take(step("", Some("한")));
        events.extend(c.end());
        events.extend(c.take(step("한", None)));
        c.start();
        events.extend(c.take(step("", Some("한"))));
        events.extend(c.take(step("한", None)));
        events.extend(c.end());
        assert_eq!(typed(&events), ("한한".into(), String::new()));
    }

    #[test]
    fn what_was_erased_does_not_come_back() {
        let mut c = Composer::default();
        let mut events = c.take(step("", Some("하")));
        events.extend(c.take(step("", Some("ㅎ"))));
        events.extend(c.take(step("", Some(""))));
        events.extend(c.end());
        assert_eq!(typed(&events), (String::new(), String::new()));
    }

    #[test]
    fn caret_is_counted_in_bytes() {
        assert_eq!(byte_of("한글", 1), 3);
        assert_eq!(byte_of("한글", 9), 6);
        assert_eq!(byte_of("👍a", 2), 4);
    }
}
