//! 오디오 스레드가 읽는 계획. 메인이 만들고, 만든 뒤에는 바뀌지 않는다.

use crate::beat::{BeatClock, Swing};
use crate::node::Handle;
use crate::notes::SongNote;
use crate::voice::ClipSound;
use tunedora_base::Ticks;
use tunedora_model::{ChannelId, ClipId, Note, NoteList, PatternId};

pub(crate) struct Snapshot {
    pub clock: BeatClock,
    /// 번호 순
    pub channels: Box<[ChannelPlan]>,
    /// 소리가 흐르는 차례. 마지막이 마스터다
    pub inserts: Box<[InsertPlan]>,
    /// 번호 순
    pub patterns: Box<[PatternPlan]>,
    /// 시작하는 차례
    pub clips: Box<[PatternClipPlan]>,
    /// `clips`를 번호로 찾는 표
    pub clip_index: Box<[(ClipId, u32)]>,
    /// 시작하는 차례
    pub sounds: Box<[SoundClipPlan]>,
    /// 인서트마다 블록 하나
    pub buffers: Box<[[f32; 2]]>,
}

pub(crate) struct ChannelPlan {
    pub id: ChannelId,
    pub strip: Handle,
    /// 지금 노트를 받는 악기
    pub node: Option<Handle>,
    /// 바꿔 끼워서 나가는 중인 악기
    pub leaving: Box<[Handle]>,
    pub outs: Box<[EdgePlan]>,
}

pub(crate) struct InsertPlan {
    pub strip: Handle,
    pub nodes: Box<[Handle]>,
    pub outs: Box<[EdgePlan]>,
}

/// 소리가 다음 인서트로 가는 길 하나
pub(crate) struct EdgePlan {
    pub edge: Handle,
    /// 받는 인서트가 몇 번째인가. 보내는 것보다 늘 뒤다
    pub to: u32,
    /// 거짓이면 닫는 중이다
    pub on: bool,
    /// 늦출 샘플 수
    pub delay: u32,
    /// 닫기 전에 기다릴 샘플 수. 지운 이펙트 안에 남은 소리가 이만큼 더 나온다
    pub linger: u32,
    /// 이 길이 닿는 곳에서 마스터를 나갈 때까지의 샘플 수
    pub rest: u32,
}

pub(crate) struct PatternPlan {
    pub id: PatternId,
    pub len: u64,
    pub parts: Box<[PartPlan]>,
}

pub(crate) struct PartPlan {
    /// 몇 번째 채널인가. 이 차례로 늘어놓는다
    pub channel: u32,
    pub notes: NoteList,
    pub swing: Swing,
}

pub(crate) struct PatternClipPlan {
    pub id: ClipId,
    /// 몇 번째 패턴인가
    pub pattern: u32,
    /// 곡의 자리, 패턴 안의 시작점, 길이. 틱이다
    pub at: u64,
    pub from: u64,
    pub len: u64,
    pub span: Span,
}

pub(crate) struct SoundClipPlan {
    pub sound: ClipSound,
    pub span: Span,
}

/// 곡에서 차지하는 샘플 구간
#[derive(Copy, Clone)]
pub(crate) struct Span {
    pub start: u64,
    pub end: u64,
    /// 이것과 앞의 것들 가운데 가장 늦게 끝나는 자리. 앞으로 훑다가 멈출 때를 안다
    pub reach: u64,
}

pub(crate) trait Spanned {
    fn span(&self) -> Span;
    fn span_mut(&mut self) -> &mut Span;
}

impl Spanned for PatternClipPlan {
    fn span(&self) -> Span {
        self.span
    }
    fn span_mut(&mut self) -> &mut Span {
        &mut self.span
    }
}

impl Spanned for SoundClipPlan {
    fn span(&self) -> Span {
        self.span
    }
    fn span_mut(&mut self) -> &mut Span {
        &mut self.span
    }
}

/// 시작하는 차례로 놓고 `reach`를 채운다
pub(crate) fn line_up<T: Spanned>(mut all: Vec<T>) -> Box<[T]> {
    all.sort_by_key(|c| c.span().start);
    let mut reach = 0;
    for c in &mut all {
        reach = reach.max(c.span().end);
        c.span_mut().reach = reach;
    }
    all.into()
}

/// `[from, to)`와 겹치는 것
pub(crate) fn overlapping<T: Spanned>(all: &[T], from: u64, to: u64) -> impl Iterator<Item = &T> {
    let last = all.partition_point(|c| c.span().start < to);
    let near = all[..last]
        .iter()
        .rev()
        .take_while(move |c| c.span().reach > from);
    near.filter(move |c| c.span().end > from)
}

/// 무엇을 트는가
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum PlayMode {
    /// 플레이리스트
    #[default]
    Song,
    /// 패턴 하나를 되풀이한다
    Pattern(PatternId),
}

/// 구간에서 시작하는 노트 하나
pub(crate) struct Start {
    /// 몇 번째 채널인가
    pub channel: u32,
    /// 곡의 자리. 샘플이다
    pub at: u64,
    pub end: u64,
    pub key: u8,
    pub vel: f32,
    pub from: SongNote,
}

/// 패턴이 놓인 자리. 패턴만 틀 때는 0에서 시작해 끝이 없다
struct Placed {
    clip: Option<ClipId>,
    at: u64,
    from: u64,
    len: u64,
}

impl Snapshot {
    /// 마지막 클립이 끝나는 자리
    pub fn end(&self) -> u64 {
        let clips = self.clips.last().map_or(0, |c| c.span.reach);
        clips.max(self.sounds.last().map_or(0, |c| c.span.reach))
    }

    pub fn channel(&self, id: ChannelId) -> Option<usize> {
        self.channels.binary_search_by_key(&id, |c| c.id).ok()
    }

    pub fn pattern(&self, id: PatternId) -> Option<&PatternPlan> {
        let n = self.patterns.binary_search_by_key(&id, |p| p.id).ok()?;
        self.patterns.get(n)
    }

    /// `[from, to)` 샘플에서 시작하는 노트를 모두 알린다. `least`보다 앞선 틱의 것은 이미 울렸다
    pub fn starts(
        &self,
        mode: PlayMode,
        (from, to): (u64, u64),
        least: u64,
        mut found: impl FnMut(Start),
    ) {
        let window = (
            self.clock.first_tick(from).max(least),
            self.clock.first_tick(to),
        );
        match mode {
            PlayMode::Pattern(id) => {
                if let Some(pattern) = self.pattern(id) {
                    self.starts_in(pattern, &Placed::alone(), window, &mut found);
                }
            }
            PlayMode::Song => {
                for c in overlapping(&self.clips, from, to) {
                    let Some(pattern) = self.patterns.get(c.pattern as usize) else {
                        continue;
                    };
                    self.starts_in(pattern, &Placed::from(c), window, &mut found);
                }
            }
        }
    }

    fn starts_in(
        &self,
        pattern: &PatternPlan,
        placed: &Placed,
        (from, to): (u64, u64),
        found: &mut impl FnMut(Start),
    ) {
        // 되풀이를 펼쳐 이어 놓은 패턴 안의 틱으로 바꾼다
        let inside = |t: u64| t.clamp(placed.at, placed.at + placed.len) - placed.at + placed.from;
        let (from, to) = (inside(from), inside(to));
        if from >= to {
            return;
        }
        let latest = self.latest(pattern);
        for round in from / pattern.len..=(to - 1) / pattern.len {
            let base = round * pattern.len;
            let (from, to) = (from.saturating_sub(base), (to - base).min(pattern.len));
            if from > latest {
                continue;
            }
            for part in &pattern.parts {
                let first = part.swing.first(from);
                // 끝에 몰린 노트는 마지막 샘플에서 함께 울린다
                let last = if to > latest {
                    pattern.len
                } else {
                    part.swing.first(to)
                };
                let notes = part.notes.starting(Ticks(first));
                for note in notes.take_while(|n| n.at.0 < last) {
                    if let Some(start) = self.place(part, placed, pattern, round, note) {
                        found(start);
                    }
                }
            }
        }
    }

    /// 패턴에서 노트가 울릴 수 있는 마지막 틱. 스윙이 더 뒤로 미는 노트도 여기서 울린다.
    /// 이보다 뒤는 패턴이 끝나는 샘플과 겹쳐서, 되풀이하면 사라진다
    fn latest(&self, pattern: &PatternPlan) -> u64 {
        pattern.len.saturating_sub(self.clock.ticks_in_sample())
    }

    /// 노트 하나가 곡의 어디에서 울리고 끝나는가
    fn place(
        &self,
        part: &PartPlan,
        placed: &Placed,
        pattern: &PatternPlan,
        round: u64,
        note: &Note,
    ) -> Option<Start> {
        if note.muted || note.at.0 >= pattern.len {
            return None; // 줄여서 가려진 노트다
        }
        let base = round * pattern.len;
        let begins = base + part.swing.play(note.at.0).min(self.latest(pattern));
        // 클립의 끝에서 노트도 끝난다
        let limit = placed.from + placed.len;
        let ends = base + part.swing.play(note.at.0 + note.len.0);
        let ends = ends.clamp(begins, limit.max(begins));
        if begins < placed.from || begins >= limit {
            return None;
        }
        let song = |t: u64| t - placed.from + placed.at;
        let start = song(begins);
        let at = self.clock.sample_at(start);
        Some(Start {
            channel: part.channel,
            at,
            // 아무리 짧아도 켜고 끄는 것 사이에 한 샘플은 있다
            end: self.clock.sample_at(song(ends)).max(at + 1),
            key: note.key,
            vel: note.vel,
            from: SongNote {
                clip: placed.clip,
                pattern: pattern.id,
                round,
                note: note.place(),
                start,
            },
        })
    }

    /// 편집한 뒤에도 그 노트가 그 자리에 있으면, 끝나는 샘플
    pub fn end_of(&self, channel: usize, n: &SongNote) -> Option<u64> {
        let (placed, pattern) = match n.clip {
            Some(id) => {
                let found = self.clip_index.binary_search_by_key(&id, |c| c.0).ok()?;
                let clip = self.clips.get(self.clip_index[found].1 as usize)?;
                (
                    Placed::from(clip),
                    self.patterns.get(clip.pattern as usize)?,
                )
            }
            None => (Placed::alone(), self.pattern(n.pattern)?),
        };
        if pattern.id != n.pattern {
            return None;
        }
        let parts = &pattern.parts;
        let part = parts.binary_search_by_key(&(channel as u32), |p| p.channel);
        let part = &parts[part.ok()?];
        let start = self.place(part, &placed, pattern, n.round, part.notes.get(n.note)?)?;
        (start.from.start == n.start).then_some(start.end)
    }
}

impl Placed {
    fn alone() -> Self {
        Self {
            clip: None,
            at: 0,
            from: 0,
            len: u64::MAX / 4,
        }
    }
}

impl From<&PatternClipPlan> for Placed {
    fn from(c: &PatternClipPlan) -> Self {
        Self {
            clip: Some(c.id),
            at: c.at,
            from: c.from,
            len: c.len,
        }
    }
}
