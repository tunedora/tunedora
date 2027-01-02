//! 호스트가 이름으로 물어보는 것들. 표에 없는 이름에는 `NULL`을 준다.

use crate::instance::{Instance, guard};
use crate::sound::Sound;
use crate::{Kind, Plugin, audio, state};
use std::ffi::{CStr, c_char, c_void};
use std::ptr;
use std::sync::atomic::Ordering;
use tunedora_abi::clap::events::{clap_input_events, clap_output_events};
use tunedora_abi::clap::ext::audio_ports::{
    CLAP_AUDIO_PORT_IS_MAIN, CLAP_EXT_AUDIO_PORTS, CLAP_PORT_STEREO, clap_audio_port_info,
    clap_plugin_audio_ports,
};
use tunedora_abi::clap::ext::note_ports::{
    CLAP_EXT_NOTE_PORTS, CLAP_NOTE_DIALECT_CLAP, clap_note_port_info, clap_plugin_note_ports,
};
use tunedora_abi::clap::ext::params::{
    CLAP_EXT_PARAMS, CLAP_PARAM_IS_AUTOMATABLE, clap_param_info, clap_plugin_params,
};
use tunedora_abi::clap::ext::state::{CLAP_EXT_STATE, clap_plugin_state};
use tunedora_abi::clap::id::CLAP_INVALID_ID;
use tunedora_abi::clap::plugin::clap_plugin;
use tunedora_abi::clap::stream::{clap_istream, clap_ostream};
use tunedora_abi::sample::{TD_EXT_SAMPLE, td_plugin_sample, td_sample};

pub(crate) fn find<P: Plugin>(id: &CStr) -> *const c_void {
    let notes = P::INFO.kind == Kind::Instrument;
    if id == CLAP_EXT_AUDIO_PORTS {
        ptr::from_ref(const { &ports::<P>() }).cast()
    } else if id == CLAP_EXT_NOTE_PORTS && notes {
        ptr::from_ref(const { &NOTE_PORTS }).cast()
    } else if id == CLAP_EXT_PARAMS && !P::PARAMS.is_empty() {
        ptr::from_ref(const { &params::<P>() }).cast()
    } else if id == CLAP_EXT_STATE {
        ptr::from_ref(const { &states::<P>() }).cast()
    } else if id == TD_EXT_SAMPLE && P::SOUNDS > 0 {
        ptr::from_ref(const { &samples::<P>() }).cast()
    } else {
        ptr::null()
    }
}

/// 끝을 표시할 자리를 남기고 들어가는 만큼 적는다
fn copy_text(text: &str, to: &mut [c_char]) {
    let Some((end, room)) = to.split_last_mut() else {
        return;
    };
    *end = 0;
    // 글자 가운데서 자르지 않는다
    let cut = text.floor_char_boundary(room.len());
    for (to, from) in room.iter_mut().zip(text[..cut].bytes().chain([0])) {
        *to = from as c_char;
    }
}

const fn ports<P: Plugin>() -> clap_plugin_audio_ports {
    clap_plugin_audio_ports {
        count: Some(port_count::<P>),
        get: Some(port_info::<P>),
    }
}

unsafe extern "C" fn port_count<P: Plugin>(_plugin: *const clap_plugin, is_input: bool) -> u32 {
    u32::from(!is_input || P::INFO.kind == Kind::Effect)
}

unsafe extern "C" fn port_info<P: Plugin>(
    plugin: *const clap_plugin,
    index: u32,
    is_input: bool,
    info: *mut clap_audio_port_info,
) -> bool {
    // SAFETY: 호스트가 쓸 자리를 준다. 세는 함수는 `plugin`을 쓰지 않는다
    let (info, count) = unsafe { (info.as_mut(), port_count::<P>(plugin, is_input)) };
    let Some(info) = info.filter(|_| index < count) else {
        return false;
    };
    info.id = 0;
    copy_text("Main", &mut info.name);
    info.flags = CLAP_AUDIO_PORT_IS_MAIN;
    info.channel_count = 2;
    info.port_type = CLAP_PORT_STEREO.as_ptr();
    // 이펙트는 들어온 자리에서 바로 바꿔도 된다
    info.in_place_pair = match P::INFO.kind {
        Kind::Instrument => CLAP_INVALID_ID,
        Kind::Effect => 0,
    };
    true
}

const NOTE_PORTS: clap_plugin_note_ports = clap_plugin_note_ports {
    count: Some(note_port_count),
    get: Some(note_port_info),
};

unsafe extern "C" fn note_port_count(_plugin: *const clap_plugin, is_input: bool) -> u32 {
    u32::from(is_input)
}

unsafe extern "C" fn note_port_info(
    _plugin: *const clap_plugin,
    index: u32,
    is_input: bool,
    info: *mut clap_note_port_info,
) -> bool {
    // SAFETY: 호스트가 쓸 자리를 준다
    let Some(info) = unsafe { info.as_mut() }.filter(|_| is_input && index == 0) else {
        return false;
    };
    info.id = 0;
    info.supported_dialects = CLAP_NOTE_DIALECT_CLAP;
    info.preferred_dialect = CLAP_NOTE_DIALECT_CLAP;
    copy_text("Notes", &mut info.name);
    true
}

const fn params<P: Plugin>() -> clap_plugin_params {
    clap_plugin_params {
        count: Some(param_count::<P>),
        get_info: Some(param_info::<P>),
        get_value: Some(param_value::<P>),
        value_to_text: Some(value_to_text::<P>),
        text_to_value: Some(text_to_value::<P>),
        flush: Some(flush::<P>),
    }
}

unsafe extern "C" fn param_count<P: Plugin>(_plugin: *const clap_plugin) -> u32 {
    P::PARAMS.len() as u32
}

unsafe extern "C" fn param_info<P: Plugin>(
    _plugin: *const clap_plugin,
    index: u32,
    info: *mut clap_param_info,
) -> bool {
    // SAFETY: 호스트가 쓸 자리를 준다
    let info = unsafe { info.as_mut() };
    let (Some(p), Some(info)) = (P::PARAMS.get(index as usize), info) else {
        return false;
    };
    info.id = p.id;
    info.flags = CLAP_PARAM_IS_AUTOMATABLE;
    info.cookie = ptr::null_mut();
    copy_text(p.name, &mut info.name);
    copy_text("", &mut info.module);
    (info.min_value, info.max_value, info.default_value) = (p.min, p.max, p.default);
    true
}

unsafe extern "C" fn param_value<P: Plugin>(
    plugin: *const clap_plugin,
    id: u32,
    out: *mut f64,
) -> bool {
    // SAFETY: 메인 스레드에서 살아 있는 플러그인과 쓸 자리를 준다
    let (instance, out) = unsafe { (Instance::<P>::of(plugin), out.as_mut()) };
    let (Some((n, _)), Some(out)) = (Instance::<P>::param(id), out) else {
        return false;
    };
    *out = instance.value(n);
    true
}

unsafe extern "C" fn value_to_text<P: Plugin>(
    _plugin: *const clap_plugin,
    id: u32,
    value: f64,
    out: *mut c_char,
    room: u32,
) -> bool {
    let Some((_, p)) = Instance::<P>::param(id) else {
        return false;
    };
    if out.is_null() || room == 0 {
        return false;
    }
    // SAFETY: 호스트가 `room`만큼 쓸 자리를 준다
    let out = unsafe { std::slice::from_raw_parts_mut(out, room as usize) };
    guard(false, || {
        copy_text(&p.show(value), out);
        true
    })
}

unsafe extern "C" fn text_to_value<P: Plugin>(
    _plugin: *const clap_plugin,
    id: u32,
    text: *const c_char,
    out: *mut f64,
) -> bool {
    if text.is_null() {
        return false;
    }
    // SAFETY: 호스트가 끝이 있는 문자열과 쓸 자리를 준다
    let (text, out) = unsafe { (CStr::from_ptr(text), out.as_mut()) };
    let value = Instance::<P>::param(id).and_then(|(_, p)| p.read(text.to_str().ok()?));
    let (Some(value), Some(out)) = (value, out) else {
        return false;
    };
    *out = value;
    true
}

unsafe extern "C" fn flush<P: Plugin>(
    plugin: *const clap_plugin,
    input: *const clap_input_events,
    _output: *const clap_output_events,
) {
    // SAFETY: 처리와 겹쳐 부르지 않는 것은 CLAP의 약속이다
    guard((), || unsafe {
        audio::flush(Instance::<P>::of(plugin), input);
    });
}

const fn states<P: Plugin>() -> clap_plugin_state {
    clap_plugin_state {
        save: Some(save::<P>),
        load: Some(load::<P>),
    }
}

unsafe extern "C" fn save<P: Plugin>(
    plugin: *const clap_plugin,
    stream: *const clap_ostream,
) -> bool {
    // SAFETY: 메인 스레드에서 살아 있는 플러그인과 흐름을 준다
    let (instance, out) = unsafe { (Instance::<P>::of(plugin), stream.as_ref()) };
    let Some(write) = out.and_then(|s| s.write) else {
        return false;
    };
    guard(false, || {
        let values = P::PARAMS.iter().enumerate();
        let bytes = state::write(values.map(|(n, p)| (p.id, instance.value(n))));
        let mut left = &bytes[..];
        while !left.is_empty() {
            // SAFETY: `left`의 길이만큼만 읽으라고 한다
            let wrote = unsafe { write(stream, left.as_ptr().cast(), left.len() as u64) };
            match usize::try_from(wrote) {
                Ok(n) if n > 0 && n <= left.len() => left = &left[n..],
                _ => return false,
            }
        }
        true
    })
}

unsafe extern "C" fn load<P: Plugin>(
    plugin: *const clap_plugin,
    stream: *const clap_istream,
) -> bool {
    // SAFETY: 메인 스레드에서 살아 있는 플러그인과 흐름을 준다
    let (instance, input) = unsafe { (Instance::<P>::of(plugin), stream.as_ref()) };
    let Some(read) = input.and_then(|s| s.read) else {
        return false;
    };
    guard(false, || {
        let (mut bytes, mut part) = (Vec::new(), [0u8; 4096]);
        loop {
            // SAFETY: `part`의 길이만큼만 쓰라고 한다
            let got = unsafe { read(stream, part.as_mut_ptr().cast(), part.len() as u64) };
            match usize::try_from(got) {
                Ok(0) => break,
                Ok(n) if n <= part.len() && bytes.len() + n <= state::MAX_BYTES => {
                    bytes.extend_from_slice(&part[..n]);
                }
                _ => return false,
            }
        }
        let Some(saved) = state::read(&bytes) else {
            return false;
        };
        // 저장된 것에 없으면 기본값, 모르는 번호는 넘긴다
        for (n, p) in P::PARAMS.iter().enumerate() {
            let found = saved.iter().find(|(id, _)| *id == p.id);
            instance.set_value(n, found.map_or(p.default, |(_, v)| p.clamp(*v)));
        }
        instance.reload.store(true, Ordering::Release);
        true
    })
}

const fn samples<P: Plugin>() -> td_plugin_sample {
    td_plugin_sample {
        count: Some(sound_count::<P>),
        set: Some(set_sound::<P>),
    }
}

unsafe extern "C" fn sound_count<P: Plugin>(_plugin: *const clap_plugin) -> u32 {
    P::SOUNDS as u32
}

unsafe extern "C" fn set_sound<P: Plugin>(
    plugin: *const clap_plugin,
    index: u32,
    sample: *const td_sample,
) -> bool {
    // SAFETY: 메인 스레드에서 꺼져 있을 때 부르고, `sample`은 부르는 동안 살아 있다
    let (sounds, sound) = unsafe { (Instance::<P>::of(plugin).sounds(), Sound::retain(sample)) };
    let Some(slot) = sounds.get_mut(index as usize) else {
        return false;
    };
    let fits = sample.is_null() || sound.is_some();
    if fits {
        *slot = sound;
    }
    fits
}
