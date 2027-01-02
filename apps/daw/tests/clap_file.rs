//! `.clap`으로 만든 샘플러가 함께 링크한 것과 똑같은 소리를 내는지 본다.
//! 파일이 있어야 하므로 `cargo xtask bundle`을 먼저 돌리고 `-- --ignored`로 부른다.

use std::path::Path;
use std::sync::Arc;
use tunedora_base::Sample;
use tunedora_engine::{EventKind, NodeEvent, RtProcessor};
use tunedora_platform::library::Library;
use tunedora_plugin_host::Module;
use tunedora_sampler::{PITCH, VOLUME};

fn play(module: &Module) -> Vec<[u32; 2]> {
    let plugin = module.create().unwrap();
    let wave = |n: u32| (n as f32 * 0.037).sin() * 0.7;
    let frames = (0..9000).map(|n| [wave(n), wave(n + 40)]).collect();
    let sound = Arc::new(Sample {
        rate: 44_100,
        frames,
    });
    assert!(plugin.lend(0, Some(sound)));
    assert!(plugin.set(&[(VOLUME, -3.3), (PITCH, 1.7)]));
    let mut node = plugin.activate(48_000).unwrap();
    let mut out = vec![];
    for n in 0..60 {
        let kind = EventKind::On {
            key: 40 + n as u8,
            vel: 0.1 + n as f32 / 100.0,
        };
        let mut block = [[0.0; 2]; 480];
        node.process(
            &mut block,
            &[NodeEvent {
                at: n * 7,
                id: n,
                kind,
            }],
        );
        out.extend(block.map(|s| s.map(f32::to_bits)));
    }
    out
}

#[test]
#[ignore = "cargo xtask bundle을 먼저 돌린다"]
fn the_file_sounds_exactly_like_the_one_linked_in() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("../bundle/sampler.clap");
    let path = path
        .canonicalize()
        .expect("cargo xtask bundle을 먼저 돌린다");
    // SAFETY: 방금 우리가 만든 파일이다
    let library = unsafe { Library::open(&path) }.unwrap();
    let entry = library.symbol(c"clap_entry").unwrap();
    // SAFETY: `clap_entry`는 이 모양이고, 내리기 전까지 살아 있다. 아래에서 먼저 모두 버린다
    let module = unsafe { Module::open(entry.cast().as_ref()) }.unwrap();
    // SAFETY: 우리 것이라 CLAP의 약속을 지킨다
    let linked = unsafe { Module::open(&tunedora_sampler::ENTRY) }.unwrap();
    let (a, b) = (play(&module), play(&linked));
    assert!(a.iter().any(|s| *s != [0; 2]));
    assert!(a == b);
    drop(module);
}
