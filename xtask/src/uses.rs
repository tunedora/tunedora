//! 정해진 크레이트에서만 써야 하는 것을 다른 곳에서 쓰는지 소스를 훑어 본다.
//!
//! 흘러가는 것을 막는 장치이지 작정하고 피하는 것을 막는 장치가 아니다.
//! 매크로가 만들어 낸 경로와, 다른 타입 이름을 거친 호출은 놓친다.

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
    /// 이름을 바꿔 가져오면 아래 검사들이 찾지 못한다
    Alias(&'static str),
    Reexport,
}

pub fn check(crates: &[Krate]) -> io::Result<Vec<(PathBuf, Misuse)>> {
    let mut found = Vec::new();
    // 이 파일의 시험에 금지된 표현이 글로 들어 있어서 자기 자신은 보지 않는다
    for k in crates.iter().filter(|k| k.name != "xtask") {
        let mut files = Vec::new();
        rust_files(&k.dir, &mut files)?;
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
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            if path.ends_with("target") {
                continue;
            }
            rust_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn scan(krate: &str, source: &str) -> Vec<Misuse> {
    let code = squeeze(&code_only(source));
    let mut found = Vec::new();
    // 허용된 크레이트가 다시 공개하면 누구나 쓸 수 있게 된다
    if code
        .split("pub use tunedora_model::")
        .skip(1)
        .flat_map(first_names)
        .any(|n| n == "edit" || n == "*")
    {
        found.push(Misuse::Reexport);
    }
    if !EDIT_USERS.contains(&krate) {
        if code.contains("tunedora_model as ")
            || code.contains("{self as ")
            || code.contains(",self as ")
        {
            found.push(Misuse::Alias("tunedora_model"));
        }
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
    if !TOKEN_USERS.contains(&krate) {
        if code.contains("UserToken::issue") || code.contains("UserToken>::issue") {
            found.push(Misuse::Item {
                item: "UserToken::issue",
                allowed: &TOKEN_USERS,
            });
        }
        if code.contains("UserToken as ") {
            found.push(Misuse::Alias("UserToken"));
        }
    }
    found
}

fn in_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// 주석은 공백으로, 문자열은 빈 문자열로 바꾼다. 문자열 안의 `//`를 주석으로 보면
/// 그 뒤의 진짜 코드를 놓치고, 주석 안의 글을 코드로 보면 없는 위반을 찾는다.
fn code_only(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(c) = rest.chars().next() {
        let skip = if rest.starts_with("//") {
            out.push(' ');
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            out.push(' ');
            block_comment(rest)
        } else if let Some(len) = raw_string(rest).filter(|_| !out.ends_with(in_name)) {
            out.push_str("\"\"");
            len
        } else if c == '"' {
            out.push_str("\"\"");
            1 + quoted(&rest[1..], '"')
        } else if let Some(len) = char_literal(rest) {
            out.push_str("' '");
            len
        } else {
            out.push(c);
            c.len_utf8()
        };
        rest = &rest[skip..];
    }
    out
}

/// 겹친 주석까지 포함한 길이
fn block_comment(s: &str) -> usize {
    let (mut depth, mut at) = (0, 0);
    while at < s.len() {
        if s[at..].starts_with("/*") {
            depth += 1;
            at += 2;
        } else if s[at..].starts_with("*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                break;
            }
        } else {
            at += s[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    at
}

/// `r"…"`, `r#"…"#`, `br"…"`의 길이
fn raw_string(s: &str) -> Option<usize> {
    let body = s.trim_start_matches(['b', 'c']).strip_prefix('r')?;
    let text = body.trim_start_matches('#');
    let close = format!("\"{}", "#".repeat(body.len() - text.len()));
    let text = text.strip_prefix('"')?;
    let end = text.find(&close).map_or(text.len(), |i| i + close.len());
    Some(s.len() - text.len() + end)
}

/// 여는 따옴표 뒤부터 닫는 따옴표까지의 길이
fn quoted(s: &str, quote: char) -> usize {
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            _ if c == quote => return i + c.len_utf8(),
            _ => {}
        }
    }
    s.len()
}

/// `'a'`와 `'\n'`은 글자이고 `'a`는 수명이다
fn char_literal(s: &str) -> Option<usize> {
    let body = s.strip_prefix('\'')?;
    let first = body.chars().next()?;
    if first == '\\' {
        return Some(1 + quoted(body, '\''));
    }
    body[first.len_utf8()..]
        .starts_with('\'')
        .then(|| 2 + first.len_utf8())
}

/// 공백은 이름과 이름 사이에만 하나 남긴다.
/// 그러면 여러 줄로 쓴 `use tunedora_model::{ a, edit }`도 한 덩어리로 볼 수 있다.
fn squeeze(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for word in source.split_whitespace() {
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
        assert_eq!(scan("ui", "/* /* */ tunedora_model::edit */"), []);
        assert_eq!(
            scan("ui", "use tunedora_model::{Project, /* x */ edit};"),
            [EDIT]
        );
    }

    #[test]
    fn strings_neither_hide_nor_count() {
        for source in [
            r#"f("https://a", tunedora_model::edit::add(p));"#,
            r#"f("\"//", tunedora_model::edit::add(p));"#,
            r##"f(r#"" // "#, tunedora_model::edit::add(p));"##,
            r#"f('"', tunedora_model::edit::add(p), '"');"#,
            r#"fn f<'a>(x: &'a str) { tunedora_model::edit::add(x) }"#,
        ] {
            assert_eq!(scan("ui", source), [EDIT], "{source}");
        }
        assert_eq!(scan("ui", r#"f("tunedora_model::edit");"#), []);
    }

    #[test]
    fn renaming_an_import_is_not_a_way_around() {
        for source in [
            "use tunedora_model as m;",
            "use tunedora_model::{self as m};",
            "use tunedora_model::{Project, self as m};",
        ] {
            assert_eq!(scan("ui", source), [Misuse::Alias("tunedora_model")]);
        }
        assert_eq!(
            scan("ui", "use tunedora_command::UserToken as Token;"),
            [Misuse::Alias("UserToken")]
        );
        assert_eq!(scan("ai", "<UserToken>::issue();").len(), 1);
        assert_eq!(scan("ui", "use tunedora_model::Project as P;"), []);
    }

    #[test]
    fn even_command_cannot_hand_edit_out() {
        for source in [
            "pub use tunedora_model::edit;",
            "pub use tunedora_model::{Project, edit};",
            "pub use tunedora_model::*;",
        ] {
            assert_eq!(scan("command", source), [Misuse::Reexport]);
        }
        assert_eq!(scan("command", "pub use tunedora_model::Project;"), []);
    }

    #[test]
    fn token_is_issued_by_the_app() {
        let source = "let t = UserToken::issue();";
        assert_eq!(scan("ai", source).len(), 1);
        assert_eq!(scan("apps/daw", source), []);
    }
}
