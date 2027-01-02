//! 내장 플러그인을 다른 DAW에서도 쓸 수 있는 `.clap` 파일로 만든다.

use crate::Error;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// `target/bundle`에 놓고 만든 파일을 돌려준다. 아직 속이 빈 플러그인은 건너뛴다
pub fn bundle(root: &Path) -> Result<Vec<PathBuf>, Error> {
    let target = env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
    // 기능을 켠 채로 빌드한 것이 평소의 빌드와 섞이지 않게 따로 둔다
    let (build, out) = (target.join("clap"), target.join("bundle"));
    fs::create_dir_all(&out)?;
    let mut made = Vec::new();
    for folder in fs::read_dir(root.join("plugins"))? {
        let folder = folder?;
        let manifest = folder.path().join("Cargo.toml");
        let Ok(manifest) = fs::read_to_string(manifest) else {
            continue;
        };
        if !manifest.lines().any(|l| l.starts_with("clap-export")) {
            continue;
        }
        let name = folder.file_name().to_string_lossy().into_owned();
        let krate = format!("tunedora-{name}");
        let status = Command::new(env::var("CARGO").unwrap_or("cargo".into()))
            .args([
                "build",
                "--release",
                "--locked",
                "--features",
                "clap-export",
            ])
            .args(["--package", &krate, "--target-dir"])
            .arg(&build)
            .current_dir(root)
            .status()?;
        if !status.success() {
            return Err(krate.into());
        }
        let dll = build.join("release").join(krate.replace('-', "_") + ".dll");
        let clap = out.join(name + ".clap");
        fs::copy(dll, &clap)?;
        made.push(clap);
    }
    made.sort();
    Ok(made)
}
