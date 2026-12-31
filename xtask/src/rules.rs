//! `docs/architecture.md`의 의존 표를 읽는다. 규칙을 코드에 다시 적지 않으려고 문서를 그대로 쓴다.

#[derive(Debug, PartialEq)]
pub enum Allow {
    All,
    Only(Vec<String>),
}

/// 표의 한 줄. 이름 끝의 `/*`는 그 폴더 바로 아래 전부를 뜻한다.
#[derive(Debug, PartialEq)]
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

/// "## 의존 규칙" 절의 첫 표를 읽는다. 표가 없으면 `None`이다.
pub fn parse(markdown: &str) -> Option<Vec<Rule>> {
    let section = markdown.split("\n## 의존 규칙").nth(1)?;
    let section = section.split("\n## ").next()?;
    let mut rules: Vec<Rule> = section
        .lines()
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .skip(2) // 머리글과 구분선
        .filter_map(|l| {
            let mut cells = l.trim_matches('|').split('|');
            let names = in_backticks(cells.next()?);
            let cell = cells.next()?.trim();
            let allow = if cell.starts_with("전부") {
                Allow::All
            } else {
                Allow::Only(in_backticks(cell))
            };
            Some(Rule { names, allow })
        })
        .collect();
    if rules.is_empty() {
        return None;
    }
    rules.extend(EXCEPTIONS.iter().map(|(name, allow)| Rule {
        names: vec![name.to_string()],
        allow: Allow::Only(allow.iter().map(|s| s.to_string()).collect()),
    }));
    Some(rules)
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

fn in_backticks(cell: &str) -> Vec<String> {
    cell.split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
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
| `apps/daw` | 전부. 조립은 여기서만 한다 |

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
    fn missing_table_is_none() {
        assert_eq!(parse("# 구조\n\n## 다른 절\n"), None);
        assert_eq!(parse("# 구조\n\n## 의존 규칙\n\n글만 있다\n"), None);
    }

    #[test]
    fn star_covers_one_level() {
        assert!(matches("plugins/*", "plugins/sampler"));
        assert!(!matches("plugins/*", "plugins/a/b"));
        assert!(!matches("plugins/*", "plugins"));
        assert!(!matches("plugins/*", "plugins-extra/a"));
    }
}
