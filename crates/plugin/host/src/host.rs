//! 플러그인이 우리를 부를 때 쓰는 표.

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_void};
use std::ops::Deref;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, Ordering};
use tunedora_abi::clap::ext::log::{
    CLAP_EXT_LOG, CLAP_LOG_ERROR, clap_host_log, clap_log_severity,
};
use tunedora_abi::clap::ext::thread_check::{CLAP_EXT_THREAD_CHECK, clap_host_thread_check};
use tunedora_abi::clap::host::clap_host;
use tunedora_abi::clap::version::CLAP_VERSION;

/// 플러그인마다 하나씩 준다. 플러그인이 주소를 들고 있으므로 움직이지 않는다
pub(crate) struct HostSide {
    raw: clap_host,
    /// 만든 스레드. 그 플러그인의 메인 스레드다
    main: usize,
    /// 메인에서 `on_main_thread`를 불러 달라고 했다
    pub callback: AtomicBool,
    /// 자고 있어도 다시 불러 달라고 했다
    pub wake: AtomicBool,
}

/// `HostSide`의 주인. 플러그인이 가진 주소와 겹치지 않게 포인터로만 쥔다
pub(crate) struct HostBox(NonNull<HostSide>);

impl HostBox {
    pub fn new() -> Self {
        let side = Box::into_raw(Box::new(HostSide {
            raw: clap_host {
                clap_version: CLAP_VERSION,
                host_data: ptr::null_mut(),
                name: c"Tunedora".as_ptr(),
                vendor: c"Tunedora".as_ptr(),
                url: c"https://github.com/tunedora/tunedora".as_ptr(),
                version: c"0.0.0".as_ptr(),
                get_extension: Some(get_extension),
                request_restart: Some(ignore),
                request_process: Some(request_process),
                request_callback: Some(request_callback),
            },
            main: here(),
            callback: AtomicBool::new(false),
            wake: AtomicBool::new(false),
        }));
        // SAFETY: 방금 만들었고 아직 아무도 모른다. `Box`가 준 포인터는 `NULL`이 아니다
        unsafe {
            (*side).raw.host_data = side.cast();
            Self(NonNull::new_unchecked(side))
        }
    }

    pub fn raw(&self) -> *const clap_host {
        // SAFETY: 살아 있는 구조체 안의 주소다. 읽지는 않는다
        unsafe { &raw const (*self.0.as_ptr()).raw }
    }
}

impl Deref for HostBox {
    type Target = HostSide;

    fn deref(&self) -> &HostSide {
        // SAFETY: 버릴 때까지 살아 있고, 만든 뒤로 바뀌는 칸은 원자 값뿐이다
        unsafe { self.0.as_ref() }
    }
}

impl Drop for HostBox {
    fn drop(&mut self) {
        // SAFETY: `new`에서 `Box`로 만들었고, 쓰던 플러그인은 먼저 없앴다
        drop(unsafe { Box::from_raw(self.0.as_ptr()) });
    }
}

impl HostSide {
    pub fn is_main(&self) -> bool {
        here() == self.main && !AUDIO.get()
    }
}

thread_local! {
    /// 지금 오디오 스레드의 일을 하고 있나
    static AUDIO: Cell<bool> = const { Cell::new(false) };
    static HERE: u8 = const { 0 };
}

/// 스레드마다 다른 값. 번호를 묻는 것과 달리 할당하지 않는다
fn here() -> usize {
    HERE.with(|h| ptr::from_ref(h).addr())
}

/// CLAP의 오디오 스레드는 역할이다. 그 일을 하는 동안만 표시해 둔다
pub(crate) fn as_audio<T>(f: impl FnOnce() -> T) -> T {
    let before = AUDIO.replace(true);
    let out = f();
    AUDIO.set(before);
    out
}

/// # Safety
///
/// `host`는 `HostBox::new`가 만든 것이고 아직 살아 있어야 한다.
unsafe fn side<'a>(host: *const clap_host) -> &'a HostSide {
    // SAFETY: 부른 쪽이 약속했다. 여러 스레드가 만지는 칸은 원자 값뿐이다
    unsafe { &*(*host).host_data.cast::<HostSide>() }
}

/// 다시 켜 달라는 것. 내장은 부르지 않는다
unsafe extern "C" fn ignore(_host: *const clap_host) {}

unsafe extern "C" fn request_process(host: *const clap_host) {
    // SAFETY: 플러그인은 받은 것을 그대로 넘긴다
    unsafe { side(host) }.wake.store(true, Ordering::Release);
}

unsafe extern "C" fn request_callback(host: *const clap_host) {
    // SAFETY: 플러그인은 받은 것을 그대로 넘긴다
    unsafe { side(host) }
        .callback
        .store(true, Ordering::Release);
}

unsafe extern "C" fn get_extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
    if id.is_null() {
        return ptr::null();
    }
    // SAFETY: 플러그인은 끝이 있는 문자열을 준다
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_THREAD_CHECK {
        ptr::from_ref(&THREAD_CHECK).cast()
    } else if id == CLAP_EXT_LOG {
        ptr::from_ref(&LOG).cast()
    } else {
        ptr::null()
    }
}

static THREAD_CHECK: clap_host_thread_check = clap_host_thread_check {
    is_main_thread: Some(is_main_thread),
    is_audio_thread: Some(is_audio_thread),
};

unsafe extern "C" fn is_main_thread(host: *const clap_host) -> bool {
    // SAFETY: 플러그인은 받은 것을 그대로 넘긴다
    unsafe { side(host) }.is_main()
}

unsafe extern "C" fn is_audio_thread(_host: *const clap_host) -> bool {
    AUDIO.get()
}

static LOG: clap_host_log = clap_host_log { log: Some(log) };

/// 오류만 적는다. 오디오 스레드에서 온 것은 버린다. 적다가 멈출 수 있다
unsafe extern "C" fn log(
    _host: *const clap_host,
    severity: clap_log_severity,
    text: *const c_char,
) {
    if severity < CLAP_LOG_ERROR || AUDIO.get() || text.is_null() {
        return;
    }
    // SAFETY: 플러그인은 끝이 있는 문자열을 준다
    let text = unsafe { CStr::from_ptr(text) };
    eprintln!("{}", text.to_string_lossy());
}
