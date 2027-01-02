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
mod render;
mod snapshot;
mod voice;

pub use crate::core::{BlockRecord, BlockTime, ControlMsg, Drag, EngineCore, Stats, TransportCmd};
pub use conductor::{Conductor, MakeInstrument, at_rate};
pub use meter::MeterBoard;
pub use node::{EventKind, MAX_BLOCK, MAX_EVENTS, NodeEvent, Plugged, RtProcessor};
pub use render::{MissingSound, Render};
pub use snapshot::PlayMode;
