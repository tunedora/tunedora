//! 자동 저장과 복구. 곡 파일은 건드리지 않고 앱 폴더에 따로 적는다.
//!
//! 켠 프로그램마다 폴더 하나를 쓰고 그 안의 파일 하나를 잡고 있는다. 제대로 끝나면 폴더를 지우므로,
//! 아무도 잡지 않은 채 남은 폴더는 갑자기 꺼진 것이다.

use crate::file::{self, Hold, is_pair};
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{fs, io, process};

/// 살아 있는 동안 잡고 있는 파일
const OPEN: &str = "open";
/// `open`이 없는 폴더가 이보다 오래됐으면 끝내다가 다 못 지운 것이다
const STALE: Duration = Duration::from_secs(24 * 60 * 60);
/// 이만큼까지 남긴다
const KEEP: usize = 10;

/// 편집이 이만큼 멈추면 적는다 `[측정]`
const QUIET: Duration = Duration::from_secs(30);
/// 계속 고치고 있어도 이만큼마다 적는다 `[측정]`
const LONGEST: Duration = Duration::from_secs(5 * 60);

/// 언제 자동 저장할지 정한다
#[derive(Debug, Default)]
pub struct Timer {
    /// 아직 적지 않은 편집 가운데 처음 것과 마지막 것
    waiting: Option<(Instant, Instant)>,
}

impl Timer {
    pub fn edited(&mut self, now: Instant) {
        let first = self.waiting.map_or(now, |(first, _)| first);
        self.waiting = Some((first, now));
    }

    pub fn is_due(&self, now: Instant) -> bool {
        self.waiting.is_some_and(|(first, last)| {
            now.duration_since(last) >= QUIET || now.duration_since(first) >= LONGEST
        })
    }

    /// 적었다. 사용자가 직접 저장했을 때도 부른다
    pub fn saved(&mut self) {
        self.waiting = None;
    }
}

/// 적어 둔 곡 하나. 어느 곡인지도 함께 적는다. 따로 적으면 그 사이에 꺼졌을 때 다른 곡의 이름이 붙는다
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    /// 곡 파일의 자리. 저장한 적이 없으면 없다
    pub song: Option<PathBuf>,
    pub project: Vec<u8>,
}

impl Save {
    /// 경로의 길이(없으면 0), 경로, 곡
    fn to_bytes(song: Option<&Path>, project: &[u8]) -> Vec<u8> {
        let path: Vec<u16> = song.map_or(vec![], |s| s.as_os_str().encode_wide().collect());
        let mut bytes = (path.len() as u32).to_le_bytes().to_vec();
        bytes.extend(path.into_iter().flat_map(u16::to_le_bytes));
        bytes.extend(project);
        bytes
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (length, rest) = bytes.split_first_chunk()?;
        let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
        let (path, project) = rest.split_at_checked(length.checked_mul(2)?)?;
        let (path, _) = path.as_chunks();
        let path: Vec<u16> = path.iter().map(|b| u16::from_le_bytes(*b)).collect();
        Some(Self {
            song: (!path.is_empty()).then(|| OsString::from_wide(&path).into()),
            project: project.to_vec(),
        })
    }
}

/// 지금 켜져 있는 프로그램의 폴더
pub struct Session {
    folder: PathBuf,
    hold: Hold,
    next: u64,
}

impl Session {
    /// `root`에 폴더를 하나 만든다
    pub fn start(root: &Path) -> io::Result<Self> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.unwrap_or_default().as_millis();
        let folder = root.join(format!("{now}-{}", process::id()));
        fs::create_dir_all(&folder)?;
        let hold = Hold::take(&folder.join(OPEN))?;
        let hold = hold.ok_or_else(|| io::Error::from(io::ErrorKind::ResourceBusy))?;
        Ok(Self {
            folder,
            hold,
            next: 1,
        })
    }

    /// 지금의 곡을 적고 오래된 것을 지운다. `song`은 곡 파일의 자리고, 저장한 적이 없으면 없다
    pub fn save(&mut self, song: Option<&Path>, project: &[u8]) -> io::Result<()> {
        let path = self.folder.join(format!("{:08}.save", self.next));
        // 늘 새 이름이라 백업이 생기지 않는다
        file::replace(
            &path,
            &path.with_extension("old"),
            &Save::to_bytes(song, project),
        )?;
        self.next += 1;
        for old in saves(&self.folder)?.iter().rev().skip(KEEP) {
            let _ = fs::remove_file(old); // 못 지워도 다음에 다시 지운다
        }
        Ok(())
    }

    /// 사용자가 곡 파일에 저장했다. 적어 둔 것은 이제 옛것이다
    pub fn forget(&mut self) {
        remove_saves(&self.folder);
    }

    /// 제대로 끝났다. 남길 것이 없다
    pub fn finish(self) -> io::Result<()> {
        clear(&self.folder, self.hold)
    }
}

/// 갑자기 꺼진 프로그램이 남긴 것. 들고 있는 동안 다른 튠도라는 이것을 찾지 못한다
#[derive(Debug)]
pub struct Lost {
    folder: PathBuf,
    hold: Hold,
    /// 마지막으로 적은 때
    pub at: SystemTime,
}

impl Lost {
    /// `root`에 주인 없이 남은 것을 찾는다. 가장 나중 것부터다
    pub fn find(root: &Path) -> io::Result<Vec<Self>> {
        let folders = match fs::read_dir(root) {
            Ok(folders) => folders,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        // 하나가 이상해도 나머지는 찾는다
        let ours = |name: &OsStr| name.to_str().is_some_and(is_pair);
        let folders = folders.flatten().filter(|f| ours(&f.file_name()));
        let mut found: Vec<Self> = folders.filter_map(|f| Self::look(f.path())).collect();
        found.sort_by_key(|l| std::cmp::Reverse(l.at));
        Ok(found)
    }

    fn look(folder: PathBuf) -> Option<Self> {
        // 다른 튠도라가 쓰고 있거나 막 만들었거나 지우는 중이면 잃어버린 것이 아니다
        let hold = match Hold::take_existing(&folder.join(OPEN)) {
            Ok(hold) => hold?,
            Err(e) => {
                let age = || fs::metadata(&folder).ok()?.modified().ok()?.elapsed().ok();
                if e.kind() == io::ErrorKind::NotFound && age().is_some_and(|a| a > STALE) {
                    remove_saves(&folder);
                    let _ = fs::remove_dir(&folder);
                }
                return None;
            }
        };
        let Some(last) = saves(&folder).ok()?.pop() else {
            // 하나도 적기 전에 꺼졌다
            let _ = clear(&folder, hold);
            return None;
        };
        let at = fs::metadata(last).and_then(|m| m.modified()).ok()?;
        Some(Self { folder, hold, at })
    }

    /// 적어 둔 곡들. 가장 나중 것부터다. 상한 것이 있으면 그다음 것을 쓴다
    pub fn saves(&self) -> impl Iterator<Item = Save> {
        let saves = saves(&self.folder).unwrap_or_default();
        let read = |p: PathBuf| Save::from_bytes(&fs::read(p).ok()?);
        saves.into_iter().rev().filter_map(read)
    }

    /// 되살렸거나 필요 없다
    pub fn discard(self) -> io::Result<()> {
        clear(&self.folder, self.hold)
    }
}

/// 폴더 안의 적어 둔 곡. 오래된 것부터다
fn saves(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let files = fs::read_dir(folder)?.flatten().map(|f| f.path());
    let mut saves: Vec<PathBuf> = files.filter(|p| is_save(p)).collect();
    saves.sort();
    Ok(saves)
}

fn is_save(path: &Path) -> bool {
    let number = path.file_stem().and_then(OsStr::to_str);
    path.extension().is_some_and(|e| e == "save")
        && number.is_some_and(|n| n.len() == 8 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// 하나를 못 지워도 나머지는 지운다
fn remove_saves(folder: &Path) {
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = file.path();
        if is_save(&path) || path.extension().is_some_and(|e| e == "tmp") {
            let _ = fs::remove_file(path);
        }
    }
}

/// 우리가 만든 파일만 지우고 폴더를 지운다. 모르는 파일이 있으면 폴더째 남는다.
///
/// 곡부터 지우고 마지막에 놓는다. 거꾸로 하면 그 사이에 다른 튠도라가 잃어버린 곡으로 본다.
fn clear(folder: &Path, hold: Hold) -> io::Result<()> {
    remove_saves(folder);
    drop(hold);
    fs::remove_file(folder.join(OPEN))?;
    fs::remove_dir(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_a_pause_but_not_forever() {
        let (mut t, start) = (Timer::default(), Instant::now());
        let at = |s: u64| start + Duration::from_secs(s);
        assert!(!t.is_due(at(1000)));
        t.edited(at(0));
        t.edited(at(20));
        assert!(!t.is_due(at(49)) && t.is_due(at(50)));
        for s in (20..300).step_by(10) {
            t.edited(at(s));
        }
        assert!(!t.is_due(at(299)) && t.is_due(at(300)));
        t.saved();
        assert!(!t.is_due(at(9999)));
    }

    #[test]
    fn a_save_knows_which_song_it_is() {
        for song in [None, Some(Path::new("D:/곡/밤비행.tune"))] {
            for project in [&b""[..], b"{}"] {
                let bytes = Save::to_bytes(song, project);
                let save = Save::from_bytes(&bytes).unwrap();
                assert_eq!((save.song.as_deref(), &*save.project), (song, project));
            }
        }
        for broken in [&b""[..], b"abc", b"\xff\xff\xff\xffab", b"\x05\0\0\0ab"] {
            assert_eq!(Save::from_bytes(broken), None);
        }
    }
}
