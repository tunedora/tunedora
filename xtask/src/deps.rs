//! 크레이트가 실제로 의존하는 것을 표와 견준다.

use crate::rules::{Allow, Rule, is_exception, matches};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub struct Krate {
    /// 표에서 쓰는 이름. `crates/plugin/abi`는 `plugin/abi`다
    pub name: String,
    pub dir: PathBuf,
    pub deps: Vec<String>,
    /// `package = `로 이름을 바꿔 의존하는 것. 소스를 훑는 검사가 원래 이름을 못 찾게 된다
    pub renamed: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum Violation {
    Forbidden {
        krate: String,
        dep: String,
        allowed: Vec<String>,
    },
    /// 워크스페이스에 없는 로컬 크레이트. 그 너머의 의존은 볼 수 없다
    Outside {
        krate: String,
        dep: String,
    },
    Renamed {
        krate: String,
        dep: String,
    },
    NotInTable(String),
    InManyRows(String),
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
            // 경로로 가져온 것만 본다. 레포 밖의 경로는 경로 그대로 이름으로 쓴다
            let local: Vec<(String, bool)> = p["dependencies"]
                .as_array()?
                .iter()
                .filter_map(|d| {
                    let path = d["path"].as_str()?;
                    let name = name_of(Path::new(path)).unwrap_or_else(|| path.to_owned());
                    Some((name, d["rename"].is_string()))
                })
                .collect();
            Some(Krate {
                name: name_of(dir)?,
                dir: dir.to_owned(),
                renamed: local
                    .iter()
                    .filter(|(_, renamed)| *renamed)
                    .map(|(name, _)| name.clone())
                    .collect(),
                deps: local.into_iter().map(|(name, _)| name).collect(),
            })
        })
        .collect()
}

pub fn check(rules: &[Rule], crates: &[Krate]) -> Vec<Violation> {
    let mut found = Vec::new();
    for k in crates {
        let mut rows = rules
            .iter()
            .filter(|r| r.names.iter().any(|n| matches(n, &k.name)));
        let Some(rule) = rows.next() else {
            found.push(Violation::NotInTable(k.name.clone()));
            continue;
        };
        // 어느 줄이 맞는지 고르지 않는다. 고르면 더 엄한 줄이 조용히 무시될 수 있다
        if rows.next().is_some() {
            found.push(Violation::InManyRows(k.name.clone()));
            continue;
        }
        found.extend(k.renamed.iter().map(|dep| Violation::Renamed {
            krate: k.name.clone(),
            dep: dep.clone(),
        }));
        for dep in &k.deps {
            if !crates.iter().any(|c| c.name == *dep) {
                found.push(Violation::Outside {
                    krate: k.name.clone(),
                    dep: dep.clone(),
                });
                continue;
            }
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
            renamed: Vec::new(),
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
        let rules = [
            &rules[..],
            &[only(&["engine", "xtask", "tests/test-vst3"], &[])],
        ]
        .concat();
        let crates = [
            krate("apps/daw", &["xtask", "tests/test-vst3", "engine"]),
            krate("engine", &[]),
            krate("xtask", &[]),
            krate("tests/test-vst3", &[]),
        ];
        assert_eq!(check(&rules, &crates).len(), 2);
    }

    #[test]
    fn a_crate_in_two_rows_is_rejected() {
        let rules = [
            only(&["plugins/*"], &["dsp"]),
            only(&["plugins/sampler"], &[]),
        ];
        let crates = [krate("plugins/sampler", &["dsp"]), krate("dsp", &[])];
        assert!(check(&rules, &crates).contains(&Violation::InManyRows("plugins/sampler".into())));
    }

    #[test]
    fn local_crates_outside_the_workspace_are_rejected() {
        let rules = [Rule {
            names: vec!["apps/daw".into()],
            allow: Allow::All,
        }];
        let crates = [krate("apps/daw", &["hidden"])];
        assert_eq!(
            check(&rules, &crates),
            [Violation::Outside {
                krate: "apps/daw".into(),
                dep: "hidden".into(),
            }]
        );
    }

    #[test]
    fn renamed_dependencies_are_rejected() {
        let rules = [only(&["ui"], &["model"]), only(&["model"], &[])];
        let mut ui = krate("ui", &["model"]);
        ui.renamed = vec!["model".into()];
        assert_eq!(
            check(&rules, &[ui, krate("model", &[])]),
            [Violation::Renamed {
                krate: "ui".into(),
                dep: "model".into(),
            }]
        );
    }

    #[test]
    fn metadata_paths_become_table_names() {
        let meta = serde_json::json!({
            "workspace_root": "/w",
            "packages": [{
                "manifest_path": "/w/crates/plugin/ipc/Cargo.toml",
                "dependencies": [
                    { "name": "tunedora-base", "path": "/w/crates/base" },
                    { "name": "tunedora-model", "path": "/w/crates/model", "rename": "model" },
                    { "name": "other", "path": "/elsewhere/other" },
                    { "name": "serde", "path": null },
                    { "name": "log" },
                ],
            }],
        });
        let crates = from_metadata(&meta).unwrap();
        assert_eq!(crates[0].name, "plugin/ipc");
        assert_eq!(crates[0].deps, ["base", "model", "/elsewhere/other"]);
        assert_eq!(crates[0].renamed, ["model"]);
    }
}
