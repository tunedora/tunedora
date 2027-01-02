//! 자동 저장과 복구. 곡 파일은 건드리지 않고 앱 폴더에 따로 적는다.
//!
//! 켠 프로그램마다 폴더 하나를 쓴다. 제대로 끝나면 지우므로, 주인 없이 남은 폴더는 갑자기 꺼진 것이다.

use crate::file::{self, Hold};
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{fs, io, process};

/// 살아 있는 동안 잡고 있는 파일
const OPEN: &str = "open";
/// 어느 곡이었는지 적은 파일
const SONG: &str = "song";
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
        let write = |name: &str, bytes: &[u8]| {
            let (path, old) = (self.folder.join(name), self.folder.join("old"));
            file::replace(&path, &old, bytes)
        };
        if let Some(song) = song {
            let wide = song.as_os_str().encode_wide();
            write(SONG, &wide.flat_map(u16::to_le_bytes).collect::<Vec<u8>>())?;
        }
        write(&format!("{:08}.json", self.next), project)?;
        self.next += 1;
        let saved = saves(&self.folder)?;
        for old in saved.iter().rev().skip(KEEP) {
            // 못 지워도 다음에 다시 지운다
            let _ = fs::remove_file(old);
        }
        Ok(())
    }

    /// 제대로 끝났다. 남길 것이 없다
    pub fn finish(self) -> io::Result<()> {
        drop(self.hold);
        clear(&self.folder)
    }
}

/// 갑자기 꺼진 프로그램이 남긴 것
#[derive(Debug)]
pub struct Lost {
    folder: PathBuf,
    /// 곡 파일의 자리. 저장한 적이 없으면 없다
    pub song: Option<PathBuf>,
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
        let found = folders.filter_map(|f| Self::look(f.ok()?.path()));
        let mut found: Vec<Self> = found.collect();
        found.sort_by_key(|l| std::cmp::Reverse(l.at));
        Ok(found)
    }

    fn look(folder: PathBuf) -> Option<Self> {
        let last = saves(&folder).ok()?.pop()?;
        // 다른 튠도라가 쓰고 있으면 잃어버린 것이 아니다
        Hold::take(&folder.join(OPEN)).ok()??;
        let song = fs::read(folder.join(SONG)).ok().map(|bytes| {
            let pairs = bytes
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]));
            OsString::from_wide(&pairs.collect::<Vec<u16>>()).into()
        });
        let at = fs::metadata(last).and_then(|m| m.modified()).ok()?;
        Some(Self { folder, song, at })
    }

    /// 적어 둔 곡들. 가장 나중 것부터다. 상한 것이 있으면 그다음 것을 쓴다
    pub fn projects(&self) -> impl Iterator<Item = Vec<u8>> {
        let saves = saves(&self.folder).unwrap_or_default();
        saves.into_iter().rev().filter_map(|p| fs::read(p).ok())
    }

    /// 되살렸거나 필요 없다
    pub fn discard(self) -> io::Result<()> {
        clear(&self.folder)
    }
}

/// 폴더 안의 적어 둔 곡. 오래된 것부터다
fn saves(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let files = fs::read_dir(folder)?.filter_map(|f| Some(f.ok()?.path()));
    let mut saves: Vec<PathBuf> = files.filter(|p| is_save(p)).collect();
    saves.sort();
    Ok(saves)
}

fn is_save(path: &Path) -> bool {
    let number = path.file_stem().and_then(|s| s.to_str());
    path.extension().is_some_and(|e| e == "json")
        && number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// 우리가 만든 파일만 지우고 폴더를 지운다. 모르는 파일이 있으면 폴더째 남는다
fn clear(folder: &Path) -> io::Result<()> {
    for file in fs::read_dir(folder)? {
        let path = file?.path();
        let ours = |n: &str| n == OPEN || n == SONG || n == "old" || n.ends_with(".tmp");
        let name = path.file_name().and_then(|n| n.to_str());
        if is_save(&path) || name.is_some_and(ours) {
            fs::remove_file(path)?;
        }
    }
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
}
