#![doc = include_str!("../README.md")]

mod read;
mod song;

pub use read::{ReadError, read_bytes, read_file};
pub use song::{Song, SongError};
