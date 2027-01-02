use crate::notes::ActiveNotes;
use tunedora_dsp::Ramp;

/// 소리를 만들거나 바꾸는 것 하나. 내장 플러그인도 밖의 플러그인도 이 모양으로 꽂는다
pub trait RtProcessor: Send {
    /// 들어온 소리를 그 자리에서 바꾼다. 악기에는 무음이 들어온다.
    ///
    /// 오디오 스레드에서 부른다. 할당하거나 기다리거나 죽으면 안 된다. `events`는 시각 순이다.
    fn process(&mut self, audio: &mut [[f32; 2]], events: &[NoteEvent]);

    /// 울리던 것을 모두 잊는다. 소리를 다 줄인 뒤에 부른다
    fn reset(&mut self);
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct NoteEvent {
    /// 블록 안의 자리
    pub at: u32,
    /// 켜고 끄는 것을 짝짓는 번호
    pub id: u32,
    pub kind: NoteKind,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum NoteKind {
    On {
        key: u8,
        /// 세기. 0~1
        vel: f32,
    },
    Off,
}

/// 오디오 스레드가 든 칸의 번호. 칸을 다시 쓰면 `generation`이 달라진다
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Handle {
    pub slot: u32,
    pub generation: u32,
}

/// 엔진이 한 번에 만드는 가장 긴 블록. 장치가 더 달라고 하면 나눠서 만든다
pub const MAX_BLOCK: usize = 1024;

/// 노드 하나가 한 블록에 받는 가장 많은 사건
pub const MAX_EVENTS: usize = 4096;

/// 칸의 수. 노드, 스트립, 연결마다 이만큼이다
pub(crate) const SLOTS: usize = 4096;

/// 오디오 스레드가 소유한다. 계획이 바뀌어도 살아남는다
pub(crate) struct NodeRuntime {
    pub generation: u32,
    pub processor: Box<dyn RtProcessor>,
    pub notes: ActiveNotes,
    /// 꽂고 뺄 때 튀지 않게 하는 음량
    pub level: Ramp,
    /// 패닉. 소리를 다 줄이고 나서 `reset`한다
    pub resetting: bool,
}

impl NodeRuntime {
    pub fn new(generation: u32, processor: Box<dyn RtProcessor>) -> Self {
        Self {
            generation,
            processor,
            notes: ActiveNotes::default(),
            level: Ramp::new(1.0),
            resetting: false,
        }
    }

    /// 소리를 다 줄였으면 악기에 남은 것을 지운다
    pub fn reset_when_quiet(&mut self) {
        if self.resetting && self.level.settled() == Some(0.0) {
            self.processor.reset();
            self.resetting = false;
        }
    }
}
