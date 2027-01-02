use crate::{
    ChannelSet, ClipSet, Command, Fault, InsertSet, LaneSet, NewNote, NewSource, PatternSet, Ref,
    TempId,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tunedora_base::{Tempo, Ticks};
use tunedora_model::edit::Draft;
use tunedora_model::limits::{self, OutOfRange};
use tunedora_model::{
    AssetId, AudioClip, Channel, ChannelId, Clip, ClipId, ClipSource, Id, Insert, InsertId, Lane,
    LaneId, Note, NoteId, NoteRef, Pattern, PatternClip, PatternId, Project, Source,
};

/// 묶음 하나를 적용하는 동안의 상태
pub(crate) struct Apply {
    pub draft: Draft,
    /// 임시 이름이 가리키는 실제 번호와 그 종류
    pub made: HashMap<TempId, (&'static str, u64)>,
    /// 새로 넣은 노트의 번호. 넣은 차례대로다
    pub notes: Vec<NoteId>,
}

type Result<T = ()> = std::result::Result<T, Fault>;

impl Apply {
    pub fn new(project: &Project) -> Self {
        Self {
            draft: Draft::new(project),
            made: HashMap::new(),
            notes: Vec::new(),
        }
    }

    pub fn run(&mut self, command: Command) -> Result {
        match command {
            Command::AddAsset { temp, asset } => {
                limits::asset(&asset)?;
                let assets = self.draft.project().assets();
                // 같은 소리를 다시 넣으면 있던 것을 쓴다
                let same = assets.iter().find(|(_, a)| a.hash == asset.hash);
                if let Some((id, _)) = same.map(|(id, a)| (*id, a)) {
                    self.name(temp, id)?;
                } else {
                    let id: AssetId = self.make(temp)?;
                    self.draft.assets().set(id, asset);
                }
            }

            Command::AddChannel { temp, name, at } => {
                let name = checked_name(name)?;
                let out = Some(self.draft.project().master());
                let id: ChannelId = self.make(temp)?;
                let channel = Channel {
                    name,
                    out,
                    ..Channel::default()
                };
                self.draft.channels().insert(id, channel, at);
            }
            Command::SetChannel { id, set } => self.set_channel(id, set)?,
            Command::MoveChannel { id, at } => {
                let id = self.channel(id)?;
                self.draft.channels().place(id, at);
            }
            Command::RemoveChannel { id } => {
                let id = self.channel(id)?;
                self.draft.channels().remove(id);
                let plays = |p: &Pattern| p.parts.contains(id);
                let playing: Vec<PatternId> = (self.draft.project().patterns().iter())
                    .filter(|(_, p)| plays(p))
                    .map(|(k, _)| k)
                    .collect();
                for p in playing {
                    self.draft
                        .patterns()
                        .change(p, |p| drop(p.parts.remove(id)));
                }
                self.draft
                    .clips()
                    .retain(|_, c| !matches!(&c.source, ClipSource::Audio(a) if a.channel == id));
            }

            Command::AddPattern {
                temp,
                name,
                len,
                at,
            } => {
                let pattern = Pattern {
                    name: checked_name(name)?,
                    color: None,
                    len: checked(len, limits::pattern_length)?,
                    parts: Default::default(),
                    extra: Default::default(),
                };
                let id: PatternId = self.make(temp)?;
                self.draft.patterns().insert(id, pattern, at);
            }
            Command::CopyPattern { temp, id, name } => {
                let (from, name) = (self.pattern(id)?, checked_name(name)?);
                let patterns = self.draft.project().patterns();
                let Some(pattern) = patterns.get(from).cloned() else {
                    return Ok(());
                };
                let at = patterns.order().iter().position(|k| *k == from);
                let id: PatternId = self.make(temp)?;
                let pattern = Pattern { name, ..pattern };
                let next = at.map(|n| n + 1);
                self.draft.patterns().insert(id, pattern, next);
            }
            Command::SetPattern { id, set } => {
                let id = self.pattern(id)?;
                match set {
                    PatternSet::Name(name) => {
                        let name = checked_name(name)?;
                        self.draft.patterns().change(id, |p| p.name = name);
                    }
                    PatternSet::Color(color) => {
                        self.draft.patterns().change(id, |p| p.color = color);
                    }
                    PatternSet::Len(len) => {
                        let len = checked(len, limits::pattern_length)?;
                        self.draft.patterns().change(id, |p| p.len = len);
                    }
                }
            }
            Command::MovePattern { id, at } => {
                let id = self.pattern(id)?;
                self.draft.patterns().place(id, at);
            }
            Command::RemovePattern { id } => {
                let id = self.pattern(id)?;
                self.draft.patterns().remove(id);
                self.draft
                    .clips()
                    .retain(|_, c| !matches!(&c.source, ClipSource::Pattern(p) if p.pattern == id));
            }
            Command::EditNotes {
                pattern,
                channel,
                remove,
                add,
            } => self.edit_notes(pattern, channel, &remove, &add)?,

            Command::AddLane { temp, name, at } => {
                let lane = Lane {
                    name: checked_name(name)?,
                    color: None,
                    muted: false,
                    extra: Default::default(),
                };
                let id: LaneId = self.make(temp)?;
                self.draft.lanes().insert(id, lane, at);
            }
            Command::SetLane { id, set } => {
                let id = self.lane(id)?;
                match set {
                    LaneSet::Name(name) => {
                        let name = checked_name(name)?;
                        self.draft.lanes().change(id, |l| l.name = name);
                    }
                    LaneSet::Color(color) => {
                        self.draft.lanes().change(id, |l| l.color = color);
                    }
                    LaneSet::Muted(muted) => {
                        self.draft.lanes().change(id, |l| l.muted = muted);
                    }
                }
            }
            Command::MoveLane { id, at } => {
                let id = self.lane(id)?;
                self.draft.lanes().place(id, at);
            }
            Command::RemoveLane { id } => {
                let id = self.lane(id)?;
                self.draft.lanes().remove(id);
                self.draft.clips().retain(|_, c| c.lane != id);
            }

            Command::AddClip {
                temp,
                lane,
                at,
                source,
            } => {
                let clip = Clip {
                    lane: self.lane(lane)?,
                    at: moment("clip position", at)?,
                    muted: false,
                    source: self.source(source)?,
                    extra: Default::default(),
                };
                let id: ClipId = self.make(temp)?;
                self.draft.clips().set(id, clip);
            }
            Command::SetClip { id, set } => self.set_clip(id, set)?,
            Command::RemoveClip { id } => {
                let id = self.clip(id)?;
                self.draft.clips().remove(id);
            }

            Command::AddInsert { temp, name, at } => {
                let name = checked_name(name)?;
                let out = Some(self.draft.project().master());
                let id: InsertId = self.make(temp)?;
                let insert = Insert {
                    name,
                    out,
                    ..Insert::default()
                };
                self.draft.inserts().insert(id, insert, at);
            }
            Command::SetInsert { id, set } => self.set_insert(id, set)?,
            Command::MoveInsert { id, at } => {
                let id = self.insert(id)?;
                self.draft.inserts().place(id, at);
            }
            Command::RemoveInsert { id } => self.remove_insert(id)?,

            Command::SetTempo(bpm) => {
                let tempo = Tempo::from_bpm(bpm).ok_or(Fault::OutOfRange {
                    what: "tempo",
                    min: 10.0,
                    max: 999.0,
                    got: bpm,
                })?;
                self.draft.set_tempo(tempo);
            }
            Command::SetSwing(swing) => {
                self.draft.set_swing(checked(swing, limits::swing)?);
            }
            Command::SetSignature(s) => {
                limits::signature(s)?;
                self.draft.set_signature(s);
            }
        }
        Ok(())
    }

    fn set_channel(&mut self, id: Ref<ChannelId>, set: ChannelSet) -> Result {
        let id = self.channel(id)?;
        let edit: Box<dyn FnOnce(&mut Channel)> = match set {
            ChannelSet::Name(name) => {
                let name = checked_name(name)?;
                Box::new(move |c| c.name = name)
            }
            ChannelSet::Color(color) => Box::new(move |c| c.color = color),
            ChannelSet::Sample(asset) => {
                let asset = self.find(asset, |p, k| p.assets().contains(k))?;
                Box::new(move |c| match &mut c.source {
                    Source::Sample(s) => s.asset = asset,
                    other => *other = Source::sample(asset),
                })
            }
            ChannelSet::Out(out) => {
                let out = out.map(|o| self.insert(o)).transpose()?;
                Box::new(move |c| c.out = out)
            }
            ChannelSet::Gain(gain) => {
                let gain = checked(gain, limits::gain)?;
                Box::new(move |c| c.gain = gain)
            }
            ChannelSet::Pan(pan) => {
                let pan = checked(pan, limits::pan)?;
                Box::new(move |c| c.pan = pan)
            }
            ChannelSet::Muted(muted) => Box::new(move |c| c.muted = muted),
            ChannelSet::Swing(swing) => {
                let swing = checked(swing, limits::swing_mix)?;
                Box::new(move |c| c.swing = swing)
            }
            ChannelSet::Param { id: param, value } => {
                let value = checked(value, limits::param)?;
                let now = self.draft.project().channels().get(id).map(|c| &c.source);
                let Some(Source::Sample(s)) = now else {
                    return Err(Fault::NoSample);
                };
                let new = usize::from(s.params.get(param).is_none());
                limits::param_count(s.params.iter().len() + new)?;
                Box::new(move |c| {
                    if let Source::Sample(s) = &mut c.source {
                        s.params.set(param, value);
                    }
                })
            }
        };
        self.draft.channels().change(id, edit);
        Ok(())
    }

    fn edit_notes(
        &mut self,
        pattern: Ref<PatternId>,
        channel: Ref<ChannelId>,
        remove: &[NoteRef],
        add: &[NewNote],
    ) -> Result {
        let (pattern, channel) = (self.pattern(pattern)?, self.channel(channel)?);
        let mut free: HashSet<NoteId> = HashSet::with_capacity(remove.len());
        for r in remove {
            if !free.insert(r.id) {
                return Err(Fault::UnknownNote(*r)); // 두 번 뺄 수는 없다
            }
        }
        let mut notes = Vec::with_capacity(add.len());
        for n in add {
            let id = match n.id {
                Some(id) if free.remove(&id) => id,
                Some(id) => return Err(Fault::NoteIdInUse(id.get())),
                None => {
                    let id = self.draft.new_id()?;
                    self.notes.push(id);
                    id
                }
            };
            limits::key(n.key)?;
            notes.push(Note {
                id,
                at: moment("note position", n.at)?,
                len: length("note length", n.len)?,
                key: n.key,
                vel: checked(n.vel, limits::velocity)?,
                muted: n.muted,
            });
        }
        let mut result = Ok(());
        self.draft.patterns().change(pattern, |p| {
            let mut part = p.parts.get(channel).cloned().unwrap_or_default();
            result = part.edit(remove, &notes);
            if part.notes().is_empty() && part.extra.is_empty() {
                p.parts.remove(channel);
            } else {
                p.parts.set(channel, part);
            }
        });
        result.map_err(Fault::UnknownNote)
    }

    fn source(&self, source: NewSource) -> Result<ClipSource> {
        Ok(match source {
            NewSource::Pattern { pattern, from, len } => ClipSource::Pattern(PatternClip {
                pattern: self.pattern(pattern)?,
                from: moment("clip start", from)?,
                len: length("clip length", len)?,
                extra: Default::default(),
            }),
            NewSource::Audio {
                channel,
                from,
                to,
                gain,
            } => {
                let channel = self.channel(channel)?;
                let found = self.draft.project().channels().get(channel);
                if !found.is_some_and(|c| matches!(c.source, Source::Sample(_))) {
                    return Err(Fault::NoSample);
                }
                limits::cut(from, to)?;
                ClipSource::Audio(AudioClip {
                    channel,
                    from,
                    to,
                    gain: checked(gain, limits::gain)?,
                    extra: Default::default(),
                })
            }
        })
    }

    fn set_clip(&mut self, id: Ref<ClipId>, set: ClipSet) -> Result {
        let id = self.clip(id)?;
        let Some(mut clip) = self.draft.project().clips().get(id).cloned() else {
            return Ok(());
        };
        match (set, &mut clip.source) {
            (ClipSet::Lane(lane), _) => clip.lane = self.lane(lane)?,
            (ClipSet::At(at), _) => clip.at = moment("clip position", at)?,
            (ClipSet::Muted(muted), _) => clip.muted = muted,
            (ClipSet::Span { from, len }, ClipSource::Pattern(p)) => {
                p.from = moment("clip start", from)?;
                p.len = length("clip length", len)?;
            }
            (ClipSet::Trim { from, to }, ClipSource::Audio(a)) => {
                limits::cut(from, to)?;
                (a.from, a.to) = (from, to);
            }
            (ClipSet::Gain(gain), ClipSource::Audio(a)) => a.gain = checked(gain, limits::gain)?,
            _ => return Err(Fault::WrongClip),
        }
        self.draft.clips().set(id, clip);
        Ok(())
    }

    fn set_insert(&mut self, id: Ref<InsertId>, set: InsertSet) -> Result {
        let id = self.insert(id)?;
        let edit: Box<dyn FnOnce(&mut Insert)> = match set {
            InsertSet::Name(name) => {
                let name = checked_name(name)?;
                Box::new(move |i| i.name = name)
            }
            InsertSet::Color(color) => Box::new(move |i| i.color = color),
            InsertSet::Out(out) => {
                let out = out.map(|o| self.insert(o)).transpose()?;
                let project = self.draft.project();
                if id == project.master() {
                    return Err(Fault::Master);
                }
                if let Some(next) = out {
                    let mut path = vec![id];
                    path.extend(project.route(next).take_while(|i| *i != id));
                    if project.route(next).any(|i| i == id) {
                        path.push(id);
                        return Err(Fault::WouldCycle { path });
                    }
                }
                Box::new(move |i| i.out = out)
            }
            InsertSet::Gain(gain) => {
                let gain = checked(gain, limits::gain)?;
                Box::new(move |i| i.gain = gain)
            }
            InsertSet::Pan(pan) => {
                let pan = checked(pan, limits::pan)?;
                Box::new(move |i| i.pan = pan)
            }
            InsertSet::Muted(muted) => Box::new(move |i| i.muted = muted),
        };
        self.draft.inserts().change(id, edit);
        Ok(())
    }

    fn remove_insert(&mut self, id: Ref<InsertId>) -> Result {
        let id = self.insert(id)?;
        let project = self.draft.project();
        if id == project.master() {
            return Err(Fault::Master);
        }
        let inserts: Vec<InsertId> = (project.inserts().iter())
            .filter(|(_, i)| i.out == Some(id))
            .map(|(k, _)| k)
            .collect();
        let channels: Vec<ChannelId> = (project.channels().iter())
            .filter(|(_, c)| c.out == Some(id))
            .map(|(k, _)| k)
            .collect();
        let next = self.draft.inserts().remove(id).and_then(|i| i.out);
        for k in inserts {
            self.draft.inserts().change(k, |i| i.out = next);
        }
        for k in channels {
            self.draft.channels().change(k, |c| c.out = next);
        }
        Ok(())
    }

    /// 새 번호를 하나 만들어 임시 이름에 묶는다
    fn make<K: Id>(&mut self, temp: TempId) -> Result<K> {
        let id: K = self.draft.new_id()?;
        self.name(temp, id)?;
        Ok(id)
    }

    fn name<K: Id>(&mut self, temp: TempId, id: K) -> Result {
        match self.made.insert(temp, (K::KIND, id.get())) {
            None => Ok(()),
            Some(_) => Err(Fault::TempUsedTwice(temp)),
        }
    }

    fn find<K: Id>(&self, r: Ref<K>, there: impl Fn(&Project, K) -> bool) -> Result<K> {
        let id = match r {
            Ref::Id(id) => id,
            Ref::New(temp) => match self.made.get(&temp) {
                Some((kind, id)) if *kind == K::KIND => K::new(*id),
                _ => {
                    return Err(Fault::UnknownTemp {
                        kind: K::KIND,
                        temp,
                    });
                }
            },
        };
        if there(self.draft.project(), id) {
            return Ok(id);
        }
        Err(Fault::UnknownId {
            kind: K::KIND,
            id: id.get(),
        })
    }

    fn channel(&self, r: Ref<ChannelId>) -> Result<ChannelId> {
        self.find(r, |p, k| p.channels().contains(k))
    }

    fn pattern(&self, r: Ref<PatternId>) -> Result<PatternId> {
        self.find(r, |p, k| p.patterns().contains(k))
    }

    fn lane(&self, r: Ref<LaneId>) -> Result<LaneId> {
        self.find(r, |p, k| p.lanes().contains(k))
    }

    fn clip(&self, r: Ref<ClipId>) -> Result<ClipId> {
        self.find(r, |p, k| p.clips().contains(k))
    }

    fn insert(&self, r: Ref<InsertId>) -> Result<InsertId> {
        self.find(r, |p, k| p.inserts().contains(k))
    }
}

/// 통과하면 그 값을 돌려준다
fn checked<T: Copy>(value: T, limit: fn(T) -> std::result::Result<(), OutOfRange>) -> Result<T> {
    limit(value)?;
    Ok(value)
}

fn moment(what: &'static str, t: Ticks) -> Result<Ticks> {
    limits::moment(what, t)?;
    Ok(t)
}

fn length(what: &'static str, t: Ticks) -> Result<Ticks> {
    limits::length(what, t)?;
    Ok(t)
}

fn checked_name(name: String) -> Result<Arc<str>> {
    limits::name(&name)?;
    Ok(name.into())
}
