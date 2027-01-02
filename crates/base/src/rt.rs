//! 오디오 스레드에서 할당하거나 해제하지 않는지 세는 도구.
//!
//! 세려면 시험이나 실행 파일에서 `CheckedAlloc`을 전역 할당자로 둔다.
//! 두지 않으면 `RtScope`는 숫자 하나를 올렸다 내리는 것뿐이다.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}
static FOUND: AtomicU64 = AtomicU64::new(0);

/// 살아 있는 동안 이 스레드의 할당과 해제를 센다
pub struct RtScope(PhantomData<*const ()>);

impl RtScope {
    pub fn enter() -> Self {
        DEPTH.with(|d| d.set(d.get() + 1));
        Self(PhantomData)
    }
}

impl Drop for RtScope {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get() - 1));
    }
}

/// `RtScope` 안에서 일어난 할당과 해제의 수
pub fn violations() -> u64 {
    FOUND.load(Ordering::Relaxed)
}

pub struct CheckedAlloc;

fn note() {
    // 스레드가 끝나는 중이면 값이 이미 없을 수 있다
    if DEPTH.try_with(Cell::get).unwrap_or(0) > 0 {
        FOUND.fetch_add(1, Ordering::Relaxed);
    }
}

// SAFETY: 세기만 하고 모두 `System`에 그대로 넘긴다. 세는 일은 할당하지 않는다.
unsafe impl GlobalAlloc for CheckedAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: 부른 쪽이 지킨 조건을 그대로 넘긴다.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note();
        // SAFETY: 부른 쪽이 지킨 조건을 그대로 넘긴다.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: 부른 쪽이 지킨 조건을 그대로 넘긴다.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note();
        // SAFETY: 부른 쪽이 지킨 조건을 그대로 넘긴다.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}
