//! 갑자기 꺼진 뒤에 자동 저장한 것을 찾는지 본다.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, fs};
use tunedora_platform::recovery::{Lost, Session};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("tunedora-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 시험이 아니다. 아래 시험이 이 프로그램을 다시 띄워 이것만 돌린다
#[test]
fn child_that_saves_and_waits() {
    let Ok(root) = env::var("TUNEDORA_RECOVERY_TEST") else {
        return;
    };
    let mut session = Session::start(Path::new(&root)).unwrap();
    for n in 1..=13 {
        let song = Path::new("D:/곡/밤비행.tune");
        session
            .save(Some(song), format!("판 {n}").as_bytes())
            .unwrap();
    }
    println!("ready");
    std::thread::sleep(std::time::Duration::from_secs(60));
}

#[test]
fn a_killed_program_leaves_its_song() {
    let root = Folder::new("recovery");
    assert!(Lost::find(&root.0).unwrap().is_empty());
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["child_that_saves_and_waits", "--exact", "--nocapture"])
        .env("TUNEDORA_RECOVERY_TEST", &root.0)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(lines.any(|l| l.unwrap().ends_with("ready")));
    // 켜져 있는 동안에는 잃어버린 것이 아니다
    assert!(Lost::find(&root.0).unwrap().is_empty());
    child.kill().unwrap();
    child.wait().unwrap();

    // 멀쩡히 켜져 있는 다른 것과 섞이지 않는다
    let mut mine = Session::start(&root.0).unwrap();
    mine.save(None, b"mine").unwrap();
    let mut lost = Lost::find(&root.0).unwrap();
    assert_eq!(lost.len(), 1);
    let lost = lost.remove(0);
    assert_eq!(lost.song.as_deref(), Some(Path::new("D:/곡/밤비행.tune")));
    let projects: Vec<String> = (lost.projects())
        .map(|p| String::from_utf8(p).unwrap())
        .collect();
    assert_eq!(projects.len(), 10);
    assert_eq!((&*projects[0], &*projects[9]), ("판 13", "판 4"));

    lost.discard().unwrap();
    mine.finish().unwrap();
    assert!(Lost::find(&root.0).unwrap().is_empty());
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 0);
}

#[test]
fn files_we_did_not_make_are_left_alone() {
    let root = Folder::new("strangers");
    let mut session = Session::start(&root.0).unwrap();
    session.save(None, b"song").unwrap();
    let folder = fs::read_dir(&root.0)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(folder.join("memo.txt"), "지우면 안 된다").unwrap();
    assert!(session.finish().is_err());
    let left: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|f| f.unwrap().file_name())
        .collect();
    assert_eq!(left, ["memo.txt"]);
}
