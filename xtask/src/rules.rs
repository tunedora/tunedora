//! `docs/architecture.md`의 의존 표를 읽는다. 규칙을 코드에 다시 적지 않으려고 문서를 그대로 쓴다.

#[derive(Clone, Debug, PartialEq)]
pub enum Allow {
    All,
    Only(Vec<String>),
}

/// 표의 한 줄. 이름 끝의 `/*`는 그 폴더 바로 아래 전부를 뜻한다.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub names: Vec<String>,
    pub allow: Allow,
}

/// 배포하지 않는 도구와 시험용 크레이트. 문서에서 표의 예외로 적은 것이다.
const EXCEPTIONS: [(&str, &[&str]); 2] = [
    ("xtask", &["plugin/abi"]),
    ("tests/test-vst3", &["base", "plugin/vst3-host"]),
];

pub fn is_exception(name: &str) -> bool {
    EXCEPTIONS.iter().any(|(n, _)| *n == name)
}

#[derive(Debug, PartialEq)]
pub enum Broken {
    NoTable,
    Row(String),
}

/// "## 의존 규칙" 절의 첫 표를 읽는다.
///
/// 칸에 설명이 섞이면 읽지 않고 실패한다. "없음. `platform`도 안 된다"에서 이름만 뽑으면
/// 금지하려고 적은 것이 허용이 된다.
pub fn parse(markdown: &str) -> Result<Vec<Rule>, Broken> {
    let mut rules = markdown
        .split("\n## 의존 규칙")
        .nth(1)
        .and_then(|s| s.split("\n## ").next())
        .unwrap_or("")
        .lines()
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .skip(2) // 머리글과 구분선
        .map(|l| row(l).ok_or_else(|| Broken::Row(l.to_owned())))
        .collect::<Result<Vec<Rule>, Broken>>()?;
    if rules.is_empty() {
        return Err(Broken::NoTable);
    }
    rules.extend(EXCEPTIONS.iter().map(|(name, allow)| Rule {
        names: vec![name.to_string()],
        allow: Allow::Only(allow.iter().map(|s| s.to_string()).collect()),
    }));
    Ok(rules)
}

pub fn matches(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix("/*") {
        Some(dir) => name
            .strip_prefix(dir)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|rest| !rest.contains('/')),
        None => pattern == name,
    }
}

fn row(line: &str) -> Option<Rule> {
    let line = line.trim_end().strip_prefix('|')?.strip_suffix('|')?;
    let (names, allow) = line.split_once('|')?;
    Some(Rule {
        names: names_in(names)?,
        allow: match allow.trim() {
            "전부" => Allow::All,
            "없음" => Allow::Only(Vec::new()),
            list => Allow::Only(names_in(list)?),
        },
    })
}

/// 쉼표로 나눈 이름 목록. 이름은 백틱으로 감싸고 뒤에 `(읽기)`만 붙일 수 있다.
fn names_in(cell: &str) -> Option<Vec<String>> {
    cell.split(',')
        .map(|part| {
            let part = part.trim();
            let name = part.strip_suffix("(읽기)").unwrap_or(part);
            let name = name.strip_prefix('`')?.strip_suffix('`')?;
            let plain = |c: char| c.is_ascii_alphanumeric() || "-_/*".contains(c);
            (!name.is_empty() && name.chars().all(plain)).then(|| name.to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "\
# 구조

## 의존 규칙

| 크레이트 | 의존해도 되는 워크스페이스 크레이트 |
|---|---|
| `base`, `dsp` | 없음 |
| `engine` | `base`, `model`(읽기) |
| `plugins/*` | `dsp` |
| `apps/daw` | 전부 |

## 다음 절

| `ghost` | `base` |
";

    #[test]
    fn reads_only_the_first_table_of_the_section() {
        let rules = parse(DOC).unwrap();
        assert_eq!(rules[0].names, ["base", "dsp"]);
        assert_eq!(rules[0].allow, Allow::Only(vec![]));
        assert_eq!(
            rules[1].allow,
            Allow::Only(vec!["base".into(), "model".into()])
        );
        assert_eq!(rules[3].allow, Allow::All);
        assert!(!rules.iter().any(|r| r.names.contains(&"ghost".to_string())));
    }

    #[test]
    fn missing_table_is_an_error() {
        let none = Err(Broken::NoTable);
        assert_eq!(parse("# 구조\n\n## 다른 절\n"), none);
        assert_eq!(parse("# 구조\n\n## 의존 규칙\n\n글만 있다\n"), none);
    }

    #[test]
    fn words_in_a_cell_never_become_permission() {
        for cell in [
            "없음. `platform`도 안 된다",
            "전부(`ai` 제외)",
            "전부. 조립은 여기서만 한다",
            "`base` `dsp`",
            "`base`, `ai` 빼고",
            "`base`,",
            "",
        ] {
            let line = format!("| `engine` | {cell} |");
            let doc = format!("\n## 의존 규칙\n\n| 이름 | 허용 |\n|---|---|\n{line}\n");
            assert_eq!(parse(&doc), Err(Broken::Row(line)), "{cell}");
        }
    }

    #[test]
    fn star_covers_one_level() {
        assert!(matches("plugins/*", "plugins/sampler"));
        assert!(!matches("plugins/*", "plugins/a/b"));
        assert!(!matches("plugins/*", "plugins"));
        assert!(!matches("plugins/*", "plugins-extra/a"));
    }
}
