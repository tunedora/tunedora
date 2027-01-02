use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

/// 오디오 스레드가 최신 값을 적어 두는 게시판. 오디오만 쓰고 메인만 읽는다.
///
/// 값끼리는 서로 다른 블록의 것일 수 있다.
#[derive(Default)]
pub struct MeterBoard {
    pub(crate) playing: AtomicBool,
    pub(crate) position: AtomicU64,
    pub(crate) blocks: AtomicU64,
    pub(crate) underruns: AtomicU32,
    pub(crate) drops: AtomicU32,
    pub(crate) notes: AtomicU32,
    pub(crate) dropped: AtomicU32,
    no_priority: AtomicBool,
}

impl MeterBoard {
    pub fn playing(&self) -> bool {
        self.playing.load(Relaxed)
    }

    /// 곡의 처음부터 몇 샘플째인지
    pub fn position(&self) -> u64 {
        self.position.load(Relaxed)
    }

    pub fn blocks(&self) -> u64 {
        self.blocks.load(Relaxed)
    }

    /// 우리가 늦어서 소리가 끊긴 횟수
    pub fn underruns(&self) -> u32 {
        self.underruns.load(Relaxed)
    }

    /// Windows의 소리 엔진이 블록을 버려서 끊긴 횟수
    pub fn drops(&self) -> u32 {
        self.drops.load(Relaxed)
    }

    /// 지금 울리는 노트 수
    pub fn notes(&self) -> u32 {
        self.notes.load(Relaxed)
    }

    /// 한 블록에 너무 많이 들어와 버린 노트 수
    pub fn dropped(&self) -> u32 {
        self.dropped.load(Relaxed)
    }

    /// 오디오 스레드가 실시간 우선순위를 못 얻었다
    pub fn no_priority(&self) -> bool {
        self.no_priority.load(Relaxed)
    }

    /// 오디오 스레드가 시작할 때 한 번 적는다
    pub fn set_no_priority(&self, on: bool) {
        self.no_priority.store(on, Relaxed);
    }
}
