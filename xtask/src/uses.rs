//! 정해진 크레이트에서만 써야 하는 것을 다른 곳에서 쓰는지 소스를 훑어 본다.
//!
//! 흘러가는 것을 막는 장치이지 작정하고 피하는 것을 막는 장치가 아니다.
//! `use tunedora_model as m`처럼 이름을 바꿔 가져오면 놓친다.

use crate::deps::Krate;
use std::path::{Path, PathBuf};
use std::{fs, io};

const EDIT_USERS: [&str; 2] = ["model", "command"];
/// `command`는 정의하고 시험하는 곳, `apps/daw`는 실제로 발급하는 곳이다
const TOKEN_USERS: [&str; 2] = ["command", "apps/daw"];

#[derive(Debug, PartialEq)]
pub enum Misuse {
    Item {
        item: &'static str,
        allowed: &'static [&'static str],
    },
    Glob,
}

pub fn check(crates: &[Krate]) -> io::Result<Vec<(PathBuf, Misuse)>> {
    let mut found = Vec::new();
    // 이 파일의 시험에 금지된 표현이 글로 들어 있어서 자기 자신은 보지 않는다
    for k in crates.iter().filter(|k| k.name != "xtask") {
        let mut files = Vec::new();
        for sub in ["src", "tests", "benches", "examples"] {
            rust_files(&k.dir.join(sub), &mut files)?;
        }
        for file in files {
            let source = fs::read_to_string(&file)?;
            found.extend(
                scan(&k.name, &source)
                    .into_iter()
                    .map(|m| (file.clone(), m)),
            );
        }
    }
    Ok(found)
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            rust_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn scan(krate: &str, source: &str) -> Vec<Misuse> {
    let code = squeeze(source);
    let mut found = Vec::new();
    if !EDIT_USERS.contains(&krate) {
        let items: Vec<&str> = code
            .split("tunedora_model::")
            .skip(1)
            .flat_map(first_names)
            .collect();
        if items.contains(&"edit") {
            found.push(Misuse::Item {
                item: "model::edit",
                allowed: &EDIT_USERS,
            });
        }
        if items.contains(&"*") {
            found.push(Misuse::Glob);
        }
    }
    if !TOKEN_USERS.contains(&krate) && code.contains("UserToken::issue") {
        found.push(Misuse::Item {
            item: "UserToken::issue",
            allowed: &TOKEN_USERS,
        });
    }
    found
}

fn in_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// 줄 주석을 지우고 공백은 이름과 이름 사이에만 하나 남긴다.
/// 그러면 여러 줄로 쓴 `use tunedora_model::{ a, edit }`도 한 덩어리로 볼 수 있다.
fn squeeze(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let words = source
        .lines()
        .flat_map(|l| l.split("//").next().unwrap_or("").split_whitespace());
    for word in words {
        if out.ends_with(in_name) && word.starts_with(in_name) {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// 경로 바로 뒤에 오는 이름. `{a,b::c,d}`면 `a`, `b`, `d`다.
fn first_names(rest: &str) -> Vec<&str> {
    let Some(group) = rest.strip_prefix('{') else {
        return vec![head(rest)];
    };
    let (mut depth, mut start, mut names) = (0, 0, Vec::new());
    for (i, c) in group.char_indices() {
        match c {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            ',' | '}' if depth == 0 => {
                names.push(head(&group[start..i]));
                start = i + 1;
                if c == '}' {
                    break;
                }
            }
            _ => {}
        }
    }
    names
}

fn head(s: &str) -> &str {
    if s.starts_with('*') {
        return "*";
    }
    let end = s.find(|c| !in_name(c)).unwrap_or(s.len());
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDIT: Misuse = Misuse::Item {
        item: "model::edit",
        allowed: &EDIT_USERS,
    };

    #[test]
    fn edit_is_only_for_command() {
        let source = "use tunedora_model::edit;";
        assert_eq!(scan("ui", source), [EDIT]);
        assert_eq!(scan("command", source), []);
        assert_eq!(scan("ui", "use tunedora_model::edit as e;"), [EDIT]);
    }

    #[test]
    fn grouped_imports_are_seen() {
        let source = "use tunedora_model::{\n    Project,\n    edit::{self, add},\n};";
        assert_eq!(scan("ai", source), [EDIT]);
        assert_eq!(
            scan("ai", "use tunedora_model::{Project, view::edit};"),
            [],
            "다른 모듈 안의 같은 이름은 상관없다"
        );
    }

    #[test]
    fn whole_path_calls_are_seen() {
        assert_eq!(scan("ui", "tunedora_model::edit::add(p);"), [EDIT]);
        assert_eq!(scan("ui", "tunedora_model::edited();"), []);
    }

    #[test]
    fn glob_imports_hide_edit() {
        assert_eq!(scan("ui", "use tunedora_model::*;"), [Misuse::Glob]);
        assert_eq!(scan("ui", "use tunedora_model::{*};"), [Misuse::Glob]);
    }

    #[test]
    fn comments_do_not_count() {
        assert_eq!(scan("ui", "// tunedora_model::edit는 못 쓴다"), []);
    }

    #[test]
    fn token_is_issued_by_the_app() {
        let source = "let t = UserToken::issue();";
        assert_eq!(scan("ai", source).len(), 1);
        assert_eq!(scan("apps/daw", source), []);
    }
}
