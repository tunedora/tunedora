#![doc = include_str!("../README.md")]
#![cfg(windows)]

pub mod audio;
pub mod event;
pub mod thread;
mod time;

pub use time::now;
