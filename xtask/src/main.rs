mod bundle;
mod deps;
mod licenses;
mod rules;
mod uses;

use deps::Violation;
use licenses::Problem;
use rules::Broken;
use std::process::{Command, ExitCode};
use std::{env, fs, path::Path};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["check-deps"] => run_check(),
        ["bundle"] => run_bundle(),
        ["licenses"] => run_licenses(),
        _ => {
            eprintln!("사용법: cargo xtask <check-deps | bundle | licenses>");
            ExitCode::from(2)
        }
    }
}

fn run_bundle() -> ExitCode {
    match root().and_then(bundle::bundle) {
        Ok(files) => {
            files.iter().for_each(|f| println!("{}", f.display()));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run_licenses() -> ExitCode {
    let found = metadata(&["--filter-platform", "x86_64-pc-windows-msvc"]).and_then(|m| {
        let found = licenses::check(&m);
        found.ok_or_else(|| "cargo metadata".into())
    });
    match found {
        Ok((count, problems)) if problems.is_empty() => {
            println!("외부 크레이트 {count}개 라이선스 검사를 통과했습니다.");
            ExitCode::SUCCESS
        }
        Ok((_, problems)) => {
            for p in &problems {
                eprintln!("{}", describe_license(p));
            }
            eprintln!("라이선스 문제가 {}건 있습니다.", problems.len());
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

fn describe_license(p: &Problem) -> String {
    match p {
        Problem::Unknown { krate, license } => format!(
            "{krate} 크레이트의 라이선스({license})가 허용 목록에 없습니다. 함께 배포할 수 있는지 확인한 뒤 xtask/src/licenses.rs의 목록에 추가하거나 다른 크레이트를 사용하세요."
        ),
        Problem::Missing(krate) => {
            format!("{krate} 크레이트에 라이선스 정보가 없습니다. 소스를 직접 확인하세요.")
        }
        Problem::Abi { krate, license } => format!(
            "플러그인 규격 크레이트(MIT)가 {license} 라이선스의 {krate} 크레이트에 의존합니다. MIT로 공개할 수 없으니 의존을 제거하세요."
        ),
    }
}

fn run_check() -> ExitCode {
    match check_deps() {
        Ok((count, problems)) if problems.is_empty() => {
            println!("크레이트 {count}개 의존 검사 통과");
            ExitCode::SUCCESS
        }
        Ok((_, problems)) => {
            for p in &problems {
                eprintln!("{p}");
            }
            let count = problems.len();
            eprintln!("의존 규칙 위반이 {count}건 있습니다. 위 항목을 고친 뒤 다시 실행하세요");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

type Error = Box<dyn std::error::Error>;

fn root() -> Result<&'static Path, Error> {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    here.parent().ok_or("xtask".into())
}

/// 살펴본 크레이트 수와 찾은 위반을 돌려준다.
fn check_deps() -> Result<(usize, Vec<String>), Error> {
    let root = root()?;
    let doc = fs::read_to_string(root.join("docs/architecture.md"))?;
    let rules = rules::parse(&doc.replace("\r\n", "\n")).map_err(|e| match e {
        Broken::NoTable => "docs/architecture.md에서 \"의존 규칙\" 표를 찾지 못했습니다. 표 제목과 형식을 확인하세요".to_owned(),
        Broken::Row(line) => format!("docs/architecture.md 의존 표의 줄을 읽을 수 없습니다 ({line}). 허용 칸에는 \"없음\", \"전부\", 백틱으로 감싼 크레이트 이름 목록만 쓰고 설명은 표 밖에 적으세요"),
    })?;

    let crates = deps::from_metadata(&metadata(&["--no-deps"])?).ok_or("cargo metadata")?;

    let mut problems: Vec<String> = deps::check(&rules, &crates).iter().map(describe).collect();
    for (file, misuse) in uses::check(&crates)? {
        let file = file.strip_prefix(root).unwrap_or(&file).display();
        problems.push(match misuse {
            uses::Misuse::Item { item, allowed } => format!(
                "{file}에서 {item} 사용은 허용되지 않습니다. {}에서만 쓸 수 있으니 제거하세요",
                allowed.join(", ")
            ),
            uses::Misuse::Glob => format!(
                "{file}에서 tunedora_model을 통째로(*) 가져왔습니다. 필요한 것만 이름으로 가져오세요"
            ),
            uses::Misuse::Alias(item) => format!("{file}에서 {item}을 다른 이름으로 가져왔습니다. 원래 이름 그대로 가져오세요"),
            uses::Misuse::Reexport => format!("{file}에서 model::edit를 pub use로 다시 공개합니다. pub use를 제거하세요"),
        });
    }
    Ok((crates.len(), problems))
}

/// 워크스페이스를 `cargo metadata`로 읽는다
fn metadata(options: &[&str]) -> Result<serde_json::Value, Error> {
    let out = Command::new(env::var("CARGO").unwrap_or("cargo".into()))
        .args(["metadata", "--format-version", "1"])
        .args(options)
        .current_dir(root()?)
        .output()?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into());
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}

fn describe(v: &Violation) -> String {
    match v {
        Violation::Forbidden {
            krate,
            dep,
            allowed,
        } => {
            let allowed = if allowed.is_empty() {
                "없음".to_owned()
            } else {
                allowed.join(", ")
            };
            format!(
                "{krate} 크레이트가 허용되지 않은 {dep}에 의존합니다 (허용: {allowed}). 의존을 제거하세요"
            )
        }
        Violation::Outside { krate, dep } => format!(
            "{krate} 크레이트가 워크스페이스에 없는 로컬 크레이트 {dep}에 의존합니다. 워크스페이스와 의존 표에 넣거나 의존을 제거하세요"
        ),
        Violation::Renamed { krate, dep } => format!(
            "{krate} 크레이트가 Cargo.toml에서 {dep}의 이름을 바꿔 의존합니다. 원래 이름으로 의존하세요"
        ),
        Violation::InManyRows(krate) => format!(
            "{krate} 크레이트가 의존 표의 여러 줄에 걸립니다. 한 줄에만 나오게 표를 고치세요"
        ),
        Violation::NotInTable(krate) => {
            format!("{krate} 크레이트가 docs/architecture.md의 의존 표에 없습니다. 표에 추가하세요")
        }
        Violation::NotInRepo(krate) => format!(
            "{krate} 크레이트가 의존 표에는 있지만 레포에 없습니다. 표에서 빼거나 레포와 맞추세요"
        ),
    }
}
