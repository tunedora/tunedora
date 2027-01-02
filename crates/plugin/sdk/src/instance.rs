use crate::audio::Audio;
use crate::param::{self, Param};
use crate::sound::Sound;
use crate::{Plugin, Setup, extensions};
use std::cell::UnsafeCell;
use std::ffi::{CStr, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tunedora_abi::clap::plugin::{clap_plugin, clap_plugin_descriptor};
use tunedora_abi::clap::process::{CLAP_PROCESS_ERROR, clap_process, clap_process_status};

/// 플러그인 하나의 실체. `clap_plugin`의 `plugin_data`가 이것을 가리킨다.
///
/// 오디오가 도는 동안 메인 스레드도 부르므로 둘이 함께 만지는 것은 원자 값뿐이다.
pub(crate) struct Instance<P: Plugin> {
    clap: clap_plugin,
    /// 노브 값(`f64`의 비트). `P::PARAMS`의 차례다
    values: Box<[AtomicU64]>,
    /// 메인이 상태를 불러왔다. 오디오가 다음 블록에 모두 다시 읽는다
    pub reload: AtomicBool,
    /// 메인만 만진다
    sounds: UnsafeCell<Vec<Option<Sound>>>,
    /// 켜고 끄는 동안은 메인이, 켜진 동안은 오디오가 만진다. 둘이 겹치지 않는 것은 CLAP의 약속이다
    audio: UnsafeCell<Option<Audio<P>>>,
}

impl<P: Plugin> Instance<P> {
    pub fn create(desc: &'static clap_plugin_descriptor) -> *const clap_plugin {
        const { param::check(P::PARAMS) };
        let values = P::PARAMS
            .iter()
            .map(|p| AtomicU64::new(p.default.to_bits()));
        let instance = Box::into_raw(Box::new(Self {
            clap: clap_plugin {
                desc,
                plugin_data: ptr::null_mut(),
                init: Some(init),
                destroy: Some(destroy::<P>),
                activate: Some(activate::<P>),
                deactivate: Some(deactivate::<P>),
                start_processing: Some(start),
                stop_processing: Some(stop),
                reset: Some(reset::<P>),
                process: Some(process::<P>),
                get_extension: Some(get_extension::<P>),
                on_main_thread: Some(on_main_thread),
            },
            values: values.collect(),
            reload: AtomicBool::new(false),
            sounds: UnsafeCell::new((0..P::SOUNDS).map(|_| None).collect()),
            audio: UnsafeCell::new(None),
        }));
        // SAFETY: 방금 만들었고 아직 아무도 모른다
        unsafe {
            (*instance).clap.plugin_data = instance.cast();
            &raw const (*instance).clap
        }
    }

    /// # Safety
    ///
    /// `plugin`은 `create`가 돌려준 것이고 아직 `destroy`하지 않았어야 한다.
    pub unsafe fn of<'a>(plugin: *const clap_plugin) -> &'a Self {
        // SAFETY: 부른 쪽이 약속했다. 여러 스레드가 만지는 칸은 모두 원자 값이거나 `UnsafeCell`이다
        unsafe { &*(*plugin).plugin_data.cast::<Self>() }
    }

    pub fn param(id: u32) -> Option<(usize, &'static Param)> {
        P::PARAMS.iter().enumerate().find(|(_, p)| p.id == id)
    }

    pub fn value(&self, index: usize) -> f64 {
        let bits = |v: &AtomicU64| f64::from_bits(v.load(Ordering::Relaxed));
        self.values.get(index).map_or(0.0, bits)
    }

    pub fn set_value(&self, index: usize, value: f64) {
        if let Some(v) = self.values.get(index) {
            v.store(value.to_bits(), Ordering::Relaxed);
        }
    }

    /// # Safety
    ///
    /// 메인 스레드에서만 부르고, 돌려받은 것을 들고 다른 함수를 부르지 않는다.
    #[expect(clippy::mut_from_ref, reason = "메인만 만진다")]
    pub unsafe fn sounds(&self) -> &mut Vec<Option<Sound>> {
        // SAFETY: 부른 쪽이 약속했다
        unsafe { &mut *self.sounds.get() }
    }

    /// # Safety
    ///
    /// 켜진 동안은 오디오 스레드에서만, 꺼진 동안은 메인 스레드에서만 부른다.
    #[expect(clippy::mut_from_ref, reason = "한 번에 한 스레드만 만진다")]
    pub unsafe fn audio(&self) -> &mut Option<Audio<P>> {
        // SAFETY: 부른 쪽이 약속했다
        unsafe { &mut *self.audio.get() }
    }
}

/// 패닉이 C로 넘어가면 프로그램이 통째로 죽는다. 그 전에 잡는다
pub(crate) fn guard<T>(failed: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(failed)
}

unsafe extern "C" fn init(_plugin: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn start(_plugin: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn stop(_plugin: *const clap_plugin) {}

unsafe extern "C" fn on_main_thread(_plugin: *const clap_plugin) {}

unsafe extern "C" fn destroy<P: Plugin>(plugin: *const clap_plugin) {
    // SAFETY: 호스트는 마지막에 한 번만 부른다. `create`에서 `Box`로 만든 것이다
    let instance = unsafe { Box::from_raw((*plugin).plugin_data.cast::<Instance<P>>()) };
    guard((), || drop(instance));
}

unsafe extern "C" fn activate<P: Plugin>(
    plugin: *const clap_plugin,
    rate: f64,
    _min: u32,
    max: u32,
) -> bool {
    // SAFETY: 메인 스레드에서 꺼져 있을 때 부른다
    let instance = unsafe { Instance::<P>::of(plugin) };
    guard(false, || {
        if !rate.is_finite() || rate < 1.0 || max == 0 {
            return false;
        }
        let setup = Setup {
            rate,
            max_frames: max as usize,
            values: &|id| Instance::<P>::param(id).map_or(0.0, |(n, _)| instance.value(n)),
            // SAFETY: 메인 스레드다
            sounds: unsafe { instance.sounds() },
        };
        let made = Audio::new(P::new(&setup), max as usize);
        // SAFETY: 꺼져 있으므로 메인이 만져도 된다
        unsafe { *instance.audio() = Some(made) };
        true
    })
}

unsafe extern "C" fn deactivate<P: Plugin>(plugin: *const clap_plugin) {
    // SAFETY: 메인 스레드에서 부르고, 처리는 이미 멈췄다
    guard((), || unsafe {
        *Instance::<P>::of(plugin).audio() = None;
    });
}

unsafe extern "C" fn reset<P: Plugin>(plugin: *const clap_plugin) {
    // SAFETY: 켜진 동안 오디오 스레드에서 부른다
    let audio = unsafe { Instance::<P>::of(plugin).audio() };
    guard((), || {
        if let Some(audio) = audio {
            audio.processor.reset();
        }
    });
}

unsafe extern "C" fn process<P: Plugin>(
    plugin: *const clap_plugin,
    block: *const clap_process,
) -> clap_process_status {
    // SAFETY: 켜진 동안 오디오 스레드에서 부르고, `block`은 부르는 동안 살아 있다
    let (instance, audio, block) = unsafe {
        let instance = Instance::<P>::of(plugin);
        (instance, instance.audio(), block.as_ref())
    };
    let (Some(audio), Some(block)) = (audio, block) else {
        return CLAP_PROCESS_ERROR;
    };
    // SAFETY: `block`이 가리키는 것은 CLAP이 정한 모양이다
    unsafe { audio.process(instance, block) }
}

unsafe extern "C" fn get_extension<P: Plugin>(
    _plugin: *const clap_plugin,
    id: *const c_char,
) -> *const c_void {
    if id.is_null() {
        return ptr::null();
    }
    // SAFETY: 호스트는 끝이 있는 문자열을 준다
    extensions::find::<P>(unsafe { CStr::from_ptr(id) })
}
