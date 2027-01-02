use crate::table::Cost;
use crate::{AssetId, ChannelId, ClipId, InsertId, LaneId, NoteList, Ordered, PatternId, Table};
use std::sync::Arc;
use tunedora_base::{Flicks, Tempo, Ticks};

/// 곡 하나. 복제는 `Arc` 몇 개를 세는 것이 전부다.
///
/// 읽기만 할 수 있다. 바꾸는 것은 [`crate::edit`]이고 `command`만 쓴다.
#[derive(Clone, Debug)]
pub struct Project {
    pub(crate) rev: u64,
    pub(crate) next_id: u64,
    pub(crate) channels: Ordered<ChannelId, Channel>,
    pub(crate) patterns: Ordered<PatternId, Pattern>,
    pub(crate) lanes: Ordered<LaneId, Lane>,
    pub(crate) clips: Table<ClipId, Clip>,
    pub(crate) inserts: Ordered<InsertId, Insert>,
    pub(crate) master: InsertId,
    pub(crate) assets: Table<AssetId, Asset>,
    pub(crate) tempo: Tempo,
    pub(crate) signature: Signature,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Color(pub [u8; 3]);

/// 한 마디의 박 수와, 온음표를 몇으로 나눈 것이 한 박인지
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub beats: u8,
    pub unit: u8,
}

/// 소리 내는 것 하나. 패턴으로 치든 줄에 바로 놓든 소리는 채널에 속한다. 그래서 백 번 놓은 킥도
/// 음량을 한 번만 만지면 되고, 바꿔 끼우면 모두 바뀐다
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub name: Arc<str>,
    pub color: Option<Color>,
    pub source: Source,
    /// 나가는 인서트. 없으면 어디로도 보내지 않는다
    pub out: Option<InsertId>,
    /// 곱하는 값. 1이 그대로다
    pub gain: f32,
    /// -1(왼쪽)~1
    pub pan: f32,
    pub muted: bool,
}

/// 채널이 무엇으로 소리를 내는가
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Empty,
    Sample(AssetId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub name: Arc<str>,
    pub color: Option<Color>,
    pub len: Ticks,
    /// 채널마다의 노트
    pub parts: Table<ChannelId, Part>,
}

/// 패턴 안에서 채널 하나가 칠 것
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub notes: NoteList,
}

/// 플레이리스트의 줄. 소리와 묶이지 않는다. 아무 줄에나 아무 클립을 놓는다
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    pub name: Arc<str>,
    pub color: Option<Color>,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub lane: LaneId,
    /// 곡의 처음부터
    pub at: Ticks,
    pub muted: bool,
    pub source: ClipSource,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClipSource {
    Pattern(PatternClip),
    Audio(AudioClip),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PatternClip {
    pub pattern: PatternId,
    /// 패턴의 어디부터인가
    pub from: Ticks,
    /// 패턴보다 길면 되풀이한다
    pub len: Ticks,
}

/// 줄에 바로 놓은 소리. 길이는 시간이라서 템포를 바꿔도 소리는 그대로다
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AudioClip {
    /// 그 채널의 샘플을 튼다
    pub channel: ChannelId,
    /// 샘플의 어디부터 어디 앞까지인가. 샘플보다 길면 그만큼은 소리가 없다
    pub from: Flicks,
    /// 없으면 끝까지다. 길이가 다른 샘플로 바꿔 끼워도 끝까지 튼다
    pub to: Option<Flicks>,
    /// 채널의 음량에 더 곱한다
    pub gain: f32,
}

/// 믹서의 칸 하나
#[derive(Clone, Debug, PartialEq)]
pub struct Insert {
    pub name: Arc<str>,
    pub color: Option<Color>,
    /// 다음으로 보낼 곳. 마스터에는 없다
    pub out: Option<InsertId>,
    pub gain: f32,
    pub pan: f32,
    pub muted: bool,
}

/// 소리 파일 하나가 어디 있는지. 내용은 곡 밖에 있다
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: Arc<str>,
    pub path: Arc<str>,
    /// 내용의 SHA-256
    pub hash: [u8; 32],
    pub frames: u64,
    pub rate: u32,
    pub channels: u16,
}

impl Project {
    pub fn new() -> Self {
        let master = InsertId(1);
        let mut inserts = Ordered::default();
        let insert = Insert {
            name: "Master".into(),
            ..Insert::default()
        };
        inserts.insert(master, insert, None);
        Self {
            rev: 0,
            next_id: 2,
            channels: Ordered::default(),
            patterns: Ordered::default(),
            lanes: Ordered::default(),
            clips: Table::default(),
            inserts,
            master,
            assets: Table::default(),
            tempo: Tempo::HOUSE,
            signature: Signature { beats: 4, unit: 4 },
        }
    }

    /// 바뀔 때마다 커진다. 되돌려도 작아지지 않는다
    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn channels(&self) -> &Ordered<ChannelId, Channel> {
        &self.channels
    }

    pub fn patterns(&self) -> &Ordered<PatternId, Pattern> {
        &self.patterns
    }

    pub fn lanes(&self) -> &Ordered<LaneId, Lane> {
        &self.lanes
    }

    pub fn clips(&self) -> &Table<ClipId, Clip> {
        &self.clips
    }

    pub fn inserts(&self) -> &Ordered<InsertId, Insert> {
        &self.inserts
    }

    /// 모든 소리가 마지막에 모이는 인서트. 지울 수 없다
    pub fn master(&self) -> InsertId {
        self.master
    }

    pub fn assets(&self) -> &Table<AssetId, Asset> {
        &self.assets
    }

    pub fn tempo(&self) -> Tempo {
        self.tempo
    }

    pub fn signature(&self) -> Signature {
        self.signature
    }

    /// 이 인서트에서 마지막까지 거치는 길. 자기 자신부터다
    pub fn route(&self, from: InsertId) -> impl Iterator<Item = InsertId> {
        // 순환은 `command`가 막는다. 그래도 끝없이 돌지는 않게 한다
        std::iter::successors(Some(from), |id| self.inserts.get(*id)?.out).take(self.inserts.len())
    }
}

impl Default for Project {
    fn default() -> Self {
        Self::new()
    }
}

/// 담긴 곡이 같은가. 몇 번 고쳤는지는 보지 않는다
impl PartialEq for Project {
    fn eq(&self, o: &Self) -> bool {
        self.channels == o.channels
            && self.patterns == o.patterns
            && self.lanes == o.lanes
            && self.clips == o.clips
            && self.inserts == o.inserts
            && self.master == o.master
            && self.assets == o.assets
            && self.tempo == o.tempo
            && self.signature == o.signature
    }
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            name: "".into(),
            color: None,
            source: Source::Empty,
            out: None,
            gain: 1.0,
            pan: 0.0,
            muted: false,
        }
    }
}

impl Default for Insert {
    fn default() -> Self {
        Self {
            name: "".into(),
            color: None,
            out: None,
            gain: 1.0,
            pan: 0.0,
            muted: false,
        }
    }
}

impl Cost for Project {
    fn beyond(&self, other: Option<&Self>) -> usize {
        self.channels.beyond(other.map(|o| &o.channels))
            + self.patterns.beyond(other.map(|o| &o.patterns))
            + self.lanes.beyond(other.map(|o| &o.lanes))
            + self.clips.beyond(other.map(|o| &o.clips))
            + self.inserts.beyond(other.map(|o| &o.inserts))
            + self.assets.beyond(other.map(|o| &o.assets))
    }
}

impl Cost for Pattern {
    fn beyond(&self, other: Option<&Self>) -> usize {
        self.name.len() + self.parts.beyond(other.map(|o| &o.parts))
    }
}

impl Cost for Part {
    fn beyond(&self, other: Option<&Self>) -> usize {
        self.notes.beyond(other.map(|o| &o.notes))
    }
}

impl Cost for Channel {
    fn beyond(&self, _: Option<&Self>) -> usize {
        self.name.len()
    }
}

impl Cost for Lane {
    fn beyond(&self, _: Option<&Self>) -> usize {
        self.name.len()
    }
}

impl Cost for Insert {
    fn beyond(&self, _: Option<&Self>) -> usize {
        self.name.len()
    }
}

impl Cost for Asset {
    fn beyond(&self, _: Option<&Self>) -> usize {
        self.name.len() + self.path.len()
    }
}

impl Cost for Clip {
    fn beyond(&self, _: Option<&Self>) -> usize {
        0
    }
}
