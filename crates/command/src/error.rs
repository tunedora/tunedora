use crate::TempId;
use std::{error, fmt};
use tunedora_model::limits::OutOfRange;
use tunedora_model::{InsertId, NoteRef};

/// 묶음을 적용하지 못한 까닭. 곡은 그대로다
#[derive(Clone, Debug, PartialEq)]
pub struct CommandError {
    /// 몇 번째 명령인가. 0부터 센다
    pub command: usize,
    pub fault: Fault,
}

/// AI도 읽고 고칠 수 있게 값으로 돌려준다
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    UnknownId {
        kind: &'static str,
        id: u64,
    },
    /// 아직 만들지 않았거나 다른 종류의 것이다
    UnknownTemp {
        kind: &'static str,
        temp: TempId,
    },
    TempUsedTwice(TempId),
    UnknownNote(NoteRef),
    /// 빼지 않은 번호로 넣거나 한 번호로 두 번 넣었다
    NoteIdInUse(u64),
    OutOfRange {
        what: &'static str,
        min: f64,
        max: f64,
        got: f64,
    },
    /// 소리가 되돌아온다. 마지막에 처음 것이 다시 나온다
    WouldCycle {
        path: Vec<InsertId>,
    },
    /// 마스터에는 할 수 없다
    Master,
    /// 샘플을 끼우지 않은 채널은 줄에 놓을 수 없다
    NoSample,
    /// 이 종류의 클립에는 없는 칸이다
    WrongClip,
}

impl From<OutOfRange> for Fault {
    fn from(o: OutOfRange) -> Self {
        Self::OutOfRange {
            what: o.what,
            min: o.min,
            max: o.max,
            got: o.got,
        }
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "command {}: {:?}", self.command, self.fault)
    }
}

impl error::Error for CommandError {}
