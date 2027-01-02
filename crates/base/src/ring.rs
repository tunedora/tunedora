//! 생산자 하나, 소비자 하나, 크기가 고정된 큐.
//!
//! 오디오 스레드가 만지는 통로는 모두 이것이다. 만들 때 한 번 할당하고 그 뒤로는 할당도 락도 없다.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 두 번호가 같은 캐시 줄에 놓이면 서로를 늦춘다
#[repr(align(64))]
struct Padded(AtomicUsize);

struct Shared<T> {
    slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
    /// 다음에 꺼낼 번호. 소비자만 쓴다
    head: Padded,
    /// 다음에 넣을 번호. 생산자만 쓴다
    tail: Padded,
}

// SAFETY: 칸 하나는 한 번에 한쪽만 만진다. 생산자는 `tail`을 올리기 전의 빈칸만 쓰고,
// 소비자는 `tail`을 Acquire로 읽어 이미 채워진 칸만 읽는다. 그 밖의 칸 공유는 없다.
unsafe impl<T: Send> Sync for Shared<T> {}

impl<T> Shared<T> {
    fn slot(&self, n: usize) -> *mut MaybeUninit<T> {
        self.slots[n & (self.slots.len() - 1)].get()
    }
}

impl<T> Drop for Shared<T> {
    fn drop(&mut self) {
        let tail = *self.tail.0.get_mut();
        let mut n = *self.head.0.get_mut();
        while n != tail {
            // SAFETY: `&mut self`라 양쪽 끝이 모두 사라졌다. head와 tail 사이는 채워진 칸이다.
            unsafe { (*self.slot(n)).assume_init_drop() };
            n = n.wrapping_add(1);
        }
    }
}

pub struct Producer<T>(Arc<Shared<T>>);
pub struct Consumer<T>(Arc<Shared<T>>);

/// 칸이 `capacity`개인 큐. 2의 거듭제곱이 아니면 그보다 큰 2의 거듭제곱으로 올린다.
pub fn ring<T: Send>(capacity: usize) -> (Producer<T>, Consumer<T>) {
    let slots = (0..capacity.next_power_of_two())
        .map(|_| UnsafeCell::new(MaybeUninit::uninit()))
        .collect();
    let shared = Arc::new(Shared {
        slots,
        head: Padded(AtomicUsize::new(0)),
        tail: Padded(AtomicUsize::new(0)),
    });
    (Producer(Arc::clone(&shared)), Consumer(shared))
}

impl<T: Send> Producer<T> {
    /// 지금 넣을 수 있는 수. 소비자가 꺼내면 더 늘 수 있다
    pub fn free(&self) -> usize {
        let q = &*self.0;
        let used = q.tail.0.load(Ordering::Relaxed);
        q.slots.len() - used.wrapping_sub(q.head.0.load(Ordering::Acquire))
    }

    /// 가득 차 있으면 넣지 못한 값을 돌려준다
    pub fn push(&mut self, value: T) -> Result<(), T> {
        let q = &*self.0;
        let tail = q.tail.0.load(Ordering::Relaxed);
        if tail.wrapping_sub(q.head.0.load(Ordering::Acquire)) == q.slots.len() {
            return Err(value);
        }
        // SAFETY: 소비자는 `tail`이 올라가기 전에는 이 칸을 읽지 않는다. 생산자는 `&mut self` 하나뿐이다.
        unsafe { (*q.slot(tail)).write(value) };
        q.tail.0.store(tail.wrapping_add(1), Ordering::Release);
        Ok(())
    }
}

impl<T: Send> Consumer<T> {
    /// 지금 들어 있는 것까지만 꺼낸다. 꺼내는 동안 들어온 것은 다음 몫이다.
    ///
    /// 그래서 한 번에 하는 일이 큐의 크기를 넘지 않는다.
    pub fn drain(&mut self) -> Drain<'_, T> {
        let end = self.0.tail.0.load(Ordering::Acquire);
        Drain { q: &self.0, end }
    }

    pub fn is_empty(&self) -> bool {
        let q = &*self.0;
        q.head.0.load(Ordering::Relaxed) == q.tail.0.load(Ordering::Acquire)
    }
}

pub struct Drain<'a, T> {
    q: &'a Shared<T>,
    end: usize,
}

impl<T> Iterator for Drain<'_, T> {
    type Item = T;

    fn next(&mut self) -> Option<T> {
        let head = self.q.head.0.load(Ordering::Relaxed);
        if head == self.end {
            return None;
        }
        // SAFETY: `end`까지는 생산자가 채우고 Release로 알린 칸이다. 소비자는 이 하나뿐이고,
        // `head`를 올리기 전에는 생산자가 이 칸을 다시 쓰지 않는다.
        let value = unsafe { (*self.q.slot(head)).assume_init_read() };
        self.q.head.0.store(head.wrapping_add(1), Ordering::Release);
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn keeps_order_and_reports_full() {
        let (mut tx, mut rx) = ring(4);
        for n in 0..4 {
            tx.push(n).unwrap();
        }
        assert_eq!((tx.push(9), tx.free()), (Err(9), 0));
        assert_eq!(rx.drain().collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(tx.free(), 4);
        tx.push(5).unwrap();
        assert!(!rx.is_empty());
        assert_eq!(rx.drain().next(), Some(5));
    }

    #[test]
    fn drain_stops_at_what_was_there() {
        let (mut tx, mut rx) = ring(8);
        tx.push(1).unwrap();
        let mut batch = rx.drain();
        tx.push(2).unwrap();
        assert_eq!(batch.next(), Some(1));
        assert_eq!(batch.next(), None);
        assert_eq!(rx.drain().collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn drops_what_was_left() {
        let value = Arc::new(());
        let (mut tx, mut rx) = ring(8);
        for _ in 0..5 {
            tx.push(Arc::clone(&value)).unwrap();
        }
        drop(rx.drain().next());
        drop((tx, rx));
        assert_eq!(Arc::strong_count(&value), 1);
    }

    #[test]
    fn two_threads_lose_nothing() {
        const COUNT: u64 = 1_000_000;
        let (mut tx, mut rx) = ring(64);
        let writer = thread::spawn(move || {
            for n in 0..COUNT {
                let mut value = [n, !n];
                while let Err(back) = tx.push(value) {
                    value = back;
                    thread::yield_now();
                }
            }
        });
        let mut next = 0;
        while next < COUNT {
            for [n, inverse] in rx.drain() {
                assert_eq!((n, inverse), (next, !next));
                next += 1;
            }
            thread::yield_now();
        }
        writer.join().unwrap();
        assert!(rx.is_empty());
    }
}
