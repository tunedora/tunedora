use crate::events::{EventList, NO_OUTPUT};
use crate::host::HostBox;
use crate::lend::Lent;
use crate::node::{MAX_FRAMES, Node};
use crate::params::{self, ParamInfo};
use crate::stream;
use std::ffi::{CStr, c_char, c_void};
use std::marker::PhantomData;
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tunedora_abi::clap::entry::clap_plugin_entry;
use tunedora_abi::clap::ext::audio_ports::{
    CLAP_EXT_AUDIO_PORTS, clap_audio_port_info, clap_plugin_audio_ports,
};
use tunedora_abi::clap::ext::latency::{CLAP_EXT_LATENCY, clap_plugin_latency};
use tunedora_abi::clap::ext::params::{CLAP_EXT_PARAMS, clap_plugin_params};
use tunedora_abi::clap::ext::state::{CLAP_EXT_STATE, clap_plugin_state};
use tunedora_abi::clap::factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory};
use tunedora_abi::clap::plugin::clap_plugin;
use tunedora_abi::clap::version::clap_version_is_compatible;
use tunedora_abi::sample::{TD_EXT_SAMPLE, td_plugin_sample, td_sample};
use tunedora_base::Sample;

/// 플러그인을 쓸 수 없는 까닭
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PluginError {
    /// 모르는 CLAP 판이다
    Version,
    /// 꼭 있어야 하는 함수가 없거나 시작하지 못했다
    Broken,
    /// 스테레오 하나로 드나드는 모양이 아니다
    Ports,
    /// 이미 켜져 있거나 켜지 못했다
    Activate,
}

/// 플러그인이 든 묶음. 함께 링크한 것도 `.clap` 파일도 같은 모양이다. 연 스레드를 떠나지 않는다
#[derive(Clone)]
pub struct Module {
    opened: Arc<Opened>,
    _main: PhantomData<*const ()>,
}

struct Opened {
    entry: &'static clap_plugin_entry,
    factory: NonNull<clap_plugin_factory>,
}

// SAFETY: 메인 스레드에서만 쓴다. `Arc`에 담겨 오디오 스레드를 지나갈 뿐이다
unsafe impl Send for Opened {}
// SAFETY: 위와 같다
unsafe impl Sync for Opened {}

impl Drop for Opened {
    fn drop(&mut self) {
        if let Some(deinit) = self.entry.deinit {
            // SAFETY: `init`이 된 것만 여기 온다. 여기서 만든 플러그인은 이미 모두 없앴다
            unsafe { deinit() };
        }
    }
}

impl Module {
    /// # Safety
    ///
    /// - `entry`는 CLAP의 약속을 지키는 플러그인의 것이어야 한다.
    /// - 이 스레드가 그 플러그인들의 메인 스레드다. 여기서 만든 [`Node`]는 다른 스레드에서 돌려도 되지만
    ///   이 스레드로 돌려받아 버려야 한다.
    pub unsafe fn open(entry: &'static clap_plugin_entry) -> Result<Self, PluginError> {
        if !clap_version_is_compatible(entry.clap_version) {
            return Err(PluginError::Version);
        }
        let (Some(init), Some(get)) = (entry.init, entry.get_factory) else {
            return Err(PluginError::Broken);
        };
        // SAFETY: 부른 쪽이 약속했다. 함께 링크한 것에는 경로가 없다
        if !unsafe { init(c"".as_ptr()) } {
            return Err(PluginError::Broken);
        }
        // SAFETY: 위와 같다
        let factory = unsafe { get(CLAP_PLUGIN_FACTORY_ID.as_ptr()) };
        match NonNull::new(factory.cast_mut().cast()) {
            Some(factory) => Ok(Self {
                opened: Arc::new(Opened { entry, factory }),
                _main: PhantomData,
            }),
            None => {
                if let Some(deinit) = entry.deinit {
                    // SAFETY: 위와 같다
                    unsafe { deinit() };
                }
                Err(PluginError::Broken)
            }
        }
    }

    /// 묶음의 첫 플러그인을 만든다. 메인 스레드에서 부른다
    pub fn create(&self) -> Result<Plugin, PluginError> {
        let factory = self.opened.factory.as_ptr();
        // SAFETY: 묶음이 열려 있는 동안 표는 살아 있다
        let table = unsafe { *factory };
        let (Some(count), Some(describe), Some(create)) = (
            table.get_plugin_count,
            table.get_plugin_descriptor,
            table.create_plugin,
        ) else {
            return Err(PluginError::Broken);
        };
        let side = HostBox::new();
        // SAFETY: 메인 스레드다. 설명과 `side`는 플러그인보다 오래 산다
        let plugin = unsafe {
            let about = (count(factory) > 0).then(|| describe(factory, 0));
            let about = about.and_then(|a| a.as_ref()).filter(|a| !a.id.is_null());
            create(factory, side.raw(), about.ok_or(PluginError::Broken)?.id)
        };
        let plugin = NonNull::new(plugin.cast_mut()).ok_or(PluginError::Broken)?;
        // SAFETY: 방금 받은 것이다
        let table = unsafe { plugin.as_ref() };
        let Some(calls) = Calls::of(table) else {
            if let Some(destroy) = table.destroy {
                // SAFETY: 받은 것을 쓰지 않고 바로 돌려준다
                unsafe { destroy(plugin.as_ptr()) };
            }
            return Err(PluginError::Broken);
        };
        let inner = Arc::new(Inner {
            plugin,
            calls,
            active: AtomicBool::new(false),
            side,
            _opened: Arc::clone(&self.opened),
        });
        // SAFETY: 만든 뒤 처음 부른다. 실패해도 `Inner`가 없앤다
        if !unsafe { (calls.init)(inner.raw()) } {
            return Err(PluginError::Broken);
        }
        let plugin = Plugin {
            params: inner.extension(CLAP_EXT_PARAMS),
            state: inner.extension(CLAP_EXT_STATE),
            latency: inner.extension(CLAP_EXT_LATENCY),
            sample: inner.extension(TD_EXT_SAMPLE),
            has_input: inner.ports()?,
            inner,
            _main: PhantomData,
        };
        Ok(plugin)
    }
}

type Bare = unsafe extern "C" fn(*const clap_plugin);
type Ask = unsafe extern "C" fn(*const clap_plugin) -> bool;

/// 꼭 있어야 하는 함수들. 만들 때 한 번 보고 그 뒤로는 묻지 않는다
#[derive(Copy, Clone)]
pub(crate) struct Calls {
    init: Ask,
    destroy: Bare,
    activate: unsafe extern "C" fn(*const clap_plugin, f64, u32, u32) -> bool,
    pub deactivate: Bare,
    pub start: Ask,
    pub stop: Bare,
    pub reset: Bare,
    pub process: unsafe extern "C" fn(
        *const clap_plugin,
        *const tunedora_abi::clap::process::clap_process,
    ) -> i32,
    extension: unsafe extern "C" fn(*const clap_plugin, *const c_char) -> *const c_void,
    on_main: Bare,
}

impl Calls {
    fn of(p: &clap_plugin) -> Option<Self> {
        Some(Self {
            init: p.init?,
            destroy: p.destroy?,
            activate: p.activate?,
            deactivate: p.deactivate?,
            start: p.start_processing?,
            stop: p.stop_processing?,
            reset: p.reset?,
            process: p.process?,
            extension: p.get_extension?,
            on_main: p.on_main_thread?,
        })
    }
}

/// 메인의 손잡이와 오디오의 노드가 함께 쥔다. 마지막 하나가 메인에서 사라질 때 없앤다
pub(crate) struct Inner {
    plugin: NonNull<clap_plugin>,
    pub calls: Calls,
    pub active: AtomicBool,
    pub side: HostBox,
    _opened: Arc<Opened>,
}

// SAFETY: 어느 스레드에서 무엇을 부를지는 `Plugin`과 `Node`가 CLAP의 약속대로 지킨다
unsafe impl Send for Inner {}
// SAFETY: 위와 같다
unsafe impl Sync for Inner {}

impl Inner {
    pub fn raw(&self) -> *const clap_plugin {
        self.plugin.as_ptr()
    }

    pub fn is_main(&self) -> bool {
        self.side.is_main()
    }

    /// 표는 플러그인이 사는 동안 살아 있다. `T`는 그 이름의 표여야 한다
    fn extension<T: Copy>(&self, id: &CStr) -> Option<T> {
        // SAFETY: 메인 스레드에서 `init` 뒤에 부른다. 이름마다 표의 모양은 규격이 정한다
        unsafe {
            let table = (self.calls.extension)(self.raw(), id.as_ptr());
            table.cast::<T>().as_ref().copied()
        }
    }

    /// 스테레오 출력 하나와, 많아야 스테레오 입력 하나인지 본다. 입력이 있는지 돌려준다
    fn ports(&self) -> Result<bool, PluginError> {
        let table: clap_plugin_audio_ports = self
            .extension(CLAP_EXT_AUDIO_PORTS)
            .ok_or(PluginError::Ports)?;
        let (Some(count), Some(get)) = (table.count, table.get) else {
            return Err(PluginError::Ports);
        };
        let channels = |is_input| {
            let mut info = std::mem::MaybeUninit::<clap_audio_port_info>::zeroed();
            // SAFETY: 메인 스레드다. 0으로 채운 것도 바른 값이다
            unsafe {
                let found = get(self.raw(), 0, is_input, info.as_mut_ptr());
                if found {
                    info.assume_init().channel_count
                } else {
                    0
                }
            }
        };
        // SAFETY: 메인 스레드다
        let (inputs, outputs) = unsafe { (count(self.raw(), true), count(self.raw(), false)) };
        let stereo = outputs == 1 && channels(false) == 2;
        if !stereo || inputs > 1 || (inputs == 1 && channels(true) != 2) {
            return Err(PluginError::Ports);
        }
        Ok(inputs == 1)
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // 이미 죽는 중이면 까닭을 가리지 않는다
        let lost = std::thread::panicking();
        debug_assert!(lost || self.is_main(), "플러그인은 메인 스레드에서 없앤다");
        // SAFETY: 노드가 먼저 꺼 두었고, 쥔 것이 더 없다
        unsafe { (self.calls.destroy)(self.raw()) };
    }
}

/// 플러그인 하나의 메인 쪽 손잡이. 만든 스레드를 떠나지 않는다
pub struct Plugin {
    inner: Arc<Inner>,
    params: Option<clap_plugin_params>,
    state: Option<clap_plugin_state>,
    latency: Option<clap_plugin_latency>,
    sample: Option<td_plugin_sample>,
    has_input: bool,
    _main: PhantomData<*const ()>,
}

impl Plugin {
    /// 소리를 낼 수 있게 켠다. 돌려받은 노드가 사라지면 꺼진다
    pub fn activate(&self, rate: u32) -> Result<Node, PluginError> {
        let inner = &self.inner;
        if inner.active.load(Ordering::Acquire) {
            return Err(PluginError::Activate);
        }
        let most = MAX_FRAMES as u32;
        // SAFETY: 메인 스레드이고 꺼져 있다
        if !unsafe { (inner.calls.activate)(inner.raw(), rate.into(), 1, most) } {
            return Err(PluginError::Activate);
        }
        inner.active.store(true, Ordering::Release);
        Ok(Node::new(Arc::clone(inner), self.has_input))
    }

    pub fn is_active(&self) -> bool {
        self.inner.active.load(Ordering::Acquire)
    }

    pub fn params(&self) -> Vec<ParamInfo> {
        let table = self.params.as_ref();
        // SAFETY: 메인 스레드이고 플러그인이 살아 있다
        table.map_or_else(Vec::new, |t| unsafe { params::list(self.inner.raw(), t) })
    }

    pub fn value(&self, id: u32) -> Option<f64> {
        let (get, mut value) = (self.params.as_ref()?.get_value?, 0.0);
        // SAFETY: 위와 같다
        unsafe { get(self.inner.raw(), id, &raw mut value) }.then_some(value)
    }

    /// 사람이 읽는 글로 바꾼다. 단위까지 플러그인이 적는다
    pub fn show(&self, id: u32, value: f64) -> Option<String> {
        let show = self.params.as_ref()?.value_to_text?;
        let mut out = [0; 256];
        let room = out.len() as u32;
        // SAFETY: 위와 같다. `out`에는 `room`만큼 자리가 있다
        unsafe { show(self.inner.raw(), id, value, out.as_mut_ptr(), room) }.then(|| text(&out))
    }

    /// 꺼져 있을 때 노브를 맞춘다. 켜져 있으면 노드에 사건으로 보내야 하므로 `false`다
    pub fn set(&self, values: &[(u32, f64)]) -> bool {
        let Some(flush) = self.params.as_ref().and_then(|t| t.flush) else {
            return values.is_empty();
        };
        if self.is_active() {
            return false;
        }
        let mut events = EventList::with_capacity(values.len());
        for (id, value) in values {
            events.param(0, *id, *value);
        }
        let events = events.raw();
        // SAFETY: 메인 스레드이고 꺼져 있다. 두 목록은 부르는 동안 살아 있다
        unsafe { flush(self.inner.raw(), &raw const events, &raw const NO_OUTPUT) };
        true
    }

    /// 소리를 빌려줄 수 있는 자리의 수
    pub fn sounds(&self) -> u32 {
        let count = self.sample.as_ref().and_then(|t| t.count);
        // SAFETY: 메인 스레드이고 플러그인이 살아 있다
        count.map_or(0, |count| unsafe { count(self.inner.raw()) })
    }

    /// 꺼져 있을 때 소리를 바꾼다. 받지 않으면 `false`다
    pub fn lend(&self, index: u32, sound: Option<Arc<Sample>>) -> bool {
        let Some(set) = self.sample.as_ref().and_then(|t| t.set) else {
            return false;
        };
        if self.is_active() {
            return false;
        }
        let lent = sound.map(Lent::new);
        let raw: *const td_sample = lent.as_ref().map_or(ptr::null(), Lent::raw);
        // SAFETY: 메인 스레드이고 꺼져 있다. 플러그인은 쓸 만큼 스스로 쥔다
        unsafe { set(self.inner.raw(), index, raw) }
    }

    /// 지금의 상태. 내주지 않는 플러그인이면 없다
    pub fn save(&self) -> Option<Vec<u8>> {
        // SAFETY: 메인 스레드이고 플러그인이 살아 있다
        unsafe { stream::save(self.inner.raw(), self.state.as_ref()?) }
    }

    pub fn load(&self, bytes: &[u8]) -> bool {
        let state = self.state.as_ref();
        // SAFETY: 위와 같다
        state.is_some_and(|s| unsafe { stream::load(self.inner.raw(), s, bytes) })
    }

    /// 늦추는 샘플 수. 켠 뒤에 묻는다
    pub fn latency(&self) -> u32 {
        let get = self.latency.as_ref().and_then(|t| t.get);
        // SAFETY: 위와 같다
        get.map_or(0, |get| unsafe { get(self.inner.raw()) })
    }

    /// 플러그인이 메인에서 하겠다고 미뤄 둔 일을 시킨다. 메인 루프에서 부른다
    pub fn idle(&self) {
        if self.inner.side.callback.swap(false, Ordering::AcqRel) {
            // SAFETY: 메인 스레드이고 플러그인이 살아 있다
            unsafe { (self.inner.calls.on_main)(self.inner.raw()) };
        }
    }
}

/// 끝이 없어도 넘치지 않는다
pub(crate) fn text(from: &[c_char]) -> String {
    let bytes: Vec<u8> = from
        .iter()
        .take_while(|c| **c != 0)
        .map(|c| *c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}
