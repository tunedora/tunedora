//! 콘솔에서 글쇠를 누르고 떼는 것을 받는다. 창이 생기기 전까지 쓴다.

use std::time::Duration;
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Console::{
    CONSOLE_MODE, ENABLE_EXTENDED_FLAGS, FOCUS_EVENT, GetConsoleMode, GetStdHandle, INPUT_RECORD,
    KEY_EVENT, LEFT_CTRL_PRESSED, RIGHT_CTRL_PRESSED, ReadConsoleInputW, STD_INPUT_HANDLE,
    SetConsoleMode, SetConsoleOutputCP,
};
use windows::Win32::System::Threading::WaitForSingleObject;

pub struct Console {
    input: HANDLE,
    before: CONSOLE_MODE,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Key(KeyEvent),
    /// 콘솔 창이 초점을 잃었다. 그 뒤에 떼는 글쇠는 오지 않는다
    FocusLost,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub down: bool,
    pub ctrl: bool,
    /// Windows의 가상 키 번호. 한글 상태여도 같다
    pub code: u16,
}

/// 콘솔에 한글이 제대로 나오게 한다
pub fn use_utf8() {
    const UTF8: u32 = 65001;
    // SAFETY: 숫자 하나를 넘긴다. 콘솔이 없으면 실패할 뿐이다.
    let _ = unsafe { SetConsoleOutputCP(UTF8) };
}

impl Console {
    /// 글쇠를 받을 콘솔이 없으면(파이프로 이었으면) `None`
    pub fn open() -> Option<Self> {
        let mut before = CONSOLE_MODE(0);
        // SAFETY: 표준 핸들을 얻고 살아 있는 지역 변수에 쓴다.
        unsafe {
            let input = GetStdHandle(STD_INPUT_HANDLE).ok()?;
            GetConsoleMode(input, &mut before).ok()?;
            // 줄 단위로 모으거나 화면에 되비추지 않게 한다
            // 마우스로 글자를 고르는 동안 출력이 막혀 메인이 서는 것도 함께 끈다
            SetConsoleMode(input, ENABLE_EXTENDED_FLAGS).ok()?;
            Some(Self { input, before })
        }
    }

    /// 글쇠 하나를 기다린다. 기한이 지나거나 다른 일이 오면 `None`
    pub fn next(&self, limit: Duration) -> Option<Input> {
        let ms = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX - 1);
        let mut record = [INPUT_RECORD::default()];
        let mut count = 0;
        // SAFETY: 표준 입력 핸들을 기다리고, 살아 있는 지역 변수에 한 칸만 읽는다.
        unsafe {
            if WaitForSingleObject(self.input, ms) != WAIT_OBJECT_0 {
                return None;
            }
            ReadConsoleInputW(self.input, &mut record, &mut count).ok()?;
            let [record] = record;
            // 종류에 맞는 칸만 읽는다
            match u32::from(record.EventType) {
                _ if count == 0 => None,
                KEY_EVENT => {
                    let key = record.Event.KeyEvent;
                    let ctrl = LEFT_CTRL_PRESSED | RIGHT_CTRL_PRESSED;
                    Some(Input::Key(KeyEvent {
                        down: key.bKeyDown.as_bool(),
                        ctrl: key.dwControlKeyState & ctrl != 0,
                        code: key.wVirtualKeyCode,
                    }))
                }
                FOCUS_EVENT if !record.Event.FocusEvent.bSetFocus.as_bool() => {
                    Some(Input::FocusLost)
                }
                _ => None,
            }
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY: `open`에서 얻은 핸들과 그때의 값이다.
        let _ = unsafe { SetConsoleMode(self.input, self.before) };
    }
}
