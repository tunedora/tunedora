use crate::apply::Apply;
use crate::{CommandError, TempId, Transaction, UserToken};
use std::collections::{HashMap, VecDeque};
use tunedora_model::edit::restore;
use tunedora_model::{Cost, Id, NoteId, Project};

/// 되돌리기를 이만큼까지 보관한다 `[측정]`
const MAX_STEPS: usize = 500;
const MAX_BYTES: usize = 256 << 20;

/// 곡을 바꾸는 하나뿐인 길
pub struct Executor {
    project: Project,
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    /// `undo`가 붙잡고 있는 메모리
    held: usize,
}

/// 바꾸기 전이나 되돌리기 전의 곡
struct Step {
    label: String,
    project: Project,
    cost: usize,
}

/// 묶음을 적용한 결과
#[derive(Debug)]
pub struct Done {
    pub rev: u64,
    /// 새로 넣은 노트의 번호. 넣은 차례대로다
    pub notes: Vec<NoteId>,
    made: HashMap<TempId, (&'static str, u64)>,
}

impl Done {
    /// 임시 이름으로 만든 것의 실제 번호. 종류가 다르면 없다
    pub fn id<K: Id>(&self, temp: TempId) -> Option<K> {
        let (kind, id) = self.made.get(&temp)?;
        (*kind == K::KIND).then(|| K::new(*id))
    }
}

impl Executor {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            undo: VecDeque::new(),
            redo: Vec::new(),
            held: 0,
        }
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// 묶음을 모두 적용한다. 하나라도 안 되면 곡은 그대로다.
    ///
    /// 바뀐 것이 없으면 되돌릴 일로 남기지 않는다.
    pub fn commit(&mut self, _: &UserToken, t: Transaction) -> Result<Done, CommandError> {
        let mut apply = Apply::new(&self.project);
        for (command, c) in t.commands.into_iter().enumerate() {
            apply
                .run(c)
                .map_err(|fault| CommandError { command, fault })?;
        }
        let after = apply.draft.finish();
        if after == self.project {
            // 제자리에 놓은 노브 때문에 되돌린 것을 잃으면 안 된다
            return Ok(Done {
                rev: self.project.rev(),
                notes: Vec::new(),
                made: HashMap::new(),
            });
        }
        let before = std::mem::replace(&mut self.project, after);
        self.redo.clear();
        self.remember(t.label, before);
        Ok(Done {
            rev: self.project.rev(),
            notes: apply.notes,
            made: apply.made,
        })
    }

    /// 마지막에 한 일을 되돌리고 그 이름을 돌려준다
    pub fn undo(&mut self, _: &UserToken) -> Option<String> {
        let step = self.undo.pop_back()?;
        self.held -= step.cost;
        let back = restore(&self.project, &step.project);
        let project = std::mem::replace(&mut self.project, back);
        self.redo.push(Step {
            label: step.label.clone(),
            project,
            cost: 0,
        });
        Some(step.label)
    }

    /// 되돌린 것을 다시 한다
    pub fn redo(&mut self, _: &UserToken) -> Option<String> {
        let step = self.redo.pop()?;
        let forward = restore(&self.project, &step.project);
        let before = std::mem::replace(&mut self.project, forward);
        self.remember(step.label.clone(), before);
        Some(step.label)
    }

    /// 되돌릴 일의 이름. 가장 나중에 한 것부터다
    pub fn undo_labels(&self) -> impl Iterator<Item = &str> {
        self.undo.iter().rev().map(|s| s.label.as_str())
    }

    pub fn redo_labels(&self) -> impl Iterator<Item = &str> {
        self.redo.iter().rev().map(|s| s.label.as_str())
    }

    fn remember(&mut self, label: String, before: Project) {
        let cost = before.beyond(Some(&self.project));
        self.held += cost;
        self.undo.push_back(Step {
            label,
            project: before,
            cost,
        });
        // 방금 한 일은 아무리 커도 되돌릴 수 있어야 한다
        while self.undo.len() > MAX_STEPS || (self.held > MAX_BYTES && self.undo.len() > 1) {
            let Some(old) = self.undo.pop_front() else {
                break;
            };
            self.held -= old.cost;
        }
    }
}
