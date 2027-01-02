use tunedora_model::{ClipId, NoteRef, PatternId};

/// 노트가 어디서 왔나
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Song(SongNote),
    Live {
        /// 몇 번째 미디 입력인지
        input: u8,
        channel: u8,
    },
}

/// 곡의 어느 노트인가. 편집한 뒤에 같은 노트를 다시 찾는 데 쓴다
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SongNote {
    /// 없으면 패턴만 틀고 있다
    pub clip: Option<ClipId>,
    pub pattern: PatternId,
    /// 몇 번째 되풀이인가
    pub round: u64,
    pub note: NoteRef,
    /// 울리기 시작한 틱. 곡의 처음부터 센다
    pub start: u64,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// 늦게 켠 것이 크다. 악기에도 이 번호로 알린다
    pub id: u32,
    pub origin: Origin,
    pub key: u8,
    /// 켠 장치 시각
    pub began: u64,
    /// 끝나는 장치 시각. 라이브는 손을 뗄 때까지 모른다
    pub end: Option<u64>,
}

impl Note {
    pub fn is_song(&self) -> bool {
        matches!(self.origin, Origin::Song(_))
    }
}

pub const MAX: usize = 256;

/// 악기 하나에서 지금 울리는 노트. 켠 것 하나마다 끄는 것이 하나 있게 한다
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

    /// 새 노트를 적는다. 자리가 없으면 가장 오래된 것을 빼서 함께 돌려준다
    pub fn start(
        &mut self,
        origin: Origin,
        key: u8,
        began: u64,
        end: Option<u64>,
    ) -> (Note, Option<Note>) {
        let note = Note {
            id: self.next,
            origin,
            key,
            began,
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
        if self.len == 0 {
            return None;
        }
        let now = self.next;
        let slot = self
            .slots
            .iter_mut()
            .filter(|s| s.as_ref().is_some_and(&want))
            .max_by_key(|s| s.as_ref().map_or(0, |n| now.wrapping_sub(n.id)))?;
        self.len -= 1;
        slot.take()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Note> {
        self.slots.iter().flatten().take(self.len)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Note> {
        self.slots.iter_mut().flatten().take(self.len)
    }

    pub fn clear(&mut self) {
        self.slots.fill(None);
        self.len = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIVE: Origin = Origin::Live {
        input: 0,
        channel: 0,
    };

    #[test]
    fn same_key_twice_is_two_notes() {
        let mut notes = ActiveNotes::default();
        let (a, _) = notes.start(LIVE, 60, 0, None);
        let (b, _) = notes.start(LIVE, 60, 0, None);
        let key = |n: &Note| n.key == 60;
        assert_eq!(notes.take_first(key), Some(a));
        assert_eq!(notes.take_first(key), Some(b));
        assert_eq!(notes.take_first(key), None);
        assert_eq!(notes.len(), 0);
    }

    #[test]
    fn full_table_gives_back_the_oldest() {
        let mut notes = ActiveNotes::default();
        let (first, _) = notes.start(LIVE, 1, 0, Some(5));
        for _ in 1..MAX {
            assert_eq!(notes.start(LIVE, 2, 0, Some(5)).1, None);
        }
        let (_, lost) = notes.start(LIVE, 3, 0, Some(5));
        assert_eq!(lost, Some(first));
        assert_eq!((notes.len(), notes.iter().count()), (MAX, MAX));
        notes.clear();
        assert_eq!((notes.len(), notes.iter().count()), (0, 0));
    }
}
