#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod check;
pub mod edit;
mod extra;
mod file;
mod id;
pub mod limits;
mod notes;
mod ordered;
mod project;
mod table;

pub use extra::{Extra, Unknown};
pub use file::{Broken, FileError};
pub use id::{AssetId, ChannelId, ClipId, Id, InsertId, LaneId, NoteId, PatternId};
pub use notes::{Note, NoteList, NoteRef};
pub use ordered::Ordered;
pub use project::{
    Asset, AudioClip, Channel, Clip, ClipSource, Color, Insert, Lane, Params, Part, Pattern,
    PatternClip, Project, SampleSource, Signature, Source,
};
pub use table::{Cost, Table};
