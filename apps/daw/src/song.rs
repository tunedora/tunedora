//! 화면이 생기기 전까지 쓰는 작은 곡. 킥이 박마다 울리고 건반 채널이 하나 있다.

use tunedora_base::{Sample, Ticks};
use tunedora_command::{
    ChannelSet, Command, CommandError, Executor, NewNote, NewSource, Ref, TempId, Transaction,
    UserToken,
};
use tunedora_model::{Asset, AssetId, ChannelId, Project};
use tunedora_sampler::{PITCH, ROOT};

pub struct Demo {
    pub project: Project,
    pub kick: AssetId,
    /// 건반으로 치는 채널
    pub keys: ChannelId,
}

/// 컴퓨터 키보드의 Z가 내는 음. 여기서 킥이 원래 높이로 난다
pub const LIVE_KEY: u8 = 48;
/// 샘플러가 원래 높이로 내는 건반과의 차이
const LIVE_PITCH: f64 = ROOT as f64 - LIVE_KEY as f64;
const BEATS: u64 = 1_000_000;

pub fn demo(bpm: f64, kick: &Sample) -> Result<Demo, CommandError> {
    let [asset, drum, keys, beat, lane, clip] = [0, 1, 2, 3, 4, 5].map(TempId);
    let name = String::from;
    let commands = vec![
        Command::SetTempo(bpm),
        Command::AddAsset {
            temp: asset,
            asset: Asset {
                name: "Kick".into(),
                path: "Kick".into(),
                hash: [0; 32], // 이 곡은 저장하지 않는다
                frames: kick.frames.len() as u64,
                rate: kick.rate,
                channels: 2,
                extra: Default::default(),
            },
        },
        Command::AddChannel {
            temp: drum,
            name: name("Kick"),
            at: None,
        },
        Command::SetChannel {
            id: Ref::New(drum),
            set: ChannelSet::Sample(Ref::New(asset)),
        },
        Command::AddChannel {
            temp: keys,
            name: name("Keys"),
            at: None,
        },
        Command::SetChannel {
            id: Ref::New(keys),
            set: ChannelSet::Sample(Ref::New(asset)),
        },
        Command::SetChannel {
            id: Ref::New(keys),
            set: ChannelSet::Param {
                id: PITCH,
                value: LIVE_PITCH,
            },
        },
        Command::AddPattern {
            temp: beat,
            name: name("Beat"),
            len: Ticks::beats(1),
            at: None,
        },
        Command::EditNotes {
            pattern: Ref::New(beat),
            channel: Ref::New(drum),
            remove: vec![],
            add: vec![NewNote {
                id: None,
                at: Ticks::ZERO,
                len: Ticks(Ticks::beats(1).0 / 2),
                key: 60,
                vel: 1.0,
                muted: false,
            }],
        },
        Command::AddLane {
            temp: lane,
            name: name("Beat"),
            at: None,
        },
        Command::AddClip {
            temp: clip,
            lane: Ref::New(lane),
            at: Ticks::ZERO,
            source: NewSource::Pattern {
                pattern: Ref::New(beat),
                from: Ticks::ZERO,
                len: Ticks::beats(BEATS),
            },
        },
    ];
    let mut executor = Executor::new(Project::new());
    let user = UserToken::issue();
    let label = name("Demo");
    let transaction = Transaction { label, commands };
    let done = user
        .map(|user| executor.commit(&user, transaction))
        .transpose()?;
    let id = |temp| done.as_ref().and_then(|d| d.id(temp));
    Ok(Demo {
        kick: id(asset).unwrap_or(AssetId(0)),
        keys: done
            .as_ref()
            .and_then(|d| d.id(keys))
            .unwrap_or(ChannelId(0)),
        project: executor.project().clone(),
    })
}
