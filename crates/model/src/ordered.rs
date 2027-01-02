use crate::table::{Cost, Table};
use std::sync::Arc;

/// 사용자가 차례를 정하는 것들. 차례와 내용을 따로 들어서, 옮겨도 내용은 복사하지 않는다
#[derive(Debug)]
pub struct Ordered<K, V> {
    items: Table<K, V>,
    order: Arc<[K]>,
}

impl<K, V> Clone for Ordered<K, V> {
    fn clone(&self) -> Self {
        Self {
            items: self.items.clone(),
            order: Arc::clone(&self.order),
        }
    }
}

impl<K, V> Default for Ordered<K, V> {
    fn default() -> Self {
        Self {
            items: Table::default(),
            order: Arc::new([]),
        }
    }
}

impl<K: PartialEq, V: PartialEq> PartialEq for Ordered<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.order == other.order && self.items == other.items
    }
}

impl<K, V> Ordered<K, V> {
    /// `order`에는 `items`의 번호가 꼭 한 번씩 있어야 한다
    pub(crate) fn from_parts(items: Table<K, V>, order: Arc<[K]>) -> Self {
        Self { items, order }
    }
}

impl<K: Copy + Ord, V> Ordered<K, V> {
    /// 정한 차례대로
    pub fn iter(&self) -> impl Iterator<Item = (K, &V)> {
        self.order
            .iter()
            .filter_map(|k| Some((*k, self.items.get(*k)?)))
    }

    pub fn get(&self, key: K) -> Option<&V> {
        self.items.get(key)
    }

    pub fn contains(&self, key: K) -> bool {
        self.items.contains(key)
    }

    pub fn order(&self) -> &[K] {
        &self.order
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}

impl<K: Copy + Ord, V: Clone> Ordered<K, V> {
    /// `at`번째에 새로 넣는다. 없으면 맨 끝이다
    pub fn insert(&mut self, key: K, value: V, at: Option<usize>) {
        self.items.set(key, value);
        self.place(key, at.unwrap_or(usize::MAX));
    }

    pub fn change(&mut self, key: K, edit: impl FnOnce(&mut V)) -> bool {
        self.items.change(key, edit)
    }

    pub fn remove(&mut self, key: K) -> Option<V> {
        let value = self.items.remove(key)?;
        self.order = self.order.iter().copied().filter(|k| *k != key).collect();
        Some(value)
    }

    /// 있는 것을 `at`번째로 옮긴다. 넘치면 맨 끝이다
    pub fn place(&mut self, key: K, at: usize) {
        if self.contains(key) {
            let mut order: Vec<K> = self.order.iter().copied().filter(|k| *k != key).collect();
            order.insert(at.min(order.len()), key);
            self.order = order.into();
        }
    }
}

impl<K: Copy + Ord, V: Cost> Cost for Ordered<K, V> {
    fn beyond(&self, other: Option<&Self>) -> usize {
        let same = other.is_some_and(|o| Arc::ptr_eq(&self.order, &o.order));
        let order = if same { 0 } else { size_of_val(&*self.order) };
        order + self.items.beyond(other.map(|o| &o.items))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_order_it_was_given() {
        let mut o = Ordered::default();
        for n in 1..=4u64 {
            o.insert(n, n * 10, None);
        }
        o.insert(5, 50, Some(1));
        o.place(4, 0);
        o.place(9, 0); // 없는 것은 옮기지 않는다
        assert_eq!(o.order(), [4, 1, 5, 2, 3]);
        assert_eq!(o.remove(5), Some(50));
        o.place(4, 99);
        assert_eq!(
            o.iter().map(|(_, v)| *v).collect::<Vec<_>>(),
            [10, 20, 30, 40]
        );
    }
}
