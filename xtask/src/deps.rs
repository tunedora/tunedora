//! 크레이트가 실제로 의존하는 것을 표와 견준다.

use crate::rules::{Allow, Rule, is_exception, matches};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub struct Krate {
    /// 표에서 쓰는 이름. `crates/plugin/abi`는 `plugin/abi`다
    pub name: String,
    pub dir: PathBuf,
    pub deps: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum Violation {
    Forbidden {
        krate: String,
        dep: String,
        allowed: Vec<String>,
    },
    NotInTable(String),
    NotInRepo(String),
}

/// `cargo metadata --no-deps`의 결과에서 워크스페이스 크레이트와 그 사이의 의존만 뽑는다.
/// 개발용과 빌드용 의존도 센다.
pub fn from_metadata(meta: &Value) -> Option<Vec<Krate>> {
    let root = Path::new(meta["workspace_root"].as_str()?);
    let name_of = |dir: &Path| -> Option<String> {
        let rel = dir.strip_prefix(root).ok()?.to_str()?.replace('\\', "/");
        Some(rel.strip_prefix("crates/").unwrap_or(&rel).to_owned())
    };
    meta["packages"]
        .as_array()?
        .iter()
        .map(|p| {
            let dir = Path::new(p["manifest_path"].as_str()?).parent()?;
            let deps = p["dependencies"].as_array()?.iter();
            Some(Krate {
                name: name_of(dir)?,
                dir: dir.to_owned(),
                deps: deps
                    .filter_map(|d| name_of(Path::new(d["path"].as_str()?)))
                    .collect(),
            })
        })
        .collect()
}

pub fn check(rules: &[Rule], crates: &[Krate]) -> Vec<Violation> {
    let mut found = Vec::new();
    for k in crates {
        let Some(rule) = rules
            .iter()
            .find(|r| r.names.iter().any(|n| matches(n, &k.name)))
        else {
            found.push(Violation::NotInTable(k.name.clone()));
            continue;
        };
        for dep in &k.deps {
            let ok = match &rule.allow {
                // "전부"에도 배포하지 않는 도구와 시험용 크레이트는 들지 않는다
                Allow::All => !is_exception(dep),
                Allow::Only(list) => list.iter().any(|n| matches(n, dep)),
            };
            if !ok {
                found.push(Violation::Forbidden {
                    krate: k.name.clone(),
                    dep: dep.clone(),
                    allowed: match &rule.allow {
                        Allow::All => Vec::new(),
                        Allow::Only(list) => list.clone(),
                    },
                });
            }
        }
    }
    let listed = rules.iter().flat_map(|r| &r.names);
    for name in listed.filter(|n| !is_exception(n)) {
        if !crates.iter().any(|k| matches(name, &k.name)) {
            found.push(Violation::NotInRepo(name.clone()));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn krate(name: &str, deps: &[&str]) -> Krate {
        Krate {
            name: name.into(),
            dir: PathBuf::new(),
            deps: deps.iter().map(|d| d.to_string()).collect(),
        }
    }

    fn only(names: &[&str], allow: &[&str]) -> Rule {
        Rule {
            names: names.iter().map(|s| s.to_string()).collect(),
            allow: Allow::Only(allow.iter().map(|s| s.to_string()).collect()),
        }
    }

    #[test]
    fn allowed_edges_pass() {
        let rules = [only(&["base", "dsp"], &[]), only(&["engine"], &["base"])];
        let crates = [
            krate("base", &[]),
            krate("dsp", &[]),
            krate("engine", &["base"]),
        ];
        assert_eq!(check(&rules, &crates), []);
    }

    #[test]
    fn forbidden_edge_names_what_is_allowed() {
        let rules = [only(&["base"], &[]), only(&["engine", "ui"], &["base"])];
        let crates = [
            krate("base", &[]),
            krate("engine", &["ui"]),
            krate("ui", &[]),
        ];
        assert_eq!(
            check(&rules, &crates),
            [Violation::Forbidden {
                krate: "engine".into(),
                dep: "ui".into(),
                allowed: vec!["base".into()],
            }]
        );
    }

    #[test]
    fn table_and_repo_must_list_the_same_crates() {
        let rules = [only(&["base"], &[]), only(&["media"], &["base"])];
        let crates = [krate("base", &[]), krate("extra", &[])];
        assert_eq!(
            check(&rules, &crates),
            [
                Violation::NotInTable("extra".into()),
                Violation::NotInRepo("media".into()),
            ]
        );
    }

    #[test]
    fn even_the_app_cannot_use_test_crates() {
        let rules = [Rule {
            names: vec!["apps/daw".into()],
            allow: Allow::All,
        }];
        let crates = [krate("apps/daw", &["xtask", "tests/test-vst3", "engine"])];
        assert_eq!(check(&rules, &crates).len(), 2);
    }

    #[test]
    fn metadata_paths_become_table_names() {
        let meta = serde_json::json!({
            "workspace_root": "/w",
            "packages": [{
                "manifest_path": "/w/crates/plugin/ipc/Cargo.toml",
                "dependencies": [
                    { "name": "tunedora-base", "path": "/w/crates/base" },
                    { "name": "serde", "path": null },
                    { "name": "log" },
                ],
            }],
        });
        let crates = from_metadata(&meta).unwrap();
        assert_eq!(crates[0].name, "plugin/ipc");
        assert_eq!(crates[0].deps, ["base"]);
    }
}
