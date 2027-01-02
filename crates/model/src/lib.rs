#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub mod edit;
mod id;
mod notes;
mod ordered;
mod project;
mod table;

pub use id::{AssetId, ChannelId, ClipId, Id, InsertId, LaneId, NoteId, PatternId};
pub use notes::{Note, NoteList, NoteRef};
pub use ordered::Ordered;
pub use project::{
    Asset, AudioClip, Channel, Clip, ClipSource, Color, Insert, Lane, Part, Pattern, PatternClip,
    Project, Signature, Source,
};
pub use table::{Cost, Table};
