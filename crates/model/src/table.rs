use std::sync::Arc;

/// 청크 하나에 담는 항목 수
const CHUNK: usize = 64;

/// 번호 순으로 담는 표. 복제는 `Arc` 하나를 세는 것이 전부이고, 항목 하나를 고치면 청크 하나와 그
/// 위의 배열만 새로 만든다.
#[derive(Debug)]
pub struct Table<K, V> {
    chunks: Arc<[Chunk<K, V>]>,
}

type Chunk<K, V> = Arc<[(K, V)]>;

impl<K, V> Clone for Table<K, V> {
    fn clone(&self) -> Self {
        Self {
            chunks: Arc::clone(&self.chunks),
        }
    }
}

impl<K, V> Default for Table<K, V> {
    fn default() -> Self {
        Self {
            chunks: Arc::new([]),
        }
    }
}

/// 앞뒤에서 함께 쓰는 덩어리를 뺀 나머지. 덩어리를 나눈 자리는 서로 달라도 된다
pub(crate) fn differing<'a, T: ?Sized>(
    mut a: &'a [Arc<T>],
    mut b: &'a [Arc<T>],
) -> (&'a [Arc<T>], &'a [Arc<T>]) {
    while let ([x, rest_a @ ..], [y, rest_b @ ..]) = (a, b)
        && Arc::ptr_eq(x, y)
    {
        (a, b) = (rest_a, rest_b);
    }
    while let ([rest_a @ .., x], [rest_b @ .., y]) = (a, b)
        && Arc::ptr_eq(x, y)
    {
        (a, b) = (rest_a, rest_b);
    }
    (a, b)
}

impl<K: PartialEq, V: PartialEq> PartialEq for Table<K, V> {
    fn eq(&self, other: &Self) -> bool {
        let (a, b) = differing(&self.chunks, &other.chunks);
        (a.iter().flat_map(|c| c.iter())).eq(b.iter().flat_map(|c| c.iter()))
    }
}

impl<K, V> Table<K, V> {
    fn pairs(&self) -> impl Iterator<Item = &(K, V)> {
        self.chunks.iter().flat_map(|c| c.iter())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.pairs().map(|(k, v)| (k, v))
    }

    pub fn len(&self) -> usize {
        self.chunks.iter().map(|c| c.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }
}

impl<K: Copy + Ord, V> Table<K, V> {
    /// 한꺼번에 만든다. 번호가 겹치면 그 번호를 돌려준다
    pub(crate) fn from_rows(mut rows: Vec<(K, V)>) -> Result<Self, K> {
        rows.sort_by_key(|(k, _)| *k);
        if let Some(two) = rows.windows(2).find(|w| w[0].0 == w[1].0) {
            return Err(two[0].0);
        }
        let mut chunks = Vec::with_capacity(rows.len().div_ceil(CHUNK));
        let mut rows = rows.into_iter().peekable();
        while rows.peek().is_some() {
            chunks.push(rows.by_ref().take(CHUNK).collect());
        }
        Ok(Self {
            chunks: chunks.into(),
        })
    }

    /// `key`가 있거나 들어갈 청크
    fn chunk_of(&self, key: K) -> usize {
        let after = |c: &Chunk<K, V>| c.last().is_some_and(|(last, _)| *last < key);
        let n = self.chunks.partition_point(after);
        n.min(self.chunks.len().saturating_sub(1))
    }

    pub fn get(&self, key: K) -> Option<&V> {
        let chunk = self.chunks.get(self.chunk_of(key))?;
        let n = chunk.binary_search_by_key(&key, |(k, _)| *k).ok()?;
        Some(&chunk[n].1)
    }

    pub fn contains(&self, key: K) -> bool {
        self.get(key).is_some()
    }
}

impl<K: Copy + Ord, V: Clone> Table<K, V> {
    /// 넣거나 바꾼다
    pub fn set(&mut self, key: K, value: V) {
        let n = self.chunk_of(key);
        let mut items = self.chunks.get(n).map_or_else(Vec::new, |c| c.to_vec());
        match items.binary_search_by_key(&key, |(k, _)| *k) {
            Ok(at) => items[at].1 = value,
            Err(at) => items.insert(at, (key, value)),
        }
        if items.len() <= CHUNK {
            self.splice(n, [items.into()]);
        } else {
            // 번호는 늘 커지므로 대개 끝에 붙는다. 앞 청크를 가득 채워 둔다
            let at_end = n + 1 >= self.chunks.len() && items.last().is_some_and(|l| l.0 == key);
            let rest = items.split_off(if at_end { CHUNK } else { items.len() / 2 });
            self.splice(n, [items.into(), rest.into()]);
        }
    }

    /// 있으면 고치고 참을 돌려준다
    pub fn change(&mut self, key: K, edit: impl FnOnce(&mut V)) -> bool {
        let Some(value) = self.get(key) else {
            return false;
        };
        let mut value = value.clone();
        edit(&mut value);
        self.set(key, value);
        true
    }

    pub fn remove(&mut self, key: K) -> Option<V> {
        let n = self.chunk_of(key);
        let chunk = self.chunks.get(n)?;
        let at = chunk.binary_search_by_key(&key, |(k, _)| *k).ok()?;
        let mut items = chunk.to_vec();
        let (_, value) = items.remove(at);
        if items.is_empty() {
            self.splice(n, []);
        } else {
            self.splice(n, [items.into()]);
        }
        Some(value)
    }

    /// 조건에 맞는 것만 남긴다. 그대로인 청크는 계속 함께 쓴다
    pub fn retain(&mut self, keep: impl Fn(&K, &V) -> bool) {
        let whole = |c: &Chunk<K, V>| c.iter().all(|(k, v)| keep(k, v));
        if self.chunks.iter().all(whole) {
            return;
        }
        let chunks = self.chunks.iter().filter_map(|c| {
            if whole(c) {
                return Some(Arc::clone(c));
            }
            let left: Chunk<K, V> = c.iter().filter(|(k, v)| keep(k, v)).cloned().collect();
            (!left.is_empty()).then_some(left)
        });
        self.chunks = chunks.collect();
    }

    /// `n`번 청크를 `with`로 바꾼다
    fn splice<const N: usize>(&mut self, n: usize, with: [Chunk<K, V>; N]) {
        let after = self.chunks.get(n + 1..).unwrap_or_default();
        let before = self.chunks.get(..n).unwrap_or_default();
        self.chunks = (before.iter().cloned())
            .chain(with)
            .chain(after.iter().cloned())
            .collect();
    }
}

/// 이것만 붙잡고 있는 메모리의 크기. undo를 얼마나 보관할지 정하는 데 쓴다
pub trait Cost {
    /// `self`에는 있고 `other`에는 없는 청크의 바이트 수. 어림한 값이다.
    ///
    /// 같은 번호끼리만 견주므로, 복사한 것을 지우면 원본이 아직 쥐고 있는 것까지 센다. 많게는 틀려도
    /// 적게는 틀리지 않는다.
    fn beyond(&self, other: Option<&Self>) -> usize;
}

impl<K: Copy + Ord, V: Cost> Cost for Table<K, V> {
    fn beyond(&self, other: Option<&Self>) -> usize {
        if other.is_some_and(|o| Arc::ptr_eq(&self.chunks, &o.chunks)) {
            return 0;
        }
        let shared = |c: &Chunk<K, V>| {
            let first = c.first()?.0;
            let twin = other.and_then(|o| o.chunks.get(o.chunk_of(first)))?;
            Arc::ptr_eq(c, twin).then_some(())
        };
        let own = self.chunks.iter().filter(|c| shared(c).is_none());
        let items = own
            .flat_map(|c| c.iter())
            .map(|(k, v)| size_of::<(K, V)>() + v.beyond(other.and_then(|o| o.get(*k))));
        size_of_val(&*self.chunks) + items.sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    impl Cost for u64 {
        fn beyond(&self, _: Option<&Self>) -> usize {
            0
        }
    }

    /// 표준 라이브러리의 표와 똑같이 움직이는지 본다
    #[test]
    fn behaves_like_a_map() {
        let (mut x, mut map, mut table) = (7u64, BTreeMap::new(), Table::default());
        for step in 0..20_000u64 {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let key = (x >> 33) % 700;
            match (x >> 50) % 5 {
                0 | 1 => {
                    map.insert(key, step);
                    table.set(key, step);
                }
                2 => assert_eq!(map.remove(&key), table.remove(key)),
                3 => {
                    let there = map.get_mut(&key).map(|v| *v += 1).is_some();
                    assert_eq!(table.change(key, |v| *v += 1), there);
                }
                _ => assert_eq!(map.get(&key), table.get(key)),
            }
            assert!(
                table
                    .chunks
                    .iter()
                    .all(|c| !c.is_empty() && c.len() <= CHUNK)
            );
        }
        assert!(table.iter().eq(&map) && table.len() == map.len());
        table.retain(|k, _| k % 3 == 0);
        map.retain(|k, _| k % 3 == 0);
        assert!(table.iter().eq(&map));
    }

    #[test]
    fn many_rows_at_once() {
        let rows = |n: u64| (0..n).map(|k| ((k * 7919) % n, k)).collect::<Vec<_>>();
        for n in [0, 1, 64, 65, 1000] {
            let table = Table::from_rows(rows(n)).unwrap();
            let mut slow = Table::default();
            rows(n).into_iter().for_each(|(k, v)| slow.set(k, v));
            assert!(table == slow && table.len() as u64 == n);
            assert!(
                table
                    .chunks
                    .iter()
                    .all(|c| !c.is_empty() && c.len() <= CHUNK)
            );
        }
        assert_eq!(Table::from_rows(vec![(3, 0), (5, 1), (3, 2)]), Err(3));
    }

    #[test]
    fn one_change_copies_one_chunk() {
        let mut a = Table::default();
        for n in 0..10_000u64 {
            a.set(n, n);
        }
        assert!(a.chunks.len() <= 10_000 / CHUNK + 1);
        let before = a.clone();
        a.set(5000, 1);
        let copied = a.chunks.iter().zip(&*before.chunks);
        assert_eq!(copied.filter(|(x, y)| !Arc::ptr_eq(x, y)).count(), 1);
        // 배열 하나와 청크 하나
        let chunks = size_of_val(&*a.chunks);
        assert_eq!(a.beyond(Some(&before)), chunks + CHUNK * 16);
        assert_eq!(a.beyond(Some(&a.clone())), 0);
        assert!(a != before);
        a.set(5000, 5000);
        assert!(a == before);
    }
}
