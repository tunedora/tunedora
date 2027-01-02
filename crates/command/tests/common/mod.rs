#![allow(dead_code)]

use std::sync::OnceLock;
use tunedora_base::Ticks;
use tunedora_command::{
    Command, CommandError, Done, Executor, NewNote, TempId, Transaction, UserToken,
};
use tunedora_model::{Asset, NoteId, Project};

pub fn user() -> &'static UserToken {
    static USER: OnceLock<UserToken> = OnceLock::new();
    USER.get_or_init(|| UserToken::issue().unwrap())
}

pub fn executor() -> Executor {
    Executor::new(Project::new())
}

pub fn run(e: &mut Executor, commands: Vec<Command>) -> Result<Done, CommandError> {
    let label = "test".into();
    e.commit(user(), Transaction { label, commands })
}

pub const A: TempId = TempId(1);
pub const B: TempId = TempId(2);
pub const C: TempId = TempId(3);
pub const D: TempId = TempId(4);

pub fn asset(name: &str) -> Asset {
    Asset {
        name: name.into(),
        path: format!("C:/samples/{name}.wav").into(),
        hash: std::array::from_fn(|n| *name.as_bytes().get(n).unwrap_or(&0)),
        frames: 20_000,
        rate: 44_100,
        channels: 2,
        extra: Default::default(),
    }
}

pub fn note(id: Option<NoteId>, at: u64, key: u8) -> NewNote {
    NewNote {
        id,
        at: Ticks(at),
        len: Ticks(100),
        key,
        vel: 0.8,
        muted: false,
    }
}
