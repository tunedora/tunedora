use crate::instance::{Instance, guard};
use crate::{Kind, Note, Plugin};
use std::ptr;
use std::slice;
use std::sync::atomic::Ordering;
use tunedora_abi::clap::audio_buffer::clap_audio_buffer;
use tunedora_abi::clap::events::{
    CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_NOTE_CHOKE, CLAP_EVENT_NOTE_OFF, CLAP_EVENT_NOTE_ON,
    CLAP_EVENT_PARAM_VALUE, clap_event_header, clap_event_note, clap_event_param_value,
    clap_input_events,
};
use tunedora_abi::clap::process::{
    CLAP_PROCESS_CONTINUE, CLAP_PROCESS_ERROR, CLAP_PROCESS_SLEEP, clap_process,
    clap_process_status,
};

/// 켜진 동안 오디오 스레드가 쓰는 것
pub(crate) struct Audio<P> {
    pub processor: P,
    max_frames: usize,
    /// 처리하다 패닉이 났다. 다시 켤 때까지 무음만 낸다
    broken: bool,
}

enum Event {
    On(Note, f32),
    Off(Note),
    Choke(Note),
    Param(u32, f64),
}

impl<P: Plugin> Audio<P> {
    pub fn new(processor: P, max_frames: usize) -> Self {
        Self {
            processor,
            max_frames,
            broken: false,
        }
    }

    /// # Safety
    ///
    /// `block`이 가리키는 버퍼와 사건은 CLAP이 정한 모양이고 부르는 동안 살아 있어야 한다.
    pub unsafe fn process(
        &mut self,
        instance: &Instance<P>,
        block: &clap_process,
    ) -> clap_process_status {
        let frames = block.frames_count as usize;
        if frames > self.max_frames {
            return CLAP_PROCESS_ERROR;
        }
        // SAFETY: 부른 쪽이 약속했다
        let Some(out) = (unsafe { outputs(block, frames) }) else {
            return CLAP_PROCESS_ERROR;
        };
        let silent = P::INFO.kind == Kind::Instrument || self.broken;
        // SAFETY: 위와 같다. 입력이 출력과 같은 자리일 수 있으므로 `&mut`을 만들기 전에 옮긴다
        let [left, right] = unsafe {
            take_input(block, silent, out, frames);
            out.map(|p| slice::from_raw_parts_mut(p, frames))
        };
        if self.broken {
            return CLAP_PROCESS_ERROR;
        }
        let done = guard(CLAP_PROCESS_ERROR, || {
            if instance.reload.swap(false, Ordering::Acquire) {
                for (n, p) in P::PARAMS.iter().enumerate() {
                    self.processor.param(p.id, instance.value(n));
                }
            }
            let mut from = 0;
            // SAFETY: 위와 같다
            for (at, event) in unsafe { events(block.in_events) } {
                let at = at.clamp(from, frames);
                if at > from {
                    let (left, right) = (&mut left[from..at], &mut right[from..at]);
                    self.processor.render(left, right);
                    from = at;
                }
                self.take(instance, event);
            }
            if from < frames {
                let (left, right) = (&mut left[from..], &mut right[from..]);
                self.processor.render(left, right);
            }
            if self.processor.is_silent() {
                CLAP_PROCESS_SLEEP
            } else {
                CLAP_PROCESS_CONTINUE
            }
        });
        if done == CLAP_PROCESS_ERROR {
            self.broken = true;
            left.fill(0.0);
            right.fill(0.0);
        }
        done
    }

    fn take(&mut self, instance: &Instance<P>, event: Event) {
        match event {
            Event::On(note, vel) => self.processor.note_on(note, vel),
            Event::Off(note) => self.processor.note_off(note),
            Event::Choke(note) => self.processor.choke(note),
            Event::Param(id, value) => {
                if let Some((n, p)) = Instance::<P>::param(id) {
                    let value = p.clamp(value);
                    instance.set_value(n, value);
                    self.processor.param(id, value);
                }
            }
        }
    }
}

/// 소리를 내지 않을 때 온 노브 값을 받는다. 켜져 있으면 오디오 스레드, 꺼져 있으면 메인이 부른다
///
/// # Safety
///
/// `list`는 `NULL`이거나 부르는 동안 살아 있어야 하고, 처리와 겹쳐 부르지 않는다.
pub(crate) unsafe fn flush<P: Plugin>(instance: &Instance<P>, list: *const clap_input_events) {
    // SAFETY: 부른 쪽이 약속했다
    let (audio, events) = unsafe { (instance.audio(), events(list)) };
    for (_, event) in events {
        let Event::Param(id, value) = event else {
            continue;
        };
        match (&mut *audio, Instance::<P>::param(id)) {
            (Some(audio), _) => audio.take(instance, event),
            (None, Some((n, p))) => instance.set_value(n, p.clamp(value)),
            (None, None) => {}
        }
    }
}

/// 첫 출력. 두 채널이 아니거나 겹쳐 있으면 쓰지 않는다
///
/// # Safety
///
/// `block`의 버퍼는 CLAP이 정한 모양이어야 한다.
unsafe fn outputs(block: &clap_process, frames: usize) -> Option<[*mut f32; 2]> {
    if block.audio_outputs_count == 0 {
        return None;
    }
    // SAFETY: 수가 0이 아니면 첫 칸이 있다
    let [left, right] = unsafe { channels(block.audio_outputs)? };
    let apart = left.addr().abs_diff(right.addr()) >= frames * size_of::<f32>();
    (left != right && apart).then_some([left, right])
}

/// 입력을 출력 자리로 옮긴다. 입력이 없거나 `silent`면 무음을 넣는다
///
/// # Safety
///
/// `block`의 버퍼는 CLAP이 정한 모양이고, `out`에는 `frames`개씩 쓸 수 있어야 한다.
unsafe fn take_input(block: &clap_process, silent: bool, out: [*mut f32; 2], frames: usize) {
    let input = match block.audio_inputs_count {
        0 => None,
        _ if silent => None,
        // SAFETY: 수가 0이 아니면 첫 칸이 있다
        _ => unsafe { channels(block.audio_inputs) },
    };
    for (n, out) in out.into_iter().enumerate() {
        // SAFETY: 채널마다 `frames`개가 있다. 같은 자리여도 된다
        unsafe {
            match input {
                Some(input) => ptr::copy(input[n], out, frames),
                None => ptr::write_bytes(out, 0, frames),
            }
        }
    }
}

/// # Safety
///
/// `buffer`는 `NULL`이거나 CLAP이 정한 모양이어야 한다.
unsafe fn channels(buffer: *const clap_audio_buffer) -> Option<[*mut f32; 2]> {
    // SAFETY: 부른 쪽이 약속했다
    let buffer = unsafe { buffer.as_ref()? };
    if buffer.channel_count != 2 || buffer.data32.is_null() {
        return None;
    }
    // SAFETY: 채널이 둘이므로 포인터도 둘이다
    let both = unsafe { *buffer.data32.cast::<[*mut f32; 2]>() };
    both.iter().all(|p| !p.is_null()).then_some(both)
}

/// 아는 사건만 블록 안의 자리와 함께 꺼낸다
///
/// # Safety
///
/// `list`는 `NULL`이거나 `'a` 동안 살아 있어야 한다.
unsafe fn events<'a>(list: *const clap_input_events) -> impl Iterator<Item = (usize, Event)> + 'a {
    // SAFETY: 부른 쪽이 약속했다
    let count = unsafe { list.as_ref().and_then(|l| Some(l.size?(list))) };
    (0..count.unwrap_or(0)).filter_map(move |n| {
        // SAFETY: `n`은 방금 들은 수보다 작다
        let header = unsafe { (*list).get?(list, n) };
        // SAFETY: 호스트는 `NULL`이거나 부르는 동안 살아 있는 사건을 준다
        let h = unsafe { header.as_ref()? };
        if h.space_id != CLAP_CORE_EVENT_SPACE_ID {
            return None;
        }
        let event = match h.type_ {
            CLAP_EVENT_NOTE_ON | CLAP_EVENT_NOTE_OFF | CLAP_EVENT_NOTE_CHOKE => {
                // SAFETY: 종류가 노트다. 크기는 `body`가 본다
                let e = unsafe { body::<clap_event_note>(header)? };
                let note = Note {
                    id: e.note_id,
                    channel: e.channel,
                    key: e.key,
                };
                match h.type_ {
                    CLAP_EVENT_NOTE_ON if e.velocity.is_nan() => return None,
                    CLAP_EVENT_NOTE_ON => Event::On(note, e.velocity.clamp(0.0, 1.0) as f32),
                    CLAP_EVENT_NOTE_OFF => Event::Off(note),
                    _ => Event::Choke(note),
                }
            }
            CLAP_EVENT_PARAM_VALUE => {
                // SAFETY: 종류가 노브 값이다. 크기는 `body`가 본다
                let e = unsafe { body::<clap_event_param_value>(header)? };
                Event::Param(e.param_id, e.value)
            }
            _ => return None,
        };
        Some((h.time as usize, event))
    })
}

/// # Safety
///
/// `header`는 살아 있는 사건이고 그 종류의 모양이 `T`여야 한다.
unsafe fn body<'a, T>(header: *const clap_event_header) -> Option<&'a T> {
    // SAFETY: 적힌 크기가 `T`보다 작으면 읽지 않는다
    unsafe { ((*header).size as usize >= size_of::<T>()).then(|| &*header.cast::<T>()) }
}
