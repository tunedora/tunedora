//! 내장 플러그인을 곡에 꽂는다.

use std::sync::Arc;
use tunedora_base::Sample;
use tunedora_engine::{MakeInstrument, Plugged};
use tunedora_model::{SampleSource, Source};
use tunedora_plugin_host::{Module, Plugin, PluginError};

/// 함께 링크한 플러그인들
#[derive(Clone)]
pub struct Rack {
    sampler: Module,
}

impl Rack {
    /// 메인 스레드에서 부른다
    pub fn open() -> Result<Self, PluginError> {
        Ok(Self {
            // SAFETY: 우리 것이라 CLAP의 약속을 지킨다
            sampler: unsafe { Module::open(&tunedora_sampler::ENTRY)? },
        })
    }

    /// 샘플을 끼운 채널마다 샘플러를 하나씩 만든다.
    ///
    /// 소리나 장치가 바뀔 때마다 새로 만든다. 샘플러의 상태는 모두 곡에 적혀 있어서 잃는 것이 없다.
    pub fn instruments(&self) -> MakeInstrument {
        let rack = self.clone();
        Box::new(move |channel, sound, rate| {
            let Source::Sample(source) = &channel.source else {
                return None;
            };
            let made = rack.sampler(source, sound?, rate);
            debug_assert!(made.is_ok(), "내장 샘플러를 켜지 못했다: {:?}", made.err());
            made.ok()
        })
    }

    fn sampler(
        &self,
        source: &SampleSource,
        sound: &Arc<Sample>,
        rate: u32,
    ) -> Result<Plugged, PluginError> {
        let plugin: Plugin = self.sampler.create()?;
        let knobs: Vec<(u32, f64)> = source.params.iter().collect();
        if !plugin.lend(0, Some(Arc::clone(sound))) || !plugin.set(&knobs) {
            return Err(PluginError::Broken);
        }
        let params = plugin.params().iter().map(|p| (p.id, p.default)).collect();
        let processor = Box::new(plugin.activate(rate)?);
        Ok(Plugged { processor, params })
    }
}
