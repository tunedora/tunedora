use crate::NoteId;
use crate::table::{Cost, differing};
use std::sync::Arc;
use tunedora_base::Ticks;

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Note {
    pub id: NoteId,
    /// 패턴의 처음부터
    pub at: Ticks,
    pub len: Ticks,
    /// 미디의 음 번호
    pub key: u8,
    /// 세기. 0~1
    pub vel: f32,
    /// 지우지 않고 쉬게 한다
    pub muted: bool,
}

/// 노트를 바로 찾는 데 필요한 것
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NoteRef {
    pub at: Ticks,
    pub id: NoteId,
}

impl Note {
    pub fn place(&self) -> NoteRef {
        NoteRef {
            at: self.at,
            id: self.id,
        }
    }
}

/// 덩어리 하나에 담는 노트 수
const CHUNK: usize = 512;

/// 시작하는 차례로 담은 노트. 하나를 고치면 덩어리 하나만 새로 만든다
#[derive(Clone, Debug)]
pub struct NoteList {
    chunks: Arc<[Chunk]>,
}

type Chunk = Arc<[Note]>;

impl Default for NoteList {
    fn default() -> Self {
        Self {
            chunks: Arc::new([]),
        }
    }
}

impl PartialEq for NoteList {
    fn eq(&self, other: &Self) -> bool {
        let (a, b) = differing(&self.chunks, &other.chunks);
        (a.iter().flat_map(|c| c.iter())).eq(b.iter().flat_map(|c| c.iter()))
    }
}

impl NoteList {
    pub fn iter(&self) -> impl Iterator<Item = &Note> {
        self.chunks.iter().flat_map(|c| c.iter())
    }

    /// `from`이거나 그 뒤에 시작하는 노트를 차례대로. 앞쪽은 들여다보지 않는다
    pub fn starting(&self, from: Ticks) -> impl Iterator<Item = &Note> {
        let first = (self.chunks).partition_point(|c| c.last().is_some_and(|n| n.at < from));
        let rest = self.chunks.iter().skip(first).flat_map(|c| c.iter());
        rest.skip_while(move |n| n.at < from)
    }

    pub fn len(&self) -> usize {
        self.chunks.iter().map(|c| c.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// `place`가 있거나 들어갈 덩어리
    fn chunk_of(&self, place: NoteRef) -> usize {
        let after = |c: &Chunk| c.last().is_some_and(|n| n.place() < place);
        let n = self.chunks.partition_point(after);
        n.min(self.chunks.len().saturating_sub(1))
    }

    pub fn get(&self, place: NoteRef) -> Option<&Note> {
        let chunk = self.chunks.get(self.chunk_of(place))?;
        let n = chunk.binary_search_by_key(&place, Note::place).ok()?;
        Some(&chunk[n])
    }

    /// 한꺼번에 빼고 넣는다. 덩어리마다 한 번씩만 새로 만든다.
    ///
    /// 뺄 것 가운데 없는 것이 있으면 아무것도 하지 않고 그것을 돌려준다. `add`의 번호가 이미 있는지는
    /// 부르는 쪽이 본다.
    pub fn edit(&mut self, remove: &[NoteRef], add: &[Note]) -> Result<(), NoteRef> {
        if let Some(missing) = remove.iter().find(|r| self.get(**r).is_none()) {
            return Err(*missing);
        }
        let (mut remove, mut add) = (remove.to_vec(), add.to_vec());
        remove.sort_unstable();
        add.sort_unstable_by_key(Note::place);
        let (mut remove, mut add) = (remove.as_slice(), add.as_slice());

        let mut chunks: Vec<Chunk> = Vec::with_capacity(self.chunks.len() + 1);
        for (n, chunk) in self.chunks.iter().enumerate() {
            let last = chunk.last().map(Note::place);
            let out = take_while(&mut remove, |r| Some(*r) <= last);
            // 마지막 덩어리는 그 뒤의 것도 받는다
            let end = n + 1 == self.chunks.len();
            let new = take_while(&mut add, |a| end || Some(a.place()) <= last);
            if out.is_empty() && new.is_empty() {
                chunks.push(Arc::clone(chunk));
                continue;
            }
            let kept = chunk
                .iter()
                .filter(|n| out.binary_search(&n.place()).is_err());
            let mut notes: Vec<Note> = kept.chain(new).copied().collect();
            notes.sort_by_key(Note::place);
            add_chunks(&mut chunks, notes);
        }
        add_chunks(&mut chunks, add.to_vec()); // 비어 있던 목록
        self.chunks = chunks.into();
        Ok(())
    }
}

/// 앞에서부터 조건에 맞는 만큼 떼어 낸다
fn take_while<'a, T>(from: &mut &'a [T], fits: impl Fn(&T) -> bool) -> &'a [T] {
    let (head, tail) = from.split_at(from.partition_point(fits));
    *from = tail;
    head
}

/// 새로 만든 덩어리를 붙인다. 앞 덩어리와 합쳐도 작으면 합치고, 넘치면 고르게 나눈다
fn add_chunks(into: &mut Vec<Chunk>, mut notes: Vec<Note>) {
    if let Some(last) = into.pop_if(|last| last.len() + notes.len() <= CHUNK / 2) {
        notes.splice(..0, last.iter().copied());
    }
    if notes.len() <= CHUNK {
        into.extend((!notes.is_empty()).then(|| notes.into()));
        return;
    }
    // 가득 채우지 않아야 다음에 끼워 넣을 때 바로 또 나누지 않는다
    let pieces = notes.len().div_ceil(CHUNK * 3 / 4);
    let size = notes.len().div_ceil(pieces);
    into.extend(notes.chunks(size).map(Arc::from));
}

impl Cost for NoteList {
    fn beyond(&self, other: Option<&Self>) -> usize {
        if other.is_some_and(|o| Arc::ptr_eq(&self.chunks, &o.chunks)) {
            return 0;
        }
        let shared = |c: &Chunk| {
            let first = c.first()?.place();
            let twin = other.and_then(|o| o.chunks.get(o.chunk_of(first)))?;
            Arc::ptr_eq(c, twin).then_some(())
        };
        let own = self.chunks.iter().filter(|c| shared(c).is_none());
        size_of_val(&*self.chunks) + own.map(|c| size_of_val(&**c)).sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn note(id: u64, at: u64) -> Note {
        Note {
            id: NoteId(id),
            at: Ticks(at),
            len: Ticks(10),
            key: 60,
            vel: 0.8,
            muted: false,
        }
    }

    #[test]
    fn behaves_like_a_sorted_map() {
        let (mut x, mut map, mut list) = (3u64, BTreeMap::new(), NoteList::default());
        let mut dice = |sides: u64| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (x >> 33) % sides
        };
        let mut next = 0;
        for _ in 0..600 {
            let keys: Vec<NoteRef> = map.keys().copied().collect();
            let mut remove: Vec<NoteRef> = Vec::new();
            for _ in 0..dice(20).min(keys.len() as u64) {
                remove.push(keys[dice(keys.len() as u64) as usize]);
            }
            remove.sort_unstable();
            remove.dedup();
            let add: Vec<Note> = (0..dice(40))
                .map(|_| {
                    next += 1;
                    note(next, dice(3000)) // 같은 자리에 여럿이 놓이기도 한다
                })
                .collect();
            map.retain(|k, _| remove.binary_search(k).is_err());
            map.extend(add.iter().map(|n| (n.place(), *n)));
            list.edit(&remove, &add).unwrap();
            assert!(list.iter().eq(map.values()));
            assert!(
                list.chunks
                    .iter()
                    .all(|c| !c.is_empty() && c.len() <= CHUNK)
            );
        }
        let from = Ticks(1500);
        let later = map.values().filter(|n| n.at >= from);
        assert!(list.starting(from).eq(later) && list.len() == map.len());
    }

    #[test]
    fn chunks_do_not_crumble() {
        let mut list = NoteList::default();
        for n in 0..5000 {
            list.edit(&[], &[note(n, 100_000 - n)]).unwrap(); // 늘 맨 앞에 넣는다
        }
        assert!(
            list.chunks.len() <= 5000 / (CHUNK / 2) + 2,
            "{}",
            list.chunks.len()
        );
        let all: Vec<NoteRef> = list.iter().map(Note::place).collect();
        for r in all.iter().filter(|r| r.id.0 % 50 != 0) {
            list.edit(&[*r], &[]).unwrap();
        }
        assert_eq!(list.len(), 100);
        assert!(list.chunks.len() <= 3, "{}", list.chunks.len());
    }

    #[test]
    fn a_missing_note_changes_nothing() {
        let mut list = NoteList::default();
        list.edit(&[], &[note(1, 0), note(2, 5)]).unwrap();
        let before = list.clone();
        let wrong = NoteRef {
            at: Ticks(6),
            id: NoteId(2),
        };
        let first = note(1, 0).place();
        assert_eq!(list.edit(&[first, wrong], &[note(3, 1)]), Err(wrong));
        assert!(list == before);
    }
}
