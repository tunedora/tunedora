use crate::events::{EventList, NO_OUTPUT};
use crate::host::as_audio;
use crate::plugin::Inner;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tunedora_abi::clap::audio_buffer::clap_audio_buffer;
use tunedora_abi::clap::process::{CLAP_PROCESS_ERROR, CLAP_PROCESS_SLEEP, clap_process};
use tunedora_engine::{EventKind, MAX_BLOCK, MAX_EVENTS, NodeEvent, RtProcessor};

pub(crate) const MAX_FRAMES: usize = MAX_BLOCK;

type Channel = Box<[f32; MAX_FRAMES]>;

/// 켜진 플러그인. 엔진에 꽂는다
pub struct Node {
    inner: Arc<Inner>,
    started: bool,
    /// 다음 사건까지 낼 소리가 없다고 했다
    asleep: bool,
    input: Option<[Channel; 2]>,
    output: [Channel; 2],
    events: EventList,
    /// 켠 뒤로 만든 샘플 수
    steady: i64,
}

impl Node {
    pub(crate) fn new(inner: Arc<Inner>, has_input: bool) -> Self {
        let silence = || [(); 2].map(|()| Box::new([0.0; MAX_FRAMES]));
        Self {
            inner,
            started: false,
            asleep: false,
            input: has_input.then(silence),
            output: silence(),
            events: EventList::with_capacity(MAX_EVENTS),
            steady: 0,
        }
    }

    fn run(&mut self, audio: &mut [[f32; 2]]) {
        let inner = &self.inner;
        if !self.started {
            // SAFETY: 켜진 플러그인을 오디오 스레드에서 처음 부른다
            self.started = unsafe { (inner.calls.start)(inner.raw()) };
            if !self.started {
                return audio.fill([0.0; 2]);
            }
        }
        let frames = audio.len();
        if let Some([left, right]) = &mut self.input {
            for ((l, r), a) in left.iter_mut().zip(right.iter_mut()).zip(audio.iter()) {
                [*l, *r] = *a;
            }
        }
        let mut pointers = |pair: &mut [Channel; 2]| pair.each_mut().map(|c| c.as_mut_ptr());
        let mut inputs = self.input.as_mut().map(&mut pointers);
        let mut outputs = pointers(&mut self.output);
        let buffer = |channels: &mut [*mut f32; 2]| clap_audio_buffer {
            data32: channels.as_mut_ptr(),
            data64: ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };
        let input = inputs.as_mut().map(buffer);
        let mut output = buffer(&mut outputs);
        let events = self.events.raw();
        let block = clap_process {
            steady_time: self.steady,
            frames_count: frames as u32,
            transport: ptr::null(),
            audio_inputs: input.as_ref().map_or(ptr::null(), ptr::from_ref),
            audio_outputs: &raw mut output,
            audio_inputs_count: input.is_some().into(),
            audio_outputs_count: 1,
            in_events: &raw const events,
            out_events: &raw const NO_OUTPUT,
        };
        // SAFETY: 켜진 플러그인을 오디오 스레드에서 부른다. 가리키는 것은 모두 이 함수가 들고 있다
        let status = unsafe { (inner.calls.process)(inner.raw(), &raw const block) };
        self.steady += frames as i64;
        self.asleep = status == CLAP_PROCESS_SLEEP;
        let [left, right] = &self.output;
        let sound = left[..frames].iter().chain(&right[..frames]);
        if status == CLAP_PROCESS_ERROR || !sound.copied().all(f32::is_finite) {
            // 숫자가 아닌 것이 하나라도 섞이면 뒤의 모든 소리가 망가진다
            return audio.fill([0.0; 2]);
        }
        for (a, (l, r)) in audio.iter_mut().zip(left.iter().zip(right.iter())) {
            *a = [*l, *r];
        }
    }
}

impl RtProcessor for Node {
    fn process(&mut self, audio: &mut [[f32; 2]], events: &[NodeEvent]) {
        if audio.len() > MAX_FRAMES {
            // 버퍼보다 길다. 엔진은 나눠서 부른다
            debug_assert!(false, "블록이 너무 길다");
            return audio.fill([0.0; 2]);
        }
        let quiet = events.is_empty() && audio.iter().all(|a| *a == [0.0; 2]);
        if self.asleep && quiet && !self.inner.side.wake.swap(false, Ordering::AcqRel) {
            self.steady += audio.len() as i64;
            return;
        }
        self.events.clear();
        for e in events {
            // 엔진은 `MAX_EVENTS`보다 많이 주지 않는다
            match e.kind {
                EventKind::On { key, vel } => self.events.note_on(e.at, e.id as i32, key, vel),
                EventKind::Off { key } => self.events.note_off(e.at, e.id as i32, key),
                EventKind::Param(value) => self.events.param(e.at, e.id, value),
            };
        }
        as_audio(|| self.run(audio));
    }

    fn reset(&mut self) {
        // SAFETY: 켜진 플러그인을 오디오 스레드에서 부른다
        as_audio(|| unsafe { (self.inner.calls.reset)(self.inner.raw()) });
        self.asleep = false;
    }
}

/// 엔진은 돌려받은 노드를 메인 스레드에서 버린다
impl Drop for Node {
    fn drop(&mut self) {
        let inner = &self.inner;
        if self.started {
            // SAFETY: 오디오 스레드는 이미 손을 뗐다. 남은 마지막 일을 여기서 대신 한다
            as_audio(|| unsafe { (inner.calls.stop)(inner.raw()) });
        }
        // SAFETY: 메인 스레드이고 처리를 멈췄다
        unsafe { (inner.calls.deactivate)(inner.raw()) };
        inner.active.store(false, Ordering::Release);
    }
}
