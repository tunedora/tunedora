use crate::file::{Broken, twice};
use crate::limits::{self, OutOfRange};
use crate::{ClipSource, Id, InsertId, Ordered, Project, Source};
use std::collections::HashSet;

impl From<OutOfRange> for Broken {
    fn from(o: OutOfRange) -> Self {
        Self::OutOfRange(o)
    }
}

fn missing<K: Id>(id: K) -> Broken {
    Broken::Missing {
        kind: K::KIND,
        id: id.get(),
    }
}

fn there<K: Id, V>(of: &Ordered<K, V>, id: K) -> Result<(), Broken> {
    of.contains(id).then_some(()).ok_or_else(|| missing(id))
}

impl Project {
    /// 말이 되는 곡인지 본다. 명령으로 만든 곡은 늘 통과한다. 파일에서 읽은 것에 쓴다
    pub fn check(&self) -> Result<(), Broken> {
        limits::signature(self.signature)?;
        limits::swing(self.swing)?;
        for (_, a) in self.assets.iter() {
            limits::asset(a)?;
        }
        self.check_inserts()?;
        for (_, c) in self.channels.iter() {
            limits::name(&c.name)?;
            limits::swing_mix(c.swing)?;
            limits::gain(c.gain)?;
            limits::pan(c.pan)?;
            c.out.map_or(Ok(()), |out| there(&self.inserts, out))?;
            if let Source::Sample(s) = &c.source {
                if !self.assets.contains(s.asset) {
                    return Err(missing(s.asset));
                }
                limits::param_count(s.params.iter().len())?;
                s.params.iter().try_for_each(|(_, v)| limits::param(v))?;
            }
        }
        let mut seen = HashSet::new();
        for (_, p) in self.patterns.iter() {
            limits::name(&p.name)?;
            limits::pattern_length(p.len)?;
            for (channel, part) in p.parts.iter() {
                there(&self.channels, *channel)?;
                seen.clear();
                for n in part.notes().iter() {
                    limits::moment("note position", n.at)?;
                    limits::length("note length", n.len)?;
                    limits::key(n.key)?;
                    limits::velocity(n.vel)?;
                    if !seen.insert(n.id) {
                        return Err(twice(n.id));
                    }
                }
            }
        }
        for (_, l) in self.lanes.iter() {
            limits::name(&l.name)?;
        }
        for (_, c) in self.clips.iter() {
            there(&self.lanes, c.lane)?;
            limits::moment("clip position", c.at)?;
            match &c.source {
                ClipSource::Pattern(p) => {
                    there(&self.patterns, p.pattern)?;
                    limits::moment("clip start", p.from)?;
                    limits::length("clip length", p.len)?;
                }
                ClipSource::Audio(a) => {
                    there(&self.channels, a.channel)?;
                    limits::cut(a.from, a.to)?;
                    limits::gain(a.gain)?;
                }
                ClipSource::Unknown(_) => {}
            }
        }
        Ok(())
    }

    fn check_inserts(&self) -> Result<(), Broken> {
        there(&self.inserts, self.master)?;
        for (id, i) in self.inserts.iter() {
            limits::name(&i.name)?;
            limits::gain(i.gain)?;
            limits::pan(i.pan)?;
            i.out.map_or(Ok(()), |out| there(&self.inserts, out))?;
            if id == self.master && i.out.is_some() {
                return Err(Broken::Master);
            }
        }
        // 마지막까지 갈 수 있다고 본 것은 다시 걷지 않는다
        let mut ends: HashSet<InsertId> = HashSet::new();
        for (id, _) in self.inserts.iter() {
            let mut path = HashSet::new();
            let mut at = Some(id);
            while let Some(i) = at.filter(|i| !ends.contains(i)) {
                if !path.insert(i) {
                    return Err(Broken::Cycle(i));
                }
                at = self.inserts.get(i).and_then(|i| i.out);
            }
            ends.extend(path);
        }
        Ok(())
    }
}
