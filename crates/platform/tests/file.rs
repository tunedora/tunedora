//! 저장하는 도중에 프로그램을 끈다. 곡이 깨지면 안 된다.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use std::{env, fs};
use tunedora_platform::file::{Hold, read, replace};

const SIZE: usize = 300_000;

/// 시험이 끝나면 지우는 빈 폴더
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("tunedora-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn song(&self) -> (PathBuf, PathBuf) {
        (self.0.join("song.tune"), self.0.join("song.bak"))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `n`번째 판. 어디를 잘라도 온전하지 않은 것이 드러난다
fn version(n: u64) -> Vec<u8> {
    n.to_le_bytes().repeat(SIZE / 8)
}

fn version_of(bytes: &[u8]) -> Option<u64> {
    let n = u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?);
    (bytes == version(n)).then_some(n)
}

/// 시험이 아니다. 아래 시험이 이 프로그램을 다시 띄워 이것만 돌린다
#[test]
fn child_that_saves_forever() {
    let Ok(folder) = env::var("TUNEDORA_SAVE_TEST") else {
        return;
    };
    let folder = Path::new(&folder);
    let (path, backup) = (folder.join("song.tune"), folder.join("song.bak"));
    let first = read(&path, &backup).map_or(0, |b| version_of(&b.bytes).unwrap());
    for n in first + 1.. {
        replace(&path, &backup, &version(n)).unwrap();
        println!("saved {n}");
    }
}

#[test]
fn a_hundred_kills_while_saving_break_nothing() {
    let folder = Folder::new("kill");
    let (path, backup) = folder.song();
    let (mut seen, mut from_backup) = (0, 0);
    for round in 0..100u64 {
        let mut child = Command::new(env::current_exe().unwrap())
            .args(["child_that_saves_forever", "--exact", "--nocapture"])
            .env("TUNEDORA_SAVE_TEST", &folder.0)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // 저장을 몇 번 하고 나서, 매번 조금씩 다른 때에 끈다
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let saved = |line: String| line.rsplit_once("saved ")?.1.parse::<u64>().ok();
        let first = lines.by_ref().find_map(|l| saved(l.unwrap())).unwrap();
        std::thread::sleep(Duration::from_micros(round * 373 % 15_000));
        child.kill().unwrap();
        child.wait().unwrap();
        let last = lines.map_while(Result::ok).filter_map(saved).last();
        let last = last.unwrap_or(first);

        let loaded = read(&path, &backup).unwrap();
        let n = version_of(&loaded.bytes).expect("온전한 판이다");
        // 저장했다고 말한 판은 잃지 않는다
        assert!(n >= last && n > seen, "{n} {last} {seen}");
        from_backup += u32::from(loaded.from_backup);
        seen = n;
    }
    println!("저장 {seen}번, 백업에서 읽은 것 {from_backup}번");
}

#[test]
fn the_last_one_is_kept_as_a_backup() {
    let folder = Folder::new("backup");
    let (path, backup) = folder.song();
    assert!(read(&path, &backup).is_err());
    for n in 1..=3 {
        replace(&path, &backup, &version(n)).unwrap();
    }
    assert_eq!(version_of(&fs::read(&path).unwrap()), Some(3));
    assert_eq!(version_of(&fs::read(&backup).unwrap()), Some(2));
    assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 2); // 임시 파일이 남지 않는다
    // 바꾸는 도중에 꺼진 모양
    fs::remove_file(&path).unwrap();
    let now = || read(&path, &backup).unwrap();
    assert_eq!(
        (version_of(&now().bytes), now().from_backup),
        (Some(2), true)
    );
    replace(&path, &backup, &version(4)).unwrap();
    assert_eq!(
        (version_of(&now().bytes), now().from_backup),
        (Some(4), false)
    );
}

#[test]
fn waits_for_a_program_that_is_looking_at_the_file() {
    let folder = Folder::new("busy");
    let (path, backup) = folder.song();
    replace(&path, &backup, &version(1)).unwrap();
    let hold = Hold::take(&path).unwrap().unwrap();
    assert!(Hold::take(&path).unwrap().is_none());
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(hold);
    });
    replace(&path, &backup, &version(2)).unwrap();
    release.join().unwrap();
    assert_eq!(version_of(&fs::read(&path).unwrap()), Some(2));

    // 끝내 놓지 않으면 실패하고 앞의 것을 그대로 둔다
    let hold = Hold::take(&path).unwrap().unwrap();
    assert!(replace(&path, &backup, &version(3)).is_err());
    drop(hold);
    assert_eq!(version_of(&fs::read(&path).unwrap()), Some(2));
    assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 2);
}

#[test]
fn long_paths_can_be_saved_again() {
    let folder = Folder::new("long");
    let deep = folder.0.join("가".repeat(100)).join("나".repeat(100));
    fs::create_dir_all(&deep).unwrap();
    let (path, backup) = (deep.join("song.tune"), deep.join("song.bak"));
    assert!(path.as_os_str().len() > 260);
    for n in 1..=3 {
        replace(&path, &backup, &version(n)).unwrap();
    }
    assert_eq!(version_of(&fs::read(&path).unwrap()), Some(3));
}

#[test]
fn saves_at_the_same_time_do_not_mix() {
    let folder = Folder::new("together");
    let (path, backup) = folder.song();
    std::thread::scope(|s| {
        for start in [1000, 2000, 3000] {
            let (path, backup) = (&path, &backup);
            s.spawn(move || {
                for n in start..start + 20 {
                    replace(path, backup, &version(n)).unwrap();
                }
            });
        }
    });
    let n = version_of(&read(&path, &backup).unwrap().bytes).unwrap();
    assert_eq!(n % 1000, 19); // 누군가의 마지막 판이다
    assert!(version_of(&fs::read(&backup).unwrap()).is_some());
    assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 2);
}

#[test]
fn a_read_only_song_fails_at_once() {
    let folder = Folder::new("readonly");
    let (path, backup) = folder.song();
    replace(&path, &backup, &version(1)).unwrap();
    let set = |on| {
        let mut p = fs::metadata(&path).unwrap().permissions();
        p.set_readonly(on);
        fs::set_permissions(&path, p).unwrap();
    };
    set(true);
    let began = std::time::Instant::now();
    assert!(replace(&path, &backup, &version(2)).is_err());
    assert!(began.elapsed() < Duration::from_secs(1));
    set(false);
    assert_eq!(version_of(&fs::read(&path).unwrap()), Some(1));
}
