#![doc = include_str!("../README.md")]

mod flicks;
pub mod hist;
pub mod midi;
pub mod ring;
pub mod rt;
mod sample;
mod ticks;
mod time;

pub use flicks::{FLICKS_PER_SECOND, Flicks};
pub use sample::Sample;
pub use ticks::{TICKS_PER_BEAT, Tempo, Ticks};
pub use time::Qpc;
