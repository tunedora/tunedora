//! 곡을 바꾸는 길. `command`만 쓴다. 다른 곳에서 쓰면 `xtask check-deps`가 막는다.

use crate::limits::{self, OutOfRange};
use crate::project::{Asset, Channel, Clip, Insert, Lane, Pattern, Project, Signature};
use crate::{AssetId, ChannelId, ClipId, Id, InsertId, LaneId, Ordered, PatternId, Table};
use tunedora_base::Tempo;

/// 고치는 중인 사본. 버리면 원래 곡은 그대로다
pub struct Draft(Project);

impl Draft {
    pub fn new(from: &Project) -> Self {
        Self(from.clone())
    }

    /// 지금까지 고친 모습
    pub fn project(&self) -> &Project {
        &self.0
    }

    pub fn new_id<K: Id>(&mut self) -> Result<K, OutOfRange> {
        let id = self.0.next_id;
        limits::id(id)?;
        self.0.next_id += 1;
        Ok(K::new(id))
    }

    pub fn channels(&mut self) -> &mut Ordered<ChannelId, Channel> {
        &mut self.0.channels
    }

    pub fn patterns(&mut self) -> &mut Ordered<PatternId, Pattern> {
        &mut self.0.patterns
    }

    pub fn lanes(&mut self) -> &mut Ordered<LaneId, Lane> {
        &mut self.0.lanes
    }

    pub fn clips(&mut self) -> &mut Table<ClipId, Clip> {
        &mut self.0.clips
    }

    pub fn inserts(&mut self) -> &mut Ordered<InsertId, Insert> {
        &mut self.0.inserts
    }

    pub fn assets(&mut self) -> &mut Table<AssetId, Asset> {
        &mut self.0.assets
    }

    pub fn set_tempo(&mut self, tempo: Tempo) {
        self.0.tempo = tempo;
    }

    pub fn set_swing(&mut self, swing: f32) {
        self.0.swing = swing;
    }

    pub fn set_signature(&mut self, signature: Signature) {
        self.0.signature = signature;
    }

    /// 다 고쳤다. 판 번호가 하나 오른다
    pub fn finish(mut self) -> Project {
        self.0.rev += 1;
        self.0
    }
}

/// `to`의 내용으로 돌아간다. 판 번호와 다음 번호는 `now`에서 이어 간다. 그래야 되돌린 뒤에 만든 것이
/// 지운 것의 번호를 다시 쓰지 않는다
pub fn restore(now: &Project, to: &Project) -> Project {
    Project {
        rev: now.rev + 1,
        next_id: now.next_id.max(to.next_id),
        ..to.clone()
    }
}
