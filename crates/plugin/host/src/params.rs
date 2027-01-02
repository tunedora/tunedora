use crate::plugin::text;
use std::mem::MaybeUninit;
use tunedora_abi::clap::ext::params::clap_plugin_params;
use tunedora_abi::clap::plugin::clap_plugin;

/// 플러그인이 내놓은 노브
#[derive(Clone, Debug, PartialEq)]
pub struct ParamInfo {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

/// 이보다 많으면 망가진 것으로 본다
const MAX_PARAMS: u32 = 100_000;

/// # Safety
///
/// 메인 스레드에서 부르고, `params`는 살아 있는 `plugin`의 것이어야 한다.
pub(crate) unsafe fn list(
    plugin: *const clap_plugin,
    params: &clap_plugin_params,
) -> Vec<ParamInfo> {
    let (Some(count), Some(get)) = (params.count, params.get_info) else {
        return Vec::new();
    };
    // SAFETY: 부른 쪽이 약속했다
    let count = unsafe { count(plugin) }.min(MAX_PARAMS);
    let one = |n| {
        let mut info = MaybeUninit::zeroed();
        // SAFETY: 위와 같다. 0으로 채운 것도 바른 값이라 플러그인이 덜 적어도 읽을 수 있다
        let info = unsafe { get(plugin, n, info.as_mut_ptr()).then(|| info.assume_init())? };
        let good = [info.min_value, info.max_value, info.default_value];
        (good.iter().all(|v| v.is_finite()) && info.min_value <= info.max_value).then(|| {
            ParamInfo {
                id: info.id,
                name: text(&info.name),
                min: info.min_value,
                max: info.max_value,
                default: info.default_value.clamp(info.min_value, info.max_value),
            }
        })
    };
    (0..count).filter_map(one).collect()
}
