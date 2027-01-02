#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod kernel;
mod ramp;
mod resample;
mod sinc;

pub use ramp::{Ramp, fade_frames};
pub use resample::resample;
pub use sinc::Sinc;
