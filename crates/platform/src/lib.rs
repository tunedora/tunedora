#![doc = include_str!("../README.md")]
#![cfg(windows)]

pub mod audio;
pub mod console;
pub mod event;
pub mod midi;
pub mod thread;
mod time;

pub use time::now;
