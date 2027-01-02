use crate::batch::SetParam;
use crate::notes::ActiveNotes;
use tunedora_dsp::Ramp;

/// 소리를 만들거나 바꾸는 것 하나. 내장 플러그인도 밖의 플러그인도 이 모양으로 꽂는다
pub trait RtProcessor: Send {
    /// 들어온 소리를 그 자리에서 바꾼다. 악기에는 무음이 들어온다.
    ///
    /// 오디오 스레드에서 부른다. 할당하거나 기다리거나 죽으면 안 된다. `events`는 시각 순이다.
    fn process(&mut self, audio: &mut [[f32; 2]], events: &[NodeEvent]);

    /// 울리던 것을 모두 잊는다. 소리를 다 줄인 뒤에 부른다
    fn reset(&mut self);
}

/// 악기나 이펙트가 블록 안에서 받는 것 하나
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct NodeEvent {
    /// 블록 안의 자리
    pub at: u32,
    /// 노트를 켜고 끄는 것을 짝짓는 번호. 노브면 노브의 번호다
    pub id: u32,
    pub kind: EventKind,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum EventKind {
    On {
        key: u8,
        /// 세기. 0~1
        vel: f32,
    },
    Off {
        key: u8,
    },
    /// 노브를 이 값으로 돌린다
    Param(f64),
}

/// 채널이나 인서트에 꽂을 것
pub struct Plugged {
    pub processor: Box<dyn RtProcessor>,
    /// 노브마다 번호와 기본값. 여기 없는 번호는 보내지 않는다
    pub params: Vec<(u32, f64)>,
}

impl Plugged {
    /// 노브가 없는 것
    pub fn new(processor: impl RtProcessor + 'static) -> Self {
        Self {
            processor: Box::new(processor),
            params: Vec::new(),
        }
    }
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
/// 그 가운데 노브에 쓰는 것
pub(crate) const MAX_PARAMS: usize = 512;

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
    params: Box<[Param]>,
    /// `params`에 아직 알리지 않은 것이 있다
    turned: bool,
}

/// 노브 하나. 오디오가 알릴 때까지 마지막 값만 들고 있다
#[derive(Copy, Clone)]
struct Param {
    id: u32,
    value: f64,
    turn: u64,
    changed: bool,
}

impl NodeRuntime {
    pub fn new(generation: u32, plugged: Plugged) -> Self {
        let params = plugged.params.into_iter().map(|(id, value)| Param {
            id,
            value,
            turn: 0,
            changed: false,
        });
        Self {
            generation,
            processor: plugged.processor,
            params: params.collect(),
            turned: false,
            notes: ActiveNotes::default(),
            level: Ramp::new(1.0),
            resetting: false,
        }
    }

    /// 노브를 돌린다. 더 나중에 돌린 것이 이미 왔으면 버린다
    pub fn set_param(&mut self, set: &SetParam) {
        let found = self.params.iter_mut().find(|p| p.id == set.id);
        if let Some(p) = found.filter(|p| set.turn >= p.turn) {
            (p.value, p.turn, p.changed) = (set.value, set.turn, true);
            self.turned = true;
        }
    }

    /// 돌린 노브를 블록의 처음에 알린다. 너무 많으면 나머지는 다음 블록에 알린다
    pub fn tell_params(&mut self, events: &mut Vec<NodeEvent>) {
        if !std::mem::take(&mut self.turned) {
            return;
        }
        for p in self.params.iter_mut().filter(|p| p.changed) {
            if events.len() == MAX_PARAMS {
                self.turned = true;
                break;
            }
            p.changed = false;
            events.push(NodeEvent {
                at: 0,
                id: p.id,
                kind: EventKind::Param(p.value),
            });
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
