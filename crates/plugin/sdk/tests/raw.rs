//! 호스트가 CLAP을 어떻게 부르든 견디는지, C 함수를 바로 불러 본다.

use std::ffi::c_void;
use std::ptr;
use tunedora_sdk::abi::clap::audio_buffer::clap_audio_buffer;
use tunedora_sdk::abi::clap::events::*;
use tunedora_sdk::abi::clap::factory::plugin_factory::*;
use tunedora_sdk::abi::clap::host::clap_host;
use tunedora_sdk::abi::clap::process::{CLAP_PROCESS_ERROR, clap_process};
use tunedora_sdk::abi::clap::version::CLAP_VERSION;
use tunedora_sdk::{Info, Kind, Param, Plugin, Processor, Setup, Unit, entry};

/// 들어온 것에 노브 값을 더한다
struct Add(f32);

impl Plugin for Add {
    const INFO: Info = Info {
        id: c"com.example.add",
        name: c"Add",
        vendor: c"Example",
        version: c"1",
        about: c"",
        kind: Kind::Effect,
    };
    const PARAMS: &'static [Param] = &[Param {
        id: 1,
        name: "Add",
        unit: Unit::Db,
        min: -10.0,
        max: 10.0,
        default: 0.0,
    }];

    fn new(setup: &Setup) -> Self {
        Self(setup.value(1) as f32)
    }
}

impl Processor for Add {
    fn param(&mut self, _id: u32, value: f64) {
        self.0 = value as f32;
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        left.iter_mut().chain(right).for_each(|s| *s += self.0);
    }

    fn reset(&mut self) {}
}

unsafe extern "C" fn nothing(_: *const clap_host) {}

unsafe extern "C" fn no_extension(
    _: *const clap_host,
    _: *const std::ffi::c_char,
) -> *const c_void {
    ptr::null()
}

unsafe extern "C" fn size(list: *const clap_input_events) -> u32 {
    // SAFETY: 아래에서 넣은 것이다
    unsafe { (*(*list).ctx.cast::<Vec<clap_event_param_value>>()).len() as u32 }
}

unsafe extern "C" fn get(list: *const clap_input_events, n: u32) -> *const clap_event_header {
    // SAFETY: 아래에서 넣은 것이다
    unsafe { &raw const (&(*(*list).ctx.cast::<Vec<clap_event_param_value>>()))[n as usize].header }
}

fn turn(time: u32, value: f64, size: usize) -> clap_event_param_value {
    clap_event_param_value {
        header: clap_event_header {
            size: size as u32,
            time,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_: CLAP_EVENT_PARAM_VALUE,
            flags: 0,
        },
        param_id: 1,
        cookie: ptr::null_mut(),
        note_id: -1,
        port_index: -1,
        channel: -1,
        key: -1,
        value,
    }
}

const WHOLE: usize = size_of::<clap_event_param_value>();

/// 입력과 출력이 같은 자리일 때와 아닐 때. 사건은 `(때, 값, 적힌 크기)`다
fn run(in_place: bool, frames: u32, events: &[(u32, f64, usize)]) -> (i32, Vec<f32>) {
    let host = clap_host {
        clap_version: CLAP_VERSION,
        host_data: ptr::null_mut(),
        name: c"Test".as_ptr(),
        vendor: c"".as_ptr(),
        url: c"".as_ptr(),
        version: c"".as_ptr(),
        get_extension: Some(no_extension),
        request_restart: Some(nothing),
        request_process: Some(nothing),
        request_callback: Some(nothing),
    };
    let entry = entry::<Add>();
    let list: Vec<_> = events.iter().map(|(t, v, s)| turn(*t, *v, *s)).collect();
    let mut given = [vec![1.0f32; 64], vec![2.0f32; 64]];
    let mut made = [vec![9.0f32; 64], vec![9.0f32; 64]];
    // SAFETY: CLAP이 정한 차례대로 한 스레드에서 부르고, 넘기는 것은 모두 이 함수가 들고 있다
    unsafe {
        let factory = entry.get_factory.unwrap()(CLAP_PLUGIN_FACTORY_ID.as_ptr());
        let factory = factory.cast::<clap_plugin_factory>();
        let create = (*factory).create_plugin.unwrap();
        let plugin = create(factory, &raw const host, c"com.example.add".as_ptr());
        let p = &*plugin;
        assert!(p.init.unwrap()(plugin) && p.activate.unwrap()(plugin, 48_000.0, 1, 64));
        assert!(p.start_processing.unwrap()(plugin));
        let mut from = given.each_mut().map(|c| c.as_mut_ptr());
        let mut to = match in_place {
            true => from,
            false => made.each_mut().map(|c| c.as_mut_ptr()),
        };
        let buffer = |c: &mut [*mut f32; 2]| clap_audio_buffer {
            data32: c.as_mut_ptr(),
            data64: ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };
        let (input, mut output) = (buffer(&mut from), buffer(&mut to));
        let events = clap_input_events {
            ctx: (&raw const list).cast_mut().cast(),
            size: Some(size),
            get: Some(get),
        };
        let block = clap_process {
            steady_time: 0,
            frames_count: frames,
            transport: ptr::null(),
            audio_inputs: &raw const input,
            audio_outputs: &raw mut output,
            audio_inputs_count: 1,
            audio_outputs_count: 1,
            in_events: &raw const events,
            out_events: ptr::null(),
        };
        let status = p.process.unwrap()(plugin, &raw const block);
        p.stop_processing.unwrap()(plugin);
        p.deactivate.unwrap()(plugin);
        p.destroy.unwrap()(plugin);
        (status, if in_place { given } else { made }.concat())
    }
}

#[test]
fn working_in_place_gives_the_same_sound() {
    let events = [(10, 3.0, WHOLE), (20, -1.0, WHOLE)];
    let (a, b) = (run(true, 64, &events), run(false, 64, &events));
    assert!(a == b && a.0 != CLAP_PROCESS_ERROR);
    let want = |n: usize, base: f32| match n {
        0..10 => base,
        10..20 => base + 3.0,
        _ => base - 1.0,
    };
    assert!((0..64).all(|n| a.1[n] == want(n, 1.0) && a.1[64 + n] == want(n, 2.0)));
}

#[test]
fn bad_events_and_lengths_do_no_harm() {
    // 블록 밖, 거꾸로 온 때, 모자라는 크기, 범위를 넘는 값
    let events = [
        (30, 1.0, WHOLE),
        (5, 99.0, WHOLE),
        (40, 7.0, 16),
        (999, 5.0, WHOLE),
    ];
    let (_, out) = run(false, 64, &events);
    assert!(out[..30].iter().all(|s| *s == 1.0));
    assert!(out[30..64].iter().all(|s| *s == 11.0));
    assert_eq!(run(false, 65, &[]).0, CLAP_PROCESS_ERROR);
    assert_eq!(run(false, 0, &[(0, 1.0, WHOLE)]).1, [9.0; 128]);
}
