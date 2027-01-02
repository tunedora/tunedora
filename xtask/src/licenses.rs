//! 쓰는 크레이트의 라이선스가 튠도라(GPL-3.0-or-later)와 함께 배포해도 되는 것인지 본다.

use serde_json::Value;
use std::collections::HashMap;

/// 함께 배포해도 되는 것. 더할 때는 전문을 읽고 `docs/decisions.md`에 까닭을 적는다.
///
/// MPL-2.0은 "Incompatible With Secondary Licenses"라고 적힌 파일이 없을 때만 된다.
const WITH_GPL: [&str; 10] = [
    "MIT",
    "MIT-0",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "Unicode-3.0",
    "CC0-1.0",
    "MPL-2.0",
];

/// 규격 크레이트는 MIT로 내놓으므로, 기대는 것도 조건이 그만큼 가벼워야 한다
const WITH_MIT: [&str; 7] = [
    "MIT",
    "MIT-0",
    "Apache-2.0",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "CC0-1.0",
];

const ABI: &str = "tunedora-abi";

#[derive(Debug, PartialEq)]
pub enum Problem {
    Unknown {
        krate: String,
        license: String,
    },
    Missing(String),
    /// 규격 크레이트가 더 까다로운 것에 기댄다
    Abi {
        krate: String,
        license: String,
    },
}

/// 본 크레이트의 수와 걸린 것. `cargo metadata`의 모양이 다르면 없다
pub fn check(metadata: &Value) -> Option<(usize, Vec<Problem>)> {
    let packages = metadata["packages"].as_array()?;
    let mut problems = Vec::new();
    let mut outside = HashMap::new();
    for p in packages.iter().filter(|p| !p["source"].is_null()) {
        let krate = format!("{} {}", p["name"].as_str()?, p["version"].as_str()?);
        let Some(license) = p["license"].as_str() else {
            problems.push(Problem::Missing(krate));
            continue;
        };
        if !fits(license, &WITH_GPL) {
            let (krate, license) = (krate.clone(), license.to_owned());
            problems.push(Problem::Unknown { krate, license });
        }
        outside.insert(p["id"].as_str()?, (krate, license.to_owned()));
    }
    let count = outside.len();
    for id in beneath(metadata, ABI)? {
        if let Some((krate, license)) = outside.remove(id.as_str())
            && !fits(&license, &WITH_MIT)
        {
            problems.push(Problem::Abi { krate, license });
        }
    }
    Some((count, problems))
}

/// 이 크레이트가 기대는 것 모두. 기대는 것이 또 기대는 것까지다
fn beneath(metadata: &Value, name: &str) -> Option<Vec<String>> {
    let nodes = metadata["resolve"]["nodes"].as_array()?;
    let packages = metadata["packages"].as_array()?;
    let start = packages.iter().find(|p| p["name"] == name)?["id"].as_str()?;
    let (mut seen, mut next) = (vec![], vec![start.to_owned()]);
    while let Some(id) = next.pop() {
        let node = nodes.iter().find(|n| n["id"] == *id)?;
        for d in node["dependencies"].as_array()? {
            let d = d.as_str()?.to_owned();
            if !seen.contains(&d) {
                next.push(d.clone());
                seen.push(d);
            }
        }
    }
    Some(seen)
}

/// `(MIT OR Apache-2.0) AND Unicode-3.0` 같은 글을 읽는다. OR는 하나만, AND는 모두 되어야 한다.
/// 읽을 수 없는 것은 안 되는 것으로 친다
fn fits(license: &str, allowed: &[&str]) -> bool {
    // 옛 크레이트는 OR 대신 빗금을 쓴다
    let text = license.replace('/', " OR ");
    let text = text.replace('(', " ( ").replace(')', " ) ");
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut rest = &words[..];
    any(&mut rest, allowed) == Some(true) && rest.is_empty()
}

fn any(words: &mut &[&str], allowed: &[&str]) -> Option<bool> {
    let mut good = all(words, allowed)?;
    while let Some(("OR", rest)) = words.split_first().map(|(w, r)| (*w, r)) {
        *words = rest;
        good |= all(words, allowed)?;
    }
    Some(good)
}

fn all(words: &mut &[&str], allowed: &[&str]) -> Option<bool> {
    let mut good = one(words, allowed)?;
    while let Some(("AND", rest)) = words.split_first().map(|(w, r)| (*w, r)) {
        *words = rest;
        good &= one(words, allowed)?;
    }
    Some(good)
}

fn one(words: &mut &[&str], allowed: &[&str]) -> Option<bool> {
    let (first, rest) = words.split_first()?;
    *words = rest;
    if *first != "(" {
        return Some(allowed.contains(first));
    }
    let good = any(words, allowed)?;
    let (close, rest) = words.split_first()?;
    *words = rest;
    (*close == ")").then_some(good)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn one_good_choice_is_enough_but_every_part_counts() {
        for good in [
            "MIT",
            "MIT/Apache-2.0",
            "GPL-2.0-only OR MIT",
            "(MIT OR Apache-2.0) AND Unicode-3.0",
            "MPL-2.0",
        ] {
            assert!(fits(good, &WITH_GPL), "{good}");
        }
        for bad in [
            "",
            "GPL-2.0-only",
            "MIT AND SSPL-1.0",
            "(MIT OR Apache-2.0",
            "MIT OR",
            "MIT Apache-2.0",
            "CC-BY-NC-4.0",
        ] {
            assert!(!fits(bad, &WITH_GPL), "{bad}");
        }
    }

    #[test]
    fn only_outside_crates_are_judged_and_the_abi_is_judged_harder() {
        let outside = |name: &str, license: Value| json!({"id": name, "name": name, "version": "1", "source": "registry", "license": license});
        let ours = |name: &str| json!({"id": name, "name": name, "version": "0", "source": null, "license": "GPL-3.0-or-later"});
        let node = |id: &str, to: &[&str]| json!({"id": id, "dependencies": to});
        let metadata = json!({
            "packages": [
                ours("tunedora"), ours("tunedora-abi"),
                outside("good", json!("MIT")), outside("mpl", json!("MPL-2.0")),
                outside("closed", json!("BUSL-1.1")), outside("silent", Value::Null),
            ],
            "resolve": {"nodes": [
                node("tunedora", &["tunedora-abi", "closed", "silent"]),
                node("tunedora-abi", &["good"]), node("good", &["mpl"]),
                node("mpl", &[]), node("closed", &[]), node("silent", &[]),
            ]},
        });
        let (count, problems) = check(&metadata).unwrap();
        let named = |krate: &str, license: &str| (krate.to_owned(), license.to_owned());
        let (krate, license) = named("closed 1", "BUSL-1.1");
        let closed = Problem::Unknown { krate, license };
        let (krate, license) = named("mpl 1", "MPL-2.0");
        let abi = Problem::Abi { krate, license };
        assert_eq!(count, 3);
        assert_eq!(problems, [closed, Problem::Missing("silent 1".into()), abi]);
    }
}
