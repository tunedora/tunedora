#![doc = include_str!("../README.md")]

mod batch;
pub mod beat;
mod conductor;
mod core;
pub mod device;
mod edge;
mod meter;
mod node;
mod notes;
mod ramp;
mod render;
mod sample_player;
mod snapshot;
mod voice;

pub use crate::core::{
    BlockRecord, BlockTime, ControlMsg, DragLevels, EngineCore, Stats, TransportCmd,
};
pub use conductor::{Conductor, MakeInstrument, at_rate};
pub use meter::MeterBoard;
pub use node::{MAX_BLOCK, NoteEvent, NoteKind, RtProcessor};
pub use render::{MissingSound, Render};
pub use sample_player::{Playback, SamplePlayer};
pub use snapshot::PlayMode;
