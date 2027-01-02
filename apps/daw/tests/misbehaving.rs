//! 말썽을 부리는 플러그인을 꽂아도 프로그램은 죽지 않고 다른 소리도 망가지지 않는다.

use tunedora_engine::{EventKind, NodeEvent, RtProcessor};
use tunedora_plugin_host::Module;
use tunedora_sdk::{Info, Kind, Note, Param, Plugin, Processor, Setup, Unit, entry};

const INFO: Info = Info {
    id: c"com.example.test",
    name: c"Test",
    vendor: c"Example",
    version: c"1",
    about: c"",
    kind: Kind::Effect,
};

const KNOB: Param = Param {
    id: 3,
    name: "What",
    unit: Unit::Db,
    min: 0.0,
    max: 9.0,
    default: 0.0,
};

/// 노브가 1이면 소리를 만들다, 2면 조용한지 묻는데 죽는다. 3이면 숫자가 아닌 것을 낸다
struct Trouble(f64);

impl Plugin for Trouble {
    const INFO: Info = INFO;
    const PARAMS: &'static [Param] = &[KNOB];

    fn new(setup: &Setup) -> Self {
        Self(setup.value(3))
    }
}

impl Processor for Trouble {
    fn param(&mut self, _id: u32, value: f64) {
        self.0 = value;
    }

    fn note_on(&mut self, _note: Note, _vel: f32) {}

    fn render(&mut self, left: &mut [f32], _right: &mut [f32]) {
        assert!(self.0 != 1.0, "일부러 낸 것이다");
        if self.0 == 3.0 {
            left[0] = f32::NAN;
        }
    }

    fn reset(&mut self) {}

    fn is_silent(&self) -> bool {
        assert!(self.0 != 2.0, "일부러 낸 것이다");
        false
    }
}

#[test]
fn a_crash_or_a_broken_number_becomes_silence() {
    static ENTRY: tunedora_sdk::abi::clap::entry::clap_plugin_entry = entry::<Trouble>();
    // SAFETY: sdk로 만든 것이라 CLAP의 약속을 지킨다
    let module = unsafe { Module::open(&ENTRY) }.unwrap();
    let plugin = module.create().unwrap();
    for (trouble, recovers) in [(1.0, false), (2.0, false), (3.0, true)] {
        assert!(plugin.set(&[(3, 0.0)]));
        let mut node = plugin.activate(48_000).unwrap();
        let mut play = |value: f64| {
            let mut audio = [[0.5f32; 2]; 64];
            let kind = EventKind::Param(value);
            node.process(&mut audio, &[NodeEvent { at: 0, id: 3, kind }]);
            assert!(audio.iter().flatten().all(|s| s.is_finite()));
            audio[10][0]
        };
        assert_eq!(play(0.0), 0.5);
        assert_eq!(play(trouble), 0.0);
        // 죽었던 것은 다시 켤 때까지 조용하다
        assert_eq!(play(0.0), if recovers { 0.5 } else { 0.0 });
    }
}
