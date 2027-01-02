//! 메인이 오디오에 한꺼번에 넘기는 것.

use crate::edge::DelayLine;
use crate::node::{Handle, NodeRuntime};
use crate::snapshot::Snapshot;

/// 한 블록 안에서 모두 바꿔 끼운다. 빠져나온 것은 같은 상자에 담겨 메인으로 돌아가 거기서 해제된다
pub(crate) struct Batch {
    /// 1씩 늘어난다
    pub no: u64,
    /// 꽂을 노드. 꽂고 나면 비어 있다
    pub nodes_in: Box<[Option<Box<NodeRuntime>>]>,
    /// `nodes_in`이 들어갈 칸
    pub node_slots: Box<[u32]>,
    pub strips_in: Box<[(Handle, Levels)]>,
    pub edges_in: Box<[NewEdge]>,
    /// 값이 바뀐 스트립
    pub levels: Box<[SetLevels]>,
    /// 값이 바뀐 노브
    pub params: Box<[SetParam]>,
    pub snapshot: Box<Snapshot>,
    /// 뺄 노드. 빼고 나면 차 있다
    pub nodes_out: Box<[(u32, Option<Box<NodeRuntime>>)]>,
}

/// 새 길이거나, 더 긴 지연 줄이 필요한 길
pub(crate) struct NewEdge {
    pub edge: Handle,
    /// 꽂으면 옛 줄이 여기로 나온다
    pub line: Option<Box<DelayLine>>,
    /// 처음부터 열려 있는가. 곡을 막 열었을 때다
    pub open: bool,
}

/// 왼쪽과 오른쪽에 곱할 값
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct Levels(pub [f32; 2]);

impl Levels {
    /// 가운데에서는 그대로이고, 한쪽으로 돌리면 반대쪽만 준다
    pub fn new(gain: f32, pan: f32, muted: bool) -> Self {
        if muted {
            return Self([0.0; 2]);
        }
        Self([gain * (1.0 - pan).min(1.0), gain * (1.0 + pan).min(1.0)])
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct SetLevels {
    pub strip: Handle,
    pub levels: Levels,
    /// 늦게 정한 것이 크다. 큐와 묶음의 순서가 섞여도 이것으로 가린다
    pub turn: u64,
}

/// 노브 하나를 돌린다
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct SetParam {
    pub node: Handle,
    pub id: u32,
    pub value: f64,
    /// [`SetLevels::turn`]과 같다
    pub turn: u64,
}
