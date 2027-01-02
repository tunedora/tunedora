#![doc = include_str!("../README.md")]

mod read;

pub use read::{ReadError, read_bytes, read_file};
