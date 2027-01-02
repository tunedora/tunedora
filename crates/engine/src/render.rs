//! 장치 없이 곡을 소리로 만든다. 재생과 같은 엔진을 돌리므로 소리도 같다.

use crate::conductor::Conductor;
use crate::core::{BlockTime, EngineCore, TransportCmd};
use tunedora_base::Qpc;
use tunedora_model::AssetId;

/// 한 번에 만드는 길이
const BLOCK: usize = 512;
/// 이보다 작으면 들리지 않는 것으로 본다. -96dB다
const SILENCE: f32 = 1.585e-5;
/// 곡이 끝난 뒤 조용해지기를 기다리는 가장 긴 시간(초)
const LONGEST_TAIL: u64 = 30;

/// 곡 하나를 처음부터 끝까지 만든다.
///
/// 곡이 끝나도 울림이 남아 있으면 더 만든다. 1초 동안 조용하거나 30초가 지나면 그친다.
/// 재생 중인 엔진을 쓰지 않고 따로 만든 짝을 받는다. 악기의 상태가 섞이면 안 된다.
pub struct Render {
    conductor: Conductor,
    core: EngineCore,
    /// 지연 보상 때문에 앞에 생긴 빈 곳. 버린다
    skip: u64,
    /// 곡의 길이(샘플)
    song: u64,
    made: u64,
    /// 곡이 끝난 뒤로 이어진 조용한 샘플 수
    quiet: u64,
    block: Vec<f32>,
}

impl Render {
    /// 소리를 모두 올린 짝을 받는다. 빠진 소리가 있으면 조용히 비우지 않고 그것을 돌려준다
    pub fn new(mut conductor: Conductor, mut core: EngineCore) -> Result<Self, MissingSound> {
        if let Some(id) = conductor.missing_sounds().next() {
            return Err(MissingSound(id));
        }
        let mut block = vec![0.0; BLOCK * 2];
        // 곡을 모두 받아들이고 음량과 지연이 자리를 잡을 때까지 무음을 만들어 버린다
        loop {
            conductor.tick();
            if conductor.is_still() {
                break;
            }
            core.fill(&mut block, 2, NO_TIME);
        }
        conductor.transport(TransportCmd::Play);
        Ok(Self {
            skip: conductor.latency().into(),
            song: conductor.song_frames(),
            conductor,
            core,
            made: 0,
            quiet: 0,
            block,
        })
    }

    /// 곡의 길이(샘플). 남는 울림은 넣지 않았다. 얼마나 했는지 보일 때 쓴다
    pub fn song_frames(&self) -> u64 {
        self.song
    }

    /// 한 블록에 너무 많아 버린 노트의 수. 재생에서는 넘어가도 되지만, 0이 아니면 만든 것을 쓰면 안 된다
    pub fn dropped(&self) -> u32 {
        self.conductor.dropped()
    }

    /// 다음 조각. 왼쪽과 오른쪽이 번갈아 온다. 다 만들었으면 없다
    pub fn next_block(&mut self) -> Option<&[f32]> {
        loop {
            let rate = u64::from(self.conductor.rate());
            let tail = self.made.saturating_sub(self.song);
            let over = self.made >= self.song;
            if over && (self.quiet >= rate || tail >= rate * LONGEST_TAIL) {
                return None;
            }
            self.conductor.tick();
            self.core.fill(&mut self.block, 2, NO_TIME);
            let skip = self.skip.min(BLOCK as u64) as usize;
            self.skip -= skip as u64;
            if skip == BLOCK {
                continue;
            }
            self.count(skip);
            return Some(&self.block[skip * 2..]);
        }
    }

    fn count(&mut self, skip: usize) {
        let frames = self.block[skip * 2..].chunks_exact(2);
        self.made += frames.len() as u64;
        // 끝난 뒤의 것만 센다. 곡 가운데의 쉼표는 상관없다
        let after = self.made.saturating_sub(self.song).min(frames.len() as u64);
        let loud = |f: &[f32]| f.iter().any(|s| s.abs() > SILENCE);
        match frames.rev().take(after as usize).position(loud) {
            Some(quiet) => self.quiet = quiet as u64,
            None => self.quiet += after,
        }
    }
}

/// 곡이 쓰는 이 소리를 올리지 않았다
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MissingSound(pub AssetId);

const NO_TIME: BlockTime = BlockTime {
    start: Qpc(0),
    heard: None,
};
