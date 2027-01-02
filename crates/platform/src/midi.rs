//! 미디 입력. 드라이버가 부를 때마다 시각을 붙여 큐에 넣기만 한다.

use crate::now;
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use tunedora_base::midi::MidiMsg;
use tunedora_base::ring::Producer;
use windows::Win32::Media::Audio::{
    CALLBACK_FUNCTION, HMIDIIN, MIDIINCAPSW, midiInClose, midiInGetDevCapsW, midiInGetNumDevs,
    midiInOpen, midiInReset, midiInStart,
};
use windows::Win32::Media::{MM_MIM_DATA, MMSYSERR_NOERROR};

/// 지금 연결된 미디 입력의 이름
pub fn names() -> Vec<String> {
    // SAFETY: 인자가 없고 언제 불러도 된다.
    let count = unsafe { midiInGetNumDevs() };
    (0..count).map(|n| name_of(n).unwrap_or_default()).collect()
}

fn name_of(index: u32) -> Option<String> {
    let mut caps = MIDIINCAPSW::default();
    let size = size_of::<MIDIINCAPSW>() as u32;
    // SAFETY: 살아 있는 지역 변수와 그 크기를 넘긴다.
    if unsafe { midiInGetDevCapsW(index as usize, &mut caps, size) } != MMSYSERR_NOERROR {
        return None;
    }
    let name = caps.szPname;
    let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
    Some(String::from_utf16_lossy(&name[..end]))
}

struct Callback {
    queue: UnsafeCell<Producer<MidiMsg>>,
    lost: AtomicU32,
}

/// 열린 미디 입력. 사라지면 닫는다
pub struct MidiInput {
    handle: HMIDIIN,
    /// 드라이버가 들고 있는 포인터의 주인. `Box::into_raw`로 만들었다
    callback: *mut Callback,
    pub name: String,
}

/// 운영체제의 오류 번호
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MidiError(pub u32);

impl MidiInput {
    pub fn open(index: u32, queue: Producer<MidiMsg>) -> Result<Self, MidiError> {
        let name = name_of(index).ok_or(MidiError(0))?;
        let callback = Box::into_raw(Box::new(Callback {
            queue: UnsafeCell::new(queue),
            lost: AtomicU32::new(0),
        }));
        let mut handle = HMIDIIN::default();
        // SAFETY: `callback`은 닫은 뒤에야 놓는다. `on_midi`의 모양은 드라이버가 부르는 모양과 같다.
        let code = unsafe {
            midiInOpen(
                &mut handle,
                index,
                Some(on_midi as *const c_void as usize),
                Some(callback as usize),
                CALLBACK_FUNCTION,
            )
        };
        if code != MMSYSERR_NOERROR {
            // SAFETY: 열리지 않았으니 드라이버는 이 포인터를 모른다.
            drop(unsafe { Box::from_raw(callback) });
            return Err(MidiError(code));
        }
        let input = Self {
            handle,
            callback,
            name,
        };
        // SAFETY: 방금 연 핸들이다. 실패하면 `input`이 사라지면서 닫는다.
        match unsafe { midiInStart(input.handle) } {
            MMSYSERR_NOERROR => Ok(input),
            code => Err(MidiError(code)),
        }
    }

    /// 큐가 차서 버린 수
    pub fn lost(&self) -> u32 {
        // SAFETY: `callback`은 `self`가 사라질 때까지 살아 있고 `lost`는 원자 변수다.
        unsafe { (*self.callback).lost.load(Ordering::Relaxed) }
    }
}

impl Drop for MidiInput {
    fn drop(&mut self) {
        // SAFETY: 연 핸들을 한 번만 닫는다. `midiInClose`가 돌아온 뒤에는 드라이버가 더 부르지 않으므로
        // 그다음에 포인터를 놓는다. 닫지 못했으면 아직 부를 수 있으니 놓지 않고 남긴다.
        unsafe {
            midiInReset(self.handle);
            if midiInClose(self.handle) == MMSYSERR_NOERROR {
                drop(Box::from_raw(self.callback));
            }
        }
    }
}

extern "system" fn on_midi(_: HMIDIIN, kind: u32, instance: usize, data: usize, _: usize) {
    if kind != MM_MIM_DATA {
        return;
    }
    let at = now();
    let [a, b, c, _] = (data as u32).to_le_bytes();
    // SAFETY: `instance`는 `open`에서 넘긴 포인터이고 닫을 때까지 살아 있다.
    let callback = unsafe { &*(instance as *const Callback) };
    // SAFETY: 드라이버는 한 입력의 콜백을 겹쳐 부르지 않는다. 생산자를 만지는 곳은 여기뿐이다.
    let queue = unsafe { &mut *callback.queue.get() };
    let msg = MidiMsg {
        at,
        bytes: [a, b, c],
    };
    if queue.push(msg).is_err() {
        callback.lost.fetch_add(1, Ordering::Relaxed);
    }
}
