//! 플러그인의 상태를 바이트로 주고받는 길.

use std::ffi::c_void;
use std::ptr;
use std::slice;
use tunedora_abi::clap::ext::state::clap_plugin_state;
use tunedora_abi::clap::plugin::clap_plugin;
use tunedora_abi::clap::stream::{clap_istream, clap_ostream};

/// 이보다 많이 적으면 망가진 것으로 본다
const MAX_BYTES: usize = 64 << 20;

/// # Safety
///
/// 메인 스레드에서 부르고, `state`는 살아 있는 `plugin`의 것이어야 한다.
pub(crate) unsafe fn save(
    plugin: *const clap_plugin,
    state: &clap_plugin_state,
) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let stream = clap_ostream {
        ctx: (&raw mut bytes).cast(),
        write: Some(write),
    };
    // SAFETY: 부른 쪽이 약속했다. 흐름은 부르는 동안만 쓴다
    unsafe { state.save?(plugin, &raw const stream) }.then_some(bytes)
}

/// # Safety
///
/// [`save`]와 같다.
pub(crate) unsafe fn load(
    plugin: *const clap_plugin,
    state: &clap_plugin_state,
    mut bytes: &[u8],
) -> bool {
    let stream = clap_istream {
        ctx: (&raw mut bytes).cast(),
        read: Some(read),
    };
    // SAFETY: 위와 같다
    state
        .load
        .is_some_and(|f| unsafe { f(plugin, &raw const stream) })
}

unsafe extern "C" fn write(stream: *const clap_ostream, from: *const c_void, size: u64) -> i64 {
    // SAFETY: `ctx`는 `save`가 넣은 것이고 그동안 살아 있다
    let bytes = unsafe { &mut *(*stream).ctx.cast::<Vec<u8>>() };
    let size = usize::try_from(size).unwrap_or(usize::MAX);
    if from.is_null() || size > MAX_BYTES - bytes.len().min(MAX_BYTES) {
        return -1;
    }
    // SAFETY: 플러그인이 `size`만큼 읽을 수 있는 자리를 준다
    bytes.extend_from_slice(unsafe { slice::from_raw_parts(from.cast(), size) });
    size as i64
}

unsafe extern "C" fn read(stream: *const clap_istream, to: *mut c_void, size: u64) -> i64 {
    // SAFETY: `ctx`는 `load`가 넣은 것이고 그동안 살아 있다
    let bytes = unsafe { &mut *(*stream).ctx.cast::<&[u8]>() };
    if to.is_null() {
        return -1;
    }
    let size = usize::try_from(size).unwrap_or(usize::MAX).min(bytes.len());
    let (now, rest) = bytes.split_at(size);
    // SAFETY: 플러그인이 `size`만큼 쓸 수 있는 자리를 준다
    unsafe { ptr::copy_nonoverlapping(now.as_ptr(), to.cast(), size) };
    *bytes = rest;
    size as i64
}
