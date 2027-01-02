use tunedora_base::{Flicks, Ticks};
use tunedora_model::{
    Asset, AssetId, ChannelId, ClipId, Color, InsertId, LaneId, NoteId, NoteRef, PatternId,
    Signature,
};

/// 한 번에 적용하는 명령 묶음. 하나라도 안 되면 모두 하지 않는다. undo 한 번이 이것 하나다
#[derive(Clone, Debug, Default)]
pub struct Transaction {
    /// 되돌리기 목록에 보일 이름
    pub label: String,
    pub commands: Vec<Command>,
}

/// 아직 없는 것을 가리키는 이름. 그 묶음 안에서만 뜻이 있다
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct TempId(pub u32);

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Ref<T> {
    Id(T),
    /// 앞선 명령이 만든 것
    New(TempId),
}

impl<T> From<T> for Ref<T> {
    fn from(id: T) -> Self {
        Self::Id(id)
    }
}

/// `at`은 차례에서 몇 번째인지다. 없으면 맨 끝이다
#[derive(Clone, Debug)]
pub enum Command {
    AddAsset {
        temp: TempId,
        asset: Asset,
    },

    AddChannel {
        temp: TempId,
        name: String,
        at: Option<usize>,
    },
    SetChannel {
        id: Ref<ChannelId>,
        set: ChannelSet,
    },
    MoveChannel {
        id: Ref<ChannelId>,
        at: usize,
    },
    /// 그 채널의 노트와 줄에 놓은 소리도 함께 없어진다
    RemoveChannel {
        id: Ref<ChannelId>,
    },

    AddPattern {
        temp: TempId,
        name: String,
        len: Ticks,
        at: Option<usize>,
    },
    /// 노트까지 그대로 베껴 바로 뒤에 놓는다
    CopyPattern {
        temp: TempId,
        id: Ref<PatternId>,
        name: String,
    },
    SetPattern {
        id: Ref<PatternId>,
        set: PatternSet,
    },
    MovePattern {
        id: Ref<PatternId>,
        at: usize,
    },
    /// 그 패턴의 클립도 함께 없어진다
    RemovePattern {
        id: Ref<PatternId>,
    },

    /// 뺀 다음 넣는다. 옮기거나 고치는 것은 뺀 번호로 다시 넣는 것이다
    EditNotes {
        pattern: Ref<PatternId>,
        channel: Ref<ChannelId>,
        remove: Vec<NoteRef>,
        add: Vec<NewNote>,
    },

    AddLane {
        temp: TempId,
        name: String,
        at: Option<usize>,
    },
    SetLane {
        id: Ref<LaneId>,
        set: LaneSet,
    },
    MoveLane {
        id: Ref<LaneId>,
        at: usize,
    },
    /// 그 줄의 클립도 함께 없어진다
    RemoveLane {
        id: Ref<LaneId>,
    },

    AddClip {
        temp: TempId,
        lane: Ref<LaneId>,
        at: Ticks,
        source: NewSource,
    },
    SetClip {
        id: Ref<ClipId>,
        set: ClipSet,
    },
    RemoveClip {
        id: Ref<ClipId>,
    },

    AddInsert {
        temp: TempId,
        name: String,
        at: Option<usize>,
    },
    SetInsert {
        id: Ref<InsertId>,
        set: InsertSet,
    },
    MoveInsert {
        id: Ref<InsertId>,
        at: usize,
    },
    /// 이리로 오던 것은 이것이 나가던 곳으로 간다
    RemoveInsert {
        id: Ref<InsertId>,
    },

    SetTempo(f64),
    SetSwing(f32),
    SetSignature(Signature),
}

#[derive(Clone, Debug)]
pub enum ChannelSet {
    Name(String),
    Color(Option<Color>),
    /// 샘플을 끼운다. 이미 줄에 놓은 것도 모두 이 소리가 된다
    Sample(Ref<AssetId>),
    Out(Option<Ref<InsertId>>),
    Gain(f32),
    Pan(f32),
    Muted(bool),
    /// 곡의 스윙에 곱하는 값
    Swing(f32),
    /// 채널이 쓰는 악기의 노브. 샘플을 끼운 채널만 된다
    Param {
        id: u32,
        value: f64,
    },
}

#[derive(Clone, Debug)]
pub enum PatternSet {
    Name(String),
    Color(Option<Color>),
    /// 줄여도 넘친 노트를 지우지 않는다. 다시 늘이면 나온다
    Len(Ticks),
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct NewNote {
    /// 같은 명령에서 뺀 노트의 번호. 없으면 새 노트다
    pub id: Option<NoteId>,
    pub at: Ticks,
    pub len: Ticks,
    pub key: u8,
    pub vel: f32,
    pub muted: bool,
}

#[derive(Clone, Debug)]
pub enum LaneSet {
    Name(String),
    Color(Option<Color>),
    Muted(bool),
}

#[derive(Copy, Clone, Debug)]
pub enum NewSource {
    Pattern {
        pattern: Ref<PatternId>,
        from: Ticks,
        len: Ticks,
    },
    /// 채널의 샘플을 줄에 바로 놓는다
    Audio {
        channel: Ref<ChannelId>,
        from: Flicks,
        to: Option<Flicks>,
        gain: f32,
    },
}

#[derive(Copy, Clone, Debug)]
pub enum ClipSet {
    Lane(Ref<LaneId>),
    At(Ticks),
    Muted(bool),
    /// 패턴 클립의 안쪽 시작점과 길이
    Span {
        from: Ticks,
        len: Ticks,
    },
    /// 소리 클립의 시작과 끝
    Trim {
        from: Flicks,
        to: Option<Flicks>,
    },
    Gain(f32),
}

#[derive(Clone, Debug)]
pub enum InsertSet {
    Name(String),
    Color(Option<Color>),
    Out(Option<Ref<InsertId>>),
    Gain(f32),
    Pan(f32),
    Muted(bool),
}
