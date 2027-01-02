#![doc = include_str!("../README.md")]
#![cfg(windows)]

pub mod audio;
pub mod console;
pub mod event;
pub mod file;
pub mod library;
pub mod midi;
pub mod recovery;
pub mod screen;
pub mod thread;
mod time;

pub use time::now;
