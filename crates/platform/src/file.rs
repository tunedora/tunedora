//! 쓰다가 꺼져도 앞의 것이나 새것 가운데 하나가 온전히 남게 쓴다.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf, absolute};
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_DELETE_ON_CLOSE, MOVE_FILE_FLAGS, MoveFileExW, REPLACE_FILE_FLAGS, ReplaceFileW,
};
use windows::core::PCWSTR;

/// 백신이나 동기화 프로그램이 파일을 잡고 있으면 이만큼까지 다시 해 본다
const PATIENCE: Duration = Duration::from_secs(2);
/// 이보다 오래된 임시 파일은 쓰다가 꺼진 것이다
const STALE: Duration = Duration::from_secs(60 * 60);

/// `path`의 내용을 `bytes`로 바꾼다. 앞의 것은 `backup`으로 옮긴다.
///
/// 같은 폴더의 임시 파일에 다 쓰고 디스크에 내려간 뒤에야 바꾼다. 바꾸는 도중에 꺼지면 `path`가 없고
/// `backup`만 있을 수 있다. 그래서 읽을 때는 [`read`]를 쓴다.
///
/// 둘이 함께 저장하면 하나씩 차례로 한다. 나중에 저장한 것이 남으므로, 한 곡을 둘이 함께 열지 않게
/// 하는 것은 부르는 쪽의 일이다.
pub fn replace(path: &Path, backup: &Path, bytes: &[u8]) -> io::Result<()> {
    if fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
        return Err(io::ErrorKind::PermissionDenied.into()); // 기다려도 풀리지 않는다
    }
    let _turn = patiently(|| take_turn(path))?;
    let (temp, mut file) = Temp::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    // 바꾸기 전에 정말 그렇게 적혔는지 본다
    if fs::read(&temp.0)? != bytes {
        return Err(io::Error::other("the file read back differently"));
    }
    patiently(|| swap(path, backup, &temp.0))?;
    sweep(path);
    Ok(())
}

#[derive(Debug)]
pub struct Loaded {
    pub bytes: Vec<u8>,
    /// 파일이 없어서 백업을 읽었다. 바꾸다가 꺼졌거나, 사용자가 파일을 옮기거나 지운 것이다
    pub from_backup: bool,
}

/// [`replace`]로 쓴 것을 읽는다
pub fn read(path: &Path, backup: &Path) -> io::Result<Loaded> {
    let load = |from: &Path, from_backup| -> io::Result<Loaded> {
        let bytes = patiently(|| fs::read(from))?;
        Ok(Loaded { bytes, from_backup })
    };
    match load(path, false) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => load(backup, true).map_err(|_| e),
        result => result,
    }
}

/// 다른 프로그램이 잡고 있으면 조금 기다렸다 다시 한다
fn patiently<T>(mut work: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let began = Instant::now();
    loop {
        match work() {
            Err(e) if is_busy(&e) && began.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}

fn swap(path: &Path, backup: &Path, temp: &Path) -> io::Result<()> {
    if !path.try_exists()? {
        // 처음 쓰거나, 지난번에 바꾸다가 꺼졌다
        return rename_new(temp, path);
    }
    let (to, from, old) = (wide(path)?, wide(temp)?, wide(backup)?);
    // SAFETY: 셋 다 0으로 끝나는 글자열이고 부르는 동안 살아 있다.
    let result = unsafe {
        ReplaceFileW(
            PCWSTR(to.as_ptr()),
            PCWSTR(from.as_ptr()),
            PCWSTR(old.as_ptr()),
            REPLACE_FILE_FLAGS(0),
            None,
            None,
        )
    };
    let Err(e) = result.map_err(io_error) else {
        return Ok(());
    };
    if !path.try_exists()? {
        // 앞의 것만 옮기고 새것을 못 옮긴 채 실패할 수 있다(오류 1177). 마저 옮긴다
        return rename_new(temp, path);
    }
    if is_unsupported(&e) {
        return swap_in_two_moves(path, backup, temp);
    }
    Err(e)
}

/// 한 번에 바꾸는 일을 못 하는 드라이브에서 쓴다. 둘 사이에 꺼지면 백업이 남는다
fn swap_in_two_moves(path: &Path, backup: &Path, temp: &Path) -> io::Result<()> {
    fs::rename(path, backup)?;
    rename_new(temp, path)
}

/// 이름을 바꾼다. 그 이름이 이미 있으면 덮지 않고 실패한다
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from)?, wide(to)?);
    // SAFETY: 둘 다 0으로 끝나는 글자열이고 부르는 동안 살아 있다.
    let result = unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    };
    result.map_err(io_error)
}

fn io_error(e: windows::core::Error) -> io::Error {
    io::Error::from_raw_os_error(e.code().0 & 0xffff)
}

/// Windows 함수에 넘길 경로. 260자가 넘어도 되게 `\\?\`를 붙인다
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let path = absolute(path)?;
    let text: Vec<u16> = path.as_os_str().encode_wide().collect();
    let starts = |with: &str| {
        text.iter()
            .copied()
            .take(with.len())
            .eq(with.encode_utf16())
    };
    let (prefix, skip) = if starts(r"\\?\") || starts(r"\\.\") {
        ("", 0)
    } else if starts(r"\\") {
        (r"\\?\UNC\", 2)
    } else {
        (r"\\?\", 0)
    };
    let whole = prefix.encode_utf16().chain(text[skip..].iter().copied());
    Ok(whole.chain([0]).collect())
}

/// 다른 프로그램이 잡고 있어서 못 한 것인가
fn is_busy(e: &io::Error) -> bool {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    /// 다른 튠도라가 막 바꿔 끼웠다
    const ALREADY_EXISTS: i32 = 183;
    const UNABLE_TO_REMOVE_REPLACED: i32 = 1175;
    const UNABLE_TO_MOVE_REPLACEMENT: i32 = 1176;
    /// 앞의 것만 옮겨졌는데 그 자리를 다른 튠도라가 막 채웠다. 우리 것은 제 이름으로 남아 있다
    const ONLY_MOVED_REPLACED: i32 = 1177;
    matches!(
        e.raw_os_error(),
        Some(
            ACCESS_DENIED
                | SHARING_VIOLATION
                | LOCK_VIOLATION
                | ALREADY_EXISTS
                | UNABLE_TO_REMOVE_REPLACED
                | UNABLE_TO_MOVE_REPLACEMENT
                | ONLY_MOVED_REPLACED
        )
    )
}

/// 그 드라이브가 할 줄 모르는 일인가
fn is_unsupported(e: &io::Error) -> bool {
    const INVALID_FUNCTION: i32 = 1;
    const NOT_SUPPORTED: i32 = 50;
    const INVALID_PARAMETER: i32 = 87;
    matches!(
        e.raw_os_error(),
        Some(INVALID_FUNCTION | NOT_SUPPORTED | INVALID_PARAMETER)
    )
}

/// `곡.tune.lock`을 만들어 잡는다. 놓으면 저절로 지워지고, 프로세스가 죽어도 Windows가 지운다
fn take_turn(path: &Path) -> io::Result<File> {
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const DELETE: u32 = 0x0001_0000;
    let mut name = OsString::from(path.file_name().unwrap_or_default());
    name.push(".lock");
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .access_mode(GENERIC_WRITE | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
        .open(path.with_file_name(name))
}

/// 쓰는 동안만 있는 파일. 일이 잘못되면 지운다. 바꿔 끼웠으면 이미 없다
struct Temp(PathBuf);

impl Temp {
    /// `곡.tune.<프로세스>-<차례>.tmp`를 만든다.
    ///
    /// 프로세스 번호는 다시 쓰이므로 예전에 꺼지며 남은 것과 이름이 같을 수 있다. 그러면 다음 차례로 한다.
    fn create(path: &Path) -> io::Result<(Self, File)> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        loop {
            let turn = NEXT.fetch_add(1, Ordering::Relaxed);
            let mut name = OsString::from(path.file_name().unwrap_or_default());
            name.push(format!(".{}-{turn}.tmp", process::id()));
            let temp = path.with_file_name(name);
            match File::create_new(&temp) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                result => return Ok((Self(temp), result?)),
            }
        }
    }

    /// `path`를 쓰다가 만든 이름인가
    fn is_for(path: &Path, name: &OsStr) -> bool {
        let (Some(song), Some(name)) = (path.file_name().and_then(OsStr::to_str), name.to_str())
        else {
            return false;
        };
        let middle = name.strip_prefix(song).and_then(|n| n.strip_suffix(".tmp"));
        middle
            .and_then(|n| n.strip_prefix('.'))
            .is_some_and(is_pair)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// `숫자-숫자` 모양인가
pub(crate) fn is_pair(text: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    text.split_once('-')
        .is_some_and(|(a, b)| digits(a) && digits(b))
}

/// 예전에 쓰다가 꺼져서 남은 임시 파일을 치운다. 못 치워도 저장은 된 것이다
fn sweep(path: &Path) {
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
    let Ok(files) = fs::read_dir(folder.unwrap_or(Path::new("."))) else {
        return;
    };
    for file in files.flatten() {
        let age = || file.metadata().ok()?.modified().ok()?.elapsed().ok();
        if Temp::is_for(path, &file.file_name()) && age().is_some_and(|a| a > STALE) {
            let _ = fs::remove_file(file.path());
        }
    }
}

/// 이 프로세스가 살아 있는 동안 아무도 열지 못하는 파일. 프로세스가 죽으면 저절로 풀린다
#[derive(Debug)]
pub struct Hold(#[expect(dead_code, reason = "들고 있는 것이 일이다")] File);

impl Hold {
    /// 없으면 만들어서 잡는다. 다른 프로세스가 들고 있으면 `None`
    pub fn take(path: &Path) -> io::Result<Option<Self>> {
        Self::open(
            OpenOptions::new().write(true).create(true).truncate(false),
            path,
        )
    }

    /// 있는 것만 잡는다. 없으면 오류다
    pub fn take_existing(path: &Path) -> io::Result<Option<Self>> {
        Self::open(OpenOptions::new().write(true), path)
    }

    fn open(options: &mut OpenOptions, path: &Path) -> io::Result<Option<Self>> {
        match options.share_mode(0).open(path) {
            Ok(file) => Ok(Some(Self(file))),
            Err(e) if is_busy(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_and_network_paths_are_spelled_out() {
        let text = |p: &str| {
            let wide = wide(Path::new(p)).unwrap();
            String::from_utf16(&wide[..wide.len() - 1]).unwrap()
        };
        assert_eq!(text(r"C:\곡\a.tune"), r"\\?\C:\곡\a.tune");
        assert_eq!(text(r"C:/곡/../a.tune"), r"\\?\C:\a.tune");
        assert_eq!(text(r"\\nas\곡\a.tune"), r"\\?\UNC\nas\곡\a.tune");
        assert_eq!(text(r"\\?\C:\a.tune"), r"\\?\C:\a.tune");
    }

    #[test]
    fn only_our_own_leftovers_are_swept() {
        let song = Path::new("D:/곡/밤.tune");
        let ours = |n: &str| Temp::is_for(song, OsStr::new(n));
        assert!(ours("밤.tune.123-0.tmp"));
        for other in [
            "밤.tune",
            "밤.tmp",
            "밤.tune.tmp",
            "밤.tune.a-1.tmp",
            "낮.tune.1-0.tmp",
        ] {
            assert!(!ours(other), "{other}");
        }
    }

    #[test]
    fn two_moves_leave_the_same_thing() {
        let folder = std::env::temp_dir().join(format!("tunedora-moves-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let [path, backup, temp] = ["song", "backup", "temp"].map(|n| folder.join(n));
        fs::write(&path, "옛것").unwrap();
        fs::write(&backup, "더 옛것").unwrap();
        fs::write(&temp, "새것").unwrap();
        swap_in_two_moves(&path, &backup, &temp).unwrap();
        let text = |p| fs::read_to_string(p).unwrap();
        assert_eq!((text(&path), text(&backup)), ("새것".into(), "옛것".into()));
        fs::write(&temp, "또 새것").unwrap();
        assert!(rename_new(&temp, &path).is_err()); // 있는 것을 덮지 않는다
        assert_eq!(text(&path), "새것");
        fs::remove_dir_all(&folder).unwrap();
    }
}
