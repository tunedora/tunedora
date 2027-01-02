//! 곡을 JSON으로 적고 읽는다.
//!
//! - 기본값인 칸은 적지 않는다
//! - 모르는 칸과 모르는 종류는 지녔다가 그대로 적는다
//! - 남이 준 파일로 본다. 읽은 것은 모두 [`crate::limits`]로 검사한다

use crate::extra::{Extra, Unknown};
use crate::limits::{self, OutOfRange};
use crate::{
    Asset, AssetId, AudioClip, Channel, ChannelId, Clip, ClipId, ClipSource, Color, Id, Insert,
    InsertId, Lane, LaneId, Note, NoteList, Ordered, Part, Pattern, PatternClip, PatternId,
    Project, SampleSource, Signature, Source, Table,
};
use serde::de::{DeserializeOwned, Error as _, MapAccess, Visitor};
use serde::ser::{SerializeMap, SerializeStruct};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::{error, fmt};
use tunedora_base::{Flicks, Tempo, Ticks};

/// 칸의 뜻이 바뀌면 오른다. 이보다 큰 파일은 열지 않는다
const MAJOR: u32 = 1;
/// 칸이 늘면 오른다. 이보다 큰 파일도 연다
const MINOR: u32 = 0;

/// 물건과 값의 수. 이보다 많으면 적지도 읽지도 않는다. 노트 하나에 물건 하나와 쉼표 다섯이 든다.
/// 모르는 칸은 글자의 백 배가 넘는 메모리를 쓸 수 있어서 글자 수만으로는 막지 못한다 `[측정]`
const MAX_OBJECTS: usize = 1_500_000;
const MAX_VALUES: usize = 10_000_000;

/// 곡을 읽지 못한 까닭
#[derive(Clone, Debug, PartialEq)]
pub enum FileError {
    /// 곡 파일이 아니거나 상했다
    Unreadable(String),
    /// 더 나중 판에서 만들었다
    TooNew {
        major: u32,
    },
    /// 담은 것이 너무 많다
    TooBig,
    Broken(Broken),
}

/// 읽히기는 하지만 곡으로 말이 안 되는 까닭
#[derive(Clone, Debug, PartialEq)]
pub enum Broken {
    OutOfRange(OutOfRange),
    /// 없는 것을 가리킨다
    Missing {
        kind: &'static str,
        id: u64,
    },
    /// 같은 번호가 둘이다
    Twice {
        kind: &'static str,
        id: u64,
    },
    /// 인서트끼리 돌고 돈다
    Cycle(InsertId),
    /// 마스터가 어딘가로 나간다
    Master,
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl error::Error for FileError {}

impl From<Broken> for FileError {
    fn from(b: Broken) -> Self {
        Self::Broken(b)
    }
}

impl From<serde_json::Error> for FileError {
    fn from(e: serde_json::Error) -> Self {
        Self::Unreadable(e.to_string())
    }
}

/// 파일의 맨 바깥
#[derive(Serialize, Deserialize)]
struct Song {
    format: [u32; 2],
    next_id: u64,
    bpm: f64,
    signature: Signature,
    #[serde(default, skip_serializing_if = "is_default")]
    swing: f32,
    master: InsertId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    channels: Vec<Row<ChannelId, Channel>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    patterns: Vec<Row<PatternId, Pattern>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    lanes: Vec<Row<LaneId, Lane>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    clips: Vec<Row<ClipId, Clip>>,
    inserts: Vec<Row<InsertId, Insert>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    assets: Vec<Row<AssetId, Asset>>,
    #[serde(flatten)]
    extra: Extra,
}

#[derive(Serialize, Deserialize)]
struct Row<K, V> {
    id: K,
    #[serde(flatten)]
    item: V,
}

fn rows<'a, K: Copy + 'a, V: Clone + 'a>(from: impl Iterator<Item = (K, &'a V)>) -> Vec<Row<K, V>> {
    from.map(|(id, v)| Row {
        id,
        item: v.clone(),
    })
    .collect()
}

impl Project {
    pub fn to_json(&self) -> Result<Vec<u8>, FileError> {
        #[expect(
            clippy::unnecessary_min_or_max,
            reason = "작은 번호가 오르면 뜻이 생긴다"
        )]
        let minor = MINOR.max(self.minor);
        let song = Song {
            format: [MAJOR, minor],
            next_id: self.next_id,
            bpm: self.tempo.bpm(),
            signature: self.signature,
            swing: self.swing,
            master: self.master,
            channels: rows(self.channels.iter()),
            patterns: rows(self.patterns.iter()),
            lanes: rows(self.lanes.iter()),
            clips: rows(self.clips.iter().map(|(k, v)| (*k, v))),
            inserts: rows(self.inserts.iter()),
            assets: rows(self.assets.iter().map(|(k, v)| (*k, v))),
            extra: self.extra.clone(),
        };
        let json = serde_json::to_vec(&song)?;
        check_size(&json)?;
        Ok(json)
    }

    /// 읽고 검사한다. 하나라도 말이 안 되면 열지 않는다
    pub fn from_json(json: &[u8]) -> Result<Self, FileError> {
        check_size(json)?;
        #[derive(Deserialize)]
        struct Head {
            format: [u32; 2],
        }
        // 나중 판의 것은 나머지를 읽지 못할 수 있으니 번호부터 본다
        let [major, _] = serde_json::from_slice::<Head>(json)?.format;
        if major > MAJOR {
            return Err(FileError::TooNew { major });
        }
        let song: Song = serde_json::from_slice(json)?;
        let mut last = 0;
        let project = Self {
            rev: 0,
            channels: ordered(song.channels, &mut last)?,
            patterns: ordered(song.patterns, &mut last)?,
            lanes: ordered(song.lanes, &mut last)?,
            clips: table(song.clips, &mut last)?,
            inserts: ordered(song.inserts, &mut last)?,
            master: song.master,
            assets: table(song.assets, &mut last)?,
            tempo: Tempo::from_bpm(song.bpm).ok_or(Broken::OutOfRange(OutOfRange {
                what: "tempo",
                min: 10.0,
                max: 999.0,
                got: song.bpm,
            }))?,
            signature: song.signature,
            swing: song.swing,
            next_id: 0,
            minor: song.format[1],
            extra: song.extra,
        };
        let notes = project.patterns.iter().flat_map(|(_, p)| p.parts.iter());
        let notes = notes.flat_map(|(_, part)| part.notes().iter().map(|n| n.id.0));
        // 적힌 번호를 믿지 않는다. 작으면 있는 것의 번호를 다시 쓰게 된다
        let used = notes.max().unwrap_or(0).max(last);
        limits::id(used).map_err(Broken::from)?;
        let project = Self {
            next_id: song.next_id.clamp(used + 1, limits::LAST_ID + 1),
            ..project
        };
        project.check()?;
        Ok(project)
    }
}

fn check_size(json: &[u8]) -> Result<(), FileError> {
    let (mut objects, mut values) = (0, 0);
    for byte in json {
        objects += usize::from(*byte == b'{');
        values += usize::from(*byte == b',');
    }
    if objects > MAX_OBJECTS || values > MAX_VALUES {
        return Err(FileError::TooBig);
    }
    Ok(())
}

fn table<K: Id, V>(rows: Vec<Row<K, V>>, last: &mut u64) -> Result<Table<K, V>, Broken> {
    let rows: Vec<(K, V)> = rows.into_iter().map(|r| (r.id, r.item)).collect();
    let table = Table::from_rows(rows).map_err(twice)?;
    let biggest = table.iter().last().map_or(0, |(id, _)| id.get());
    *last = (*last).max(biggest);
    Ok(table)
}

fn ordered<K: Id, V>(rows: Vec<Row<K, V>>, last: &mut u64) -> Result<Ordered<K, V>, Broken> {
    let order = rows.iter().map(|r| r.id).collect();
    Ok(Ordered::from_parts(table(rows, last)?, order))
}

pub(crate) fn twice<K: Id>(id: K) -> Broken {
    Broken::Twice {
        kind: K::KIND,
        id: id.get(),
    }
}

// 종류를 적는 것들

/// `kind`에 종류를 적고 나머지 칸을 나란히 적는다
#[derive(Serialize)]
struct Tagged<'a, T> {
    kind: &'static str,
    #[serde(flatten)]
    body: &'a T,
}

fn kind_of(fields: &mut Map<String, Value>, known: &[&'static str]) -> Option<&'static str> {
    let kind = fields.get("kind")?.as_str()?;
    let kind = known.iter().copied().find(|k| *k == kind)?;
    fields.remove("kind");
    Some(kind)
}

fn body<T: DeserializeOwned, E: serde::de::Error>(fields: Map<String, Value>) -> Result<T, E> {
    T::deserialize(Value::Object(fields)).map_err(E::custom)
}

impl Serialize for Unknown {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

impl Serialize for ClipSource {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Pattern(body) => {
                let kind = "pattern";
                Tagged { kind, body }.serialize(s)
            }
            Self::Audio(body) => {
                let kind = "audio";
                Tagged { kind, body }.serialize(s)
            }
            Self::Unknown(u) => u.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for ClipSource {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut fields = Map::deserialize(d)?;
        Ok(match kind_of(&mut fields, &["pattern", "audio"]) {
            Some("pattern") => Self::Pattern(body::<PatternClip, _>(fields)?),
            Some(_) => Self::Audio(body::<AudioClip, _>(fields)?),
            None => Self::Unknown(Unknown(Arc::new(fields))),
        })
    }
}

impl Serialize for Source {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Empty => s.serialize_struct("Source", 0)?.end(),
            Self::Sample(body) => {
                let kind = "sample";
                Tagged { kind, body }.serialize(s)
            }
            Self::Unknown(u) => u.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for Source {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut fields = Map::deserialize(d)?;
        Ok(match kind_of(&mut fields, &["sample"]) {
            Some(_) => Self::Sample(body::<SampleSource, _>(fields)?),
            None if fields.is_empty() => Self::Empty,
            None => Self::Unknown(Unknown(Arc::new(fields))),
        })
    }
}

// 노트. 수가 많아서 손으로 적는다

struct NoteRow<'a>(&'a Note, Option<&'a Extra>);

impl Serialize for NoteRow<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let n = self.0;
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("id", &n.id)?;
        map.serialize_entry("at", &n.at.0)?;
        map.serialize_entry("len", &n.len.0)?;
        map.serialize_entry("key", &n.key)?;
        map.serialize_entry("vel", &n.vel)?;
        if n.muted {
            map.serialize_entry("muted", &true)?;
        }
        for (k, v) in self.1.iter().flat_map(|e| e.iter()) {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

struct ReadNote(Note, Extra);

impl<'de> Deserialize<'de> for ReadNote {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Fields;
        impl<'de> Visitor<'de> for Fields {
            type Value = ReadNote;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a note")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ReadNote, A::Error> {
                let (mut id, mut at, mut len, mut key) = (None, None, None, None);
                let (mut vel, mut muted, mut extra) = (None, false, Map::new());
                while let Some(name) = map.next_key::<String>()? {
                    match name.as_str() {
                        "id" => id = Some(map.next_value()?),
                        "at" => at = Some(map.next_value()?),
                        "len" => len = Some(map.next_value()?),
                        "key" => key = Some(map.next_value()?),
                        "vel" => vel = Some(map.next_value()?),
                        "muted" => muted = map.next_value()?,
                        _ => drop(extra.insert(name, map.next_value()?)),
                    }
                }
                let missing = A::Error::missing_field;
                let note = Note {
                    id: id.ok_or_else(|| missing("id"))?,
                    at: Ticks(at.ok_or_else(|| missing("at"))?),
                    len: Ticks(len.ok_or_else(|| missing("len"))?),
                    key: key.ok_or_else(|| missing("key"))?,
                    vel: vel.ok_or_else(|| missing("vel"))?,
                    muted,
                };
                Ok(ReadNote(note, Extra::new(extra)))
            }
        }
        d.deserialize_map(Fields)
    }
}

impl Serialize for Part {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        struct Notes<'a>(&'a Part);
        impl Serialize for Notes<'_> {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                let notes = self.0.notes().iter();
                s.collect_seq(notes.map(|n| NoteRow(n, self.0.note_extra(n.id))))
            }
        }
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("notes", &Notes(self))?;
        for (k, v) in self.extra.iter() {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Part {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct File {
            notes: Vec<ReadNote>,
            #[serde(flatten)]
            extra: Extra,
        }
        let file = File::deserialize(d)?;
        let mut note_extra = BTreeMap::new();
        let mut notes = Vec::with_capacity(file.notes.len());
        for ReadNote(note, extra) in file.notes {
            if !extra.is_empty() {
                note_extra.insert(note.id, extra);
            }
            notes.push(note);
        }
        let mut list = NoteList::default();
        // 빼는 것이 없으니 실패하지 않는다. 같은 번호가 둘인지는 `check`가 본다
        let _ = list.edit(&[], &notes);
        Ok(Self::new(list, note_extra, file.extra))
    }
}

impl<K: Serialize, V: Serialize> Serialize for Table<K, V> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct RowRef<'a, K, V> {
            id: &'a K,
            #[serde(flatten)]
            item: &'a V,
        }
        s.collect_seq(self.iter().map(|(id, item)| RowRef { id, item }))
    }
}

impl<'de, K: Id + Deserialize<'de>, V: Deserialize<'de>> Deserialize<'de> for Table<K, V> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let rows = Vec::<Row<K, V>>::deserialize(d)?;
        table(rows, &mut 0).map_err(|b| D::Error::custom(format!("{b:?}")))
    }
}

// 값 하나하나를 적는 법

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let [r, g, b] = self.0;
        s.serialize_str(&format!("#{r:02x}{g:02x}{b:02x}"))
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        let bytes = text.strip_prefix('#').and_then(hex::read);
        bytes.map(Self).ok_or_else(|| D::Error::custom("color"))
    }
}

/// `4/4`
impl Serialize for Signature {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{}/{}", self.beats, self.unit))
    }
}

impl<'de> Deserialize<'de> for Signature {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        let read = |(beats, unit): (&str, &str)| {
            Some(Self {
                beats: beats.parse().ok()?,
                unit: unit.parse().ok()?,
            })
        };
        let signature = text.split_once('/').and_then(read);
        signature.ok_or_else(|| D::Error::custom("time signature"))
    }
}

pub(crate) fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

pub(crate) fn one() -> f32 {
    1.0
}

pub(crate) fn is_one(value: &f32) -> bool {
    *value == 1.0
}

macro_rules! number {
    ($module:ident, $type:ident) => {
        pub(crate) mod $module {
            use super::*;

            pub fn serialize<S: Serializer>(t: &$type, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_u64(t.0)
            }

            pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<$type, D::Error> {
                u64::deserialize(d).map($type)
            }
        }
    };
}

number!(ticks, Ticks);
number!(flicks, Flicks);

pub(crate) mod flicks_or_end {
    use super::*;

    pub fn serialize<S: Serializer>(t: &Option<Flicks>, s: S) -> Result<S::Ok, S::Error> {
        t.map(|t| t.0).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Flicks>, D::Error> {
        Ok(Option::<u64>::deserialize(d)?.map(Flicks))
    }
}

pub(crate) mod hex {
    use super::*;

    pub fn serialize<S: Serializer>(bytes: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        let text: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        s.serialize_str(&text)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        read(&text).ok_or_else(|| D::Error::custom("hash"))
    }

    pub fn read<const N: usize>(text: &str) -> Option<[u8; N]> {
        if text.len() != N * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut bytes = [0; N];
        for (n, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[n * 2..n * 2 + 2], 16).ok()?;
        }
        Some(bytes)
    }
}
