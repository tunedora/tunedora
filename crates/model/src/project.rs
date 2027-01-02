use crate::extra::{Extra, Unknown};
use crate::file::{flicks, flicks_or_end, hex, is_default, is_one, one, ticks};
use crate::table::Cost;
use crate::{
    AssetId, ChannelId, ClipId, InsertId, LaneId, Note, NoteId, NoteList, NoteRef, Ordered,
    PatternId, Table,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use tunedora_base::{Flicks, Tempo, Ticks};

/// 곡 하나. 복제는 `Arc` 몇 개를 세는 것이 전부다.
///
/// 읽기만 할 수 있다. 바꾸는 것은 [`crate::edit`]이고 `command`만 쓴다.
#[derive(Clone, Debug)]
pub struct Project {
    pub(crate) rev: u64,
    pub(crate) next_id: u64,
    /// 읽은 파일의 형식 번호. 나중 판의 칸을 지닌 채 낮춰 적지 않는다
    pub(crate) minor: u32,
    pub(crate) channels: Ordered<ChannelId, Channel>,
    pub(crate) patterns: Ordered<PatternId, Pattern>,
    pub(crate) lanes: Ordered<LaneId, Lane>,
    pub(crate) clips: Table<ClipId, Clip>,
    pub(crate) inserts: Ordered<InsertId, Insert>,
    pub(crate) master: InsertId,
    pub(crate) assets: Table<AssetId, Asset>,
    pub(crate) tempo: Tempo,
    pub(crate) signature: Signature,
    pub(crate) swing: f32,
    pub(crate) extra: Extra,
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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    pub name: Arc<str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub source: Source,
    /// 나가는 인서트. 없으면 어디로도 보내지 않는다
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<InsertId>,
    /// 곱하는 값. 1이 그대로다
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub gain: f32,
    /// -1(왼쪽)~1
    #[serde(default, skip_serializing_if = "is_default")]
    pub pan: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub muted: bool,
    /// 곡의 스윙에 곱하는 값
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub swing: f32,
    #[serde(flatten)]
    pub extra: Extra,
}

/// 채널이 무엇으로 소리를 내는가
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Source {
    #[default]
    Empty,
    Sample(SampleSource),
    Unknown(Unknown),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SampleSource {
    pub asset: AssetId,
    #[serde(default, skip_serializing_if = "is_default")]
    pub params: Params,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Source {
    pub fn sample(asset: AssetId) -> Self {
        Self::Sample(SampleSource {
            asset,
            params: Params::default(),
            extra: Extra::default(),
        })
    }
}

/// 사람이 만진 플러그인 노브. 없는 것은 플러그인의 기본값이다.
///
/// 번호와 뜻은 플러그인이 정한다. 모르는 번호도 지우지 않는다.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Params(Arc<BTreeMap<u32, f64>>);

impl Params {
    pub fn get(&self, id: u32) -> Option<f64> {
        self.0.get(&id).copied()
    }

    pub fn set(&mut self, id: u32, value: f64) {
        Arc::make_mut(&mut self.0).insert(id, value);
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = (u32, f64)> {
        self.0.iter().map(|(id, value)| (*id, *value))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub name: Arc<str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(with = "ticks")]
    pub len: Ticks,
    /// 채널마다의 노트
    #[serde(default, skip_serializing_if = "is_default")]
    pub parts: Table<ChannelId, Part>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// 패턴 안에서 채널 하나가 칠 것
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    notes: NoteList,
    /// 모르는 칸이 있는 노트는 드물다. 그런 것만 따로 든다
    note_extra: Option<Arc<BTreeMap<NoteId, Extra>>>,
    pub extra: Extra,
}

impl Part {
    pub(crate) fn new(notes: NoteList, note_extra: BTreeMap<NoteId, Extra>, extra: Extra) -> Self {
        Self {
            notes,
            note_extra: (!note_extra.is_empty()).then(|| Arc::new(note_extra)),
            extra,
        }
    }

    pub fn notes(&self) -> &NoteList {
        &self.notes
    }

    pub(crate) fn note_extra(&self, id: NoteId) -> Option<&Extra> {
        self.note_extra.as_ref()?.get(&id)
    }

    /// 빼고 넣는다. 뺀 번호로 다시 넣은 노트는 모르는 칸을 그대로 지닌다.
    ///
    /// 뺄 것 가운데 없는 것이 있으면 아무것도 하지 않고 그것을 돌려준다.
    pub fn edit(&mut self, remove: &[NoteRef], add: &[Note]) -> Result<(), NoteRef> {
        self.notes.edit(remove, add)?;
        if let Some(extra) = &mut self.note_extra {
            let back: HashSet<NoteId> = add.iter().map(|n| n.id).collect();
            let gone = |id: &NoteId| !back.contains(id) && extra.contains_key(id);
            let gone: Vec<NoteId> = remove.iter().map(|r| r.id).filter(gone).collect();
            if !gone.is_empty() {
                let map = Arc::make_mut(extra);
                gone.iter().for_each(|id| drop(map.remove(id)));
            }
            if extra.is_empty() {
                self.note_extra = None;
            }
        }
        Ok(())
    }
}

/// 플레이리스트의 줄. 소리와 묶이지 않는다. 아무 줄에나 아무 클립을 놓는다
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    pub name: Arc<str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub muted: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub lane: LaneId,
    /// 곡의 처음부터
    #[serde(with = "ticks")]
    pub at: Ticks,
    #[serde(default, skip_serializing_if = "is_default")]
    pub muted: bool,
    pub source: ClipSource,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClipSource {
    Pattern(PatternClip),
    Audio(AudioClip),
    Unknown(Unknown),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatternClip {
    pub pattern: PatternId,
    /// 패턴의 어디부터인가
    #[serde(with = "ticks")]
    pub from: Ticks,
    /// 패턴보다 길면 되풀이한다
    #[serde(with = "ticks")]
    pub len: Ticks,
    #[serde(flatten)]
    pub extra: Extra,
}

/// 줄에 바로 놓은 소리. 길이는 시간이라서 템포를 바꿔도 소리는 그대로다
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioClip {
    /// 그 채널의 샘플을 튼다
    pub channel: ChannelId,
    /// 샘플의 어디부터 어디 앞까지인가. 샘플보다 길면 그만큼은 소리가 없다
    #[serde(with = "flicks")]
    pub from: Flicks,
    /// 없으면 끝까지다. 길이가 다른 샘플로 바꿔 끼워도 끝까지 튼다
    #[serde(
        default,
        with = "flicks_or_end",
        skip_serializing_if = "Option::is_none"
    )]
    pub to: Option<Flicks>,
    /// 채널의 음량에 더 곱한다
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub gain: f32,
    #[serde(flatten)]
    pub extra: Extra,
}

/// 믹서의 칸 하나
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Insert {
    pub name: Arc<str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// 다음으로 보낼 곳. 마스터에는 없다
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<InsertId>,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub gain: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub pan: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub muted: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

/// 소리 파일 하나가 어디 있는지. 내용은 곡 밖에 있다
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub name: Arc<str>,
    pub path: Arc<str>,
    /// 내용의 SHA-256
    #[serde(with = "hex")]
    pub hash: [u8; 32],
    pub frames: u64,
    pub rate: u32,
    pub channels: u16,
    #[serde(flatten)]
    pub extra: Extra,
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
            minor: 0,
            channels: Ordered::default(),
            patterns: Ordered::default(),
            lanes: Ordered::default(),
            clips: Table::default(),
            inserts,
            master,
            assets: Table::default(),
            tempo: Tempo::HOUSE,
            signature: Signature { beats: 4, unit: 4 },
            swing: 0.0,
            extra: Extra::default(),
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

    /// 0이 곧은 박이다. 노트는 옮기지 않고 재생할 때 건다
    pub fn swing(&self) -> f32 {
        self.swing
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
            && self.swing == o.swing
            && self.extra == o.extra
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
            swing: 1.0,
            extra: Extra::default(),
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
            extra: Extra::default(),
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
        /// 모르는 칸이 붙은 노트 하나에 드는 바이트. 칸은 함께 쓰므로 표의 한 칸이다. 어림한 값이다
        const EACH: usize = 50;
        let shared = |extra: &Arc<_>| {
            let twin = other.and_then(|o| o.note_extra.as_ref());
            twin.is_some_and(|t| Arc::ptr_eq(extra, t))
        };
        let extra = self.note_extra.as_ref().filter(|e| !shared(e));
        let extra = extra.map_or(0, |e| e.len() * EACH);
        extra + self.notes.beyond(other.map(|o| &o.notes))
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
