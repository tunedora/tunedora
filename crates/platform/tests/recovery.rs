//! 갑자기 꺼진 뒤에 자동 저장한 것을 찾는지 본다.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{env, fs, thread};
use tunedora_platform::recovery::{Lost, Save, Session};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("tunedora-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn count(&self) -> usize {
        fs::read_dir(&self.0).unwrap().count()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const SONG: &str = "D:/곡/밤비행.tune";

/// 시험이 아니다. 아래 시험이 이 프로그램을 다시 띄워 이것만 돌린다
#[test]
fn child_that_saves_and_waits() {
    let Ok(root) = env::var("TUNEDORA_RECOVERY_TEST") else {
        return;
    };
    let mut session = Session::start(Path::new(&root)).unwrap();
    for n in 1..=12 {
        let project = format!("판 {n}");
        let song = Some(Path::new(SONG));
        session.save(song, project.as_bytes()).unwrap();
    }
    // 새 곡을 열었다. 앞 곡의 이름이 붙으면 안 된다
    session.save(None, "새 곡".as_bytes()).unwrap();
    println!("ready");
    thread::sleep(std::time::Duration::from_secs(60));
}

#[test]
fn a_killed_program_leaves_its_song() {
    let root = Folder::new("recovery");
    assert!(Lost::find(&root.0.join("없는 폴더")).unwrap().is_empty());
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
    // 찾은 것을 들고 있으면 다른 튠도라는 찾지 못한다
    assert!(Lost::find(&root.0).unwrap().is_empty());
    let lost = lost.remove(0);
    let saves: Vec<Save> = lost.saves().collect();
    assert_eq!(saves.len(), 10);
    let save = |song: Option<&str>, project: &str| Save {
        song: song.map(PathBuf::from),
        project: project.into(),
    };
    assert_eq!(saves[0], save(None, "새 곡"));
    assert_eq!(saves[1], save(Some(SONG), "판 12"));
    assert_eq!(saves[9], save(Some(SONG), "판 4"));

    lost.discard().unwrap();
    mine.finish().unwrap();
    assert!(Lost::find(&root.0).unwrap().is_empty());
    assert_eq!(root.count(), 0);
}

#[test]
fn closing_is_never_taken_for_a_crash() {
    let root = Folder::new("closing");
    let done = AtomicBool::new(false);
    thread::scope(|s| {
        let looking = s.spawn(|| {
            let mut wrong = 0;
            while !done.load(Ordering::Relaxed) {
                wrong += Lost::find(&root.0).unwrap().len();
            }
            wrong
        });
        for _ in 0..200 {
            let mut session = Session::start(&root.0).unwrap();
            session.save(None, b"song").unwrap();
            // 다른 쪽이 살펴보는 순간과 겹치면 빈 폴더가 남을 수 있다. 다음에 찾을 때 치운다
            let _ = session.finish();
        }
        done.store(true, Ordering::Relaxed);
        assert_eq!(looking.join().unwrap(), 0);
    });
    assert!(Lost::find(&root.0).unwrap().is_empty());
    assert_eq!(root.count(), 0);
}

#[test]
fn a_saved_song_has_nothing_to_recover() {
    let root = Folder::new("saved");
    let mut session = Session::start(&root.0).unwrap();
    session.save(None, b"draft").unwrap();
    session.forget();
    drop(session); // 갑자기 꺼졌다
    assert!(Lost::find(&root.0).unwrap().is_empty());
    assert_eq!(root.count(), 0); // 적은 것이 없는 폴더는 치운다
}

#[test]
fn files_we_did_not_make_are_left_alone() {
    let root = Folder::new("strangers");
    let other = root.0.join("presets");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("00000001.save"), "남의 것").unwrap();
    let mut session = Session::start(&root.0).unwrap();
    session.save(None, b"song").unwrap();
    let folders = fs::read_dir(&root.0).unwrap().map(|f| f.unwrap().path());
    let mine = folders.into_iter().find(|f| *f != other).unwrap();
    fs::write(mine.join("memo.txt"), "지우면 안 된다").unwrap();
    assert!(session.finish().is_err());
    let left = fs::read_dir(&mine).unwrap().map(|f| f.unwrap().file_name());
    assert_eq!(left.collect::<Vec<_>>(), ["memo.txt"]);
    assert!(Lost::find(&root.0).unwrap().is_empty());
    assert!(other.join("00000001.save").exists());
}
