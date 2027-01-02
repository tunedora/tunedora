#![doc = include_str!("../README.md")]

pub mod beat;
mod core;
pub mod device;
mod meter;
mod notes;
mod player;
mod ramp;

pub use crate::core::{
    BlockRecord, BlockTime, ControlMsg, EngineCore, MAX_BLOCK, Plan, PlanNote, Setup, Stats,
    TransportCmd,
};
pub use meter::MeterBoard;
pub use player::Playback;
