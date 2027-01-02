//! 플러그인에 넘길 사건의 목록. 미리 잡아 둔 자리에 적는다.

use std::ffi::c_void;
use std::ptr;
use tunedora_abi::clap::events::{
    CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_NOTE_OFF, CLAP_EVENT_NOTE_ON, CLAP_EVENT_PARAM_VALUE,
    clap_event_header, clap_event_note, clap_event_param_value, clap_input_events,
    clap_output_events,
};

#[derive(Copy, Clone)]
#[repr(C)]
union Event {
    note: clap_event_note,
    param: clap_event_param_value,
}

/// 시각 순으로 넣는다
pub(crate) struct EventList(Vec<Event>);

// SAFETY: `cookie`는 늘 `NULL`이라 가리키는 것이 없다
unsafe impl Send for EventList {}

impl EventList {
    pub fn with_capacity(events: usize) -> Self {
        Self(Vec::with_capacity(events))
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// 자리가 없으면 `false`. 할당하지 않는다
    fn push(&mut self, event: Event) -> bool {
        let fits = self.0.len() < self.0.capacity();
        if fits {
            self.0.push(event);
        }
        fits
    }

    pub fn note_on(&mut self, at: u32, id: i32, key: u8, vel: f32) -> bool {
        self.note(CLAP_EVENT_NOTE_ON, at, id, key.into(), vel.into())
    }

    /// 어느 건반인지는 번호로 안다
    pub fn note_off(&mut self, at: u32, id: i32) -> bool {
        self.note(CLAP_EVENT_NOTE_OFF, at, id, -1, 0.0)
    }

    fn note(&mut self, kind: u16, at: u32, note_id: i32, key: i16, velocity: f64) -> bool {
        self.push(Event {
            note: clap_event_note {
                header: header::<clap_event_note>(kind, at),
                note_id,
                port_index: 0,
                channel: 0,
                key,
                velocity,
            },
        })
    }

    pub fn param(&mut self, at: u32, param_id: u32, value: f64) -> bool {
        self.push(Event {
            param: clap_event_param_value {
                header: header::<clap_event_param_value>(CLAP_EVENT_PARAM_VALUE, at),
                param_id,
                cookie: ptr::null_mut(),
                note_id: -1,
                port_index: -1,
                channel: -1,
                key: -1,
                value,
            },
        })
    }

    /// 이것을 쓰는 동안 목록을 고치지 않는다
    pub fn raw(&self) -> clap_input_events {
        clap_input_events {
            ctx: ptr::from_ref(&self.0).cast_mut().cast::<c_void>(),
            size: Some(size),
            get: Some(get),
        }
    }
}

fn header<T>(type_: u16, time: u32) -> clap_event_header {
    clap_event_header {
        size: size_of::<T>() as u32,
        time,
        space_id: CLAP_CORE_EVENT_SPACE_ID,
        type_,
        flags: 0,
    }
}

unsafe extern "C" fn size(list: *const clap_input_events) -> u32 {
    // SAFETY: `ctx`는 `raw`가 넣은 것이고 부르는 동안 살아 있다
    unsafe { (*(*list).ctx.cast::<Vec<Event>>()).len() as u32 }
}

unsafe extern "C" fn get(list: *const clap_input_events, index: u32) -> *const clap_event_header {
    // SAFETY: 위와 같다
    let events = unsafe { &*(*list).ctx.cast::<Vec<Event>>() };
    let event = events.get(index as usize);
    // 어느 사건이든 머리가 맨 앞에 있다
    event.map_or(ptr::null(), |e| ptr::from_ref(e).cast())
}

/// 플러그인이 내는 사건은 아직 쓰지 않는다
pub(crate) static NO_OUTPUT: clap_output_events = clap_output_events {
    ctx: ptr::null_mut(),
    try_push: Some(swallow),
};

unsafe extern "C" fn swallow(
    _list: *const clap_output_events,
    _event: *const clap_event_header,
) -> bool {
    true
}
