/// 노트가 어디서 왔나
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Pattern,
    /// 몇 번째 미디 입력인지
    Live(u8),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// 이 엔진에서 하나뿐인 번호. 늦게 켠 것이 크다
    pub id: u32,
    pub source: Source,
    pub channel: u8,
    pub key: u8,
    /// 끝나는 장치 시각. 라이브는 손을 뗄 때까지 모른다
    pub end: Option<u64>,
}

pub const MAX: usize = 256;

/// 지금 울리는 노트. 켠 것 하나마다 끄는 것이 하나 있게 한다
pub struct ActiveNotes {
    slots: Box<[Option<Note>]>,
    len: usize,
    next: u32,
}

impl Default for ActiveNotes {
    fn default() -> Self {
        Self {
            slots: vec![None; MAX].into(),
            len: 0,
            next: 0,
        }
    }
}

impl ActiveNotes {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn count(&self, want: impl Fn(&Note) -> bool) -> usize {
        self.slots.iter().flatten().filter(|n| want(n)).count()
    }

    /// 새 노트를 적는다. 자리가 없으면 가장 오래된 것을 빼서 함께 돌려준다
    pub fn start(
        &mut self,
        source: Source,
        channel: u8,
        key: u8,
        end: Option<u64>,
    ) -> (Note, Option<Note>) {
        let note = Note {
            id: self.next,
            source,
            channel,
            key,
            end,
        };
        self.next = self.next.wrapping_add(1);
        let lost = if self.len == MAX {
            self.take_first(|_| true)
        } else {
            None
        };
        if let Some(slot) = self.slots.iter_mut().find(|s| s.is_none()) {
            *slot = Some(note);
            self.len += 1;
        }
        (note, lost)
    }

    /// 조건에 맞는 것 가운데 가장 먼저 켠 것을 뺀다
    pub fn take_first(&mut self, want: impl Fn(&Note) -> bool) -> Option<Note> {
        let now = self.next;
        let slot = self
            .slots
            .iter_mut()
            .filter(|s| s.as_ref().is_some_and(&want))
            .max_by_key(|s| s.as_ref().map_or(0, |n| now.wrapping_sub(n.id)))?;
        self.len -= 1;
        slot.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_key_twice_is_two_notes() {
        let mut notes = ActiveNotes::default();
        let live = Source::Live(0);
        let (a, _) = notes.start(live, 0, 60, None);
        let (b, _) = notes.start(live, 0, 60, None);
        let key = |n: &Note| n.key == 60;
        assert_eq!(notes.take_first(key), Some(a));
        assert_eq!(notes.take_first(key), Some(b));
        assert_eq!(notes.take_first(key), None);
        assert_eq!(notes.len(), 0);
    }

    #[test]
    fn full_table_gives_back_the_oldest() {
        let mut notes = ActiveNotes::default();
        let (first, _) = notes.start(Source::Pattern, 0, 1, Some(5));
        for _ in 1..MAX {
            assert_eq!(notes.start(Source::Pattern, 0, 2, Some(5)).1, None);
        }
        let (_, lost) = notes.start(Source::Pattern, 0, 3, Some(5));
        assert_eq!(lost, Some(first));
        assert_eq!(notes.len(), MAX);
    }
}
