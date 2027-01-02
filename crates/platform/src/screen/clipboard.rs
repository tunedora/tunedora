//! 글을 복사하고 붙여 넣는다.

use std::time::Duration;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;

/// 열어 둔 클립보드. 버리면 닫는다
struct Open;

impl Open {
    fn by(window: HWND) -> Option<Self> {
        // 다른 프로그램이 잠깐 열고 있을 수 있다
        for _ in 0..5 {
            // SAFETY: 살아 있는 우리 창이다
            if unsafe { OpenClipboard(Some(window)) }.is_ok() {
                return Some(Self);
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        None
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: 연 것만 닫는다
        let _ = unsafe { CloseClipboard() };
    }
}

pub(super) fn read(window: HWND) -> Option<String> {
    let _open = Open::by(window)?;
    // SAFETY: 닫을 때까지 살아 있는 덩어리를 잠그고, 그 크기 안에서만 읽는다
    unsafe {
        let data = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0.into()).ok()?.0);
        let from = GlobalLock(data).cast::<u16>();
        if from.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(from, GlobalSize(data) / 2);
        let text = units.split(|u| *u == 0).next().unwrap_or_default();
        let text = String::from_utf16_lossy(text);
        let _ = GlobalUnlock(data);
        Some(text)
    }
}

/// 못 했으면 거짓
pub(super) fn write(window: HWND, text: &str) -> bool {
    let Some(_open) = Open::by(window) else {
        return false;
    };
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: 글이 들어갈 만큼 잡아 옮긴다. 넘겨주면 Windows의 것이 되고, 실패하면 우리가 해제한다
    unsafe {
        let _ = EmptyClipboard();
        let Ok(data) = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2) else {
            return false;
        };
        let to = GlobalLock(data).cast::<u16>();
        if !to.is_null() {
            to.copy_from_nonoverlapping(units.as_ptr(), units.len());
            let _ = GlobalUnlock(data);
            if SetClipboardData(CF_UNICODETEXT.0.into(), Some(HANDLE(data.0))).is_ok() {
                return true;
            }
        }
        let _ = GlobalFree(Some(data));
    }
    false
}
