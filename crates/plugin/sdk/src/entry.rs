use crate::instance::Instance;
use crate::{Kind, Plugin};
use std::ffi::{CStr, c_char, c_void};
use std::marker::PhantomData;
use std::ptr;
use tunedora_abi::clap::entry::clap_plugin_entry;
use tunedora_abi::clap::factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory};
use tunedora_abi::clap::host::clap_host;
use tunedora_abi::clap::plugin::{clap_plugin, clap_plugin_descriptor};
use tunedora_abi::clap::plugin_features::{
    CLAP_PLUGIN_FEATURE_AUDIO_EFFECT, CLAP_PLUGIN_FEATURE_INSTRUMENT, CLAP_PLUGIN_FEATURE_STEREO,
};
use tunedora_abi::clap::version::{CLAP_VERSION, clap_version_is_compatible};

/// 호스트가 처음 만나는 것. 플러그인 크레이트마다 [`export!`](crate::export)로 내놓는다
pub const fn entry<P: Plugin>() -> clap_plugin_entry {
    clap_plugin_entry {
        clap_version: CLAP_VERSION,
        init: Some(init),
        deinit: Some(deinit),
        get_factory: Some(get_factory::<P>),
    }
}

/// 플러그인을 내놓는다.
///
/// `ENTRY`는 DAW에 함께 링크할 때 쓴다. 크레이트의 기능 `clap-export`를 켜면 `.clap` 파일이 내보낼
/// `clap_entry`도 만든다. 여러 플러그인을 한 프로그램에 링크할 때 이름이 겹치지 않게 나눴다.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        /// DAW에 함께 링크한 것을 부를 때 쓴다
        pub static ENTRY: $crate::abi::clap::entry::clap_plugin_entry = $crate::entry::<$plugin>();

        #[cfg(feature = "clap-export")]
        #[allow(non_upper_case_globals, missing_docs)]
        #[unsafe(no_mangle)]
        pub static clap_entry: $crate::abi::clap::entry::clap_plugin_entry =
            $crate::entry::<$plugin>();
    };
}

unsafe extern "C" fn init(_path: *const c_char) -> bool {
    true
}

unsafe extern "C" fn deinit() {}

unsafe extern "C" fn get_factory<P: Plugin>(id: *const c_char) -> *const c_void {
    // SAFETY: 호스트는 끝이 있는 문자열을 준다
    if id.is_null() || unsafe { CStr::from_ptr(id) } != CLAP_PLUGIN_FACTORY_ID {
        return ptr::null();
    }
    ptr::from_ref(const { &Statics::<P>::FACTORY }).cast()
}

/// 플러그인마다 하나씩 있는 바뀌지 않는 표
struct Statics<P>(PhantomData<P>);

impl<P: Plugin> Statics<P> {
    const FACTORY: clap_plugin_factory = clap_plugin_factory {
        get_plugin_count: Some(count),
        get_plugin_descriptor: Some(descriptor::<P>),
        create_plugin: Some(create::<P>),
    };

    const FEATURES: [*const c_char; 3] = [
        match P::INFO.kind {
            Kind::Instrument => CLAP_PLUGIN_FEATURE_INSTRUMENT.as_ptr(),
            Kind::Effect => CLAP_PLUGIN_FEATURE_AUDIO_EFFECT.as_ptr(),
        },
        CLAP_PLUGIN_FEATURE_STEREO.as_ptr(),
        ptr::null(),
    ];

    const DESCRIPTOR: clap_plugin_descriptor = clap_plugin_descriptor {
        clap_version: CLAP_VERSION,
        id: P::INFO.id.as_ptr(),
        name: P::INFO.name.as_ptr(),
        vendor: P::INFO.vendor.as_ptr(),
        url: c"".as_ptr(),
        manual_url: c"".as_ptr(),
        support_url: c"".as_ptr(),
        version: P::INFO.version.as_ptr(),
        description: P::INFO.about.as_ptr(),
        features: (const { &Self::FEATURES }).as_ptr(),
    };
}

unsafe extern "C" fn count(_factory: *const clap_plugin_factory) -> u32 {
    1
}

unsafe extern "C" fn descriptor<P: Plugin>(
    _factory: *const clap_plugin_factory,
    index: u32,
) -> *const clap_plugin_descriptor {
    if index == 0 {
        const { &Statics::<P>::DESCRIPTOR }
    } else {
        ptr::null()
    }
}

unsafe extern "C" fn create<P: Plugin>(
    _factory: *const clap_plugin_factory,
    host: *const clap_host,
    id: *const c_char,
) -> *const clap_plugin {
    // SAFETY: 호스트는 `NULL`이거나 살아 있는 구조체와 끝이 있는 문자열을 준다
    let fits = unsafe {
        host.as_ref()
            .is_some_and(|h| clap_version_is_compatible(h.clap_version))
            && !id.is_null()
            && CStr::from_ptr(id) == P::INFO.id
    };
    if !fits {
        return ptr::null();
    }
    Instance::<P>::create(const { &Statics::<P>::DESCRIPTOR })
}
