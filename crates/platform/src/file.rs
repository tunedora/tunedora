//! 쓰다가 꺼져도 앞의 것이나 새것 가운데 하나가 온전히 남게 쓴다.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Storage::FileSystem::{REPLACE_FILE_FLAGS, ReplaceFileW};
use windows::core::PCWSTR;

/// 백신이나 동기화 프로그램이 파일을 잡고 있으면 이만큼까지 다시 해 본다
const PATIENCE: Duration = Duration::from_secs(2);

/// `path`의 내용을 `bytes`로 바꾼다. 앞의 것은 `backup`으로 옮긴다.
///
/// 같은 폴더의 임시 파일에 다 쓰고 디스크에 내려간 뒤에야 바꾼다. 바꾸는 도중에 꺼지면 `path`가 없고
/// `backup`만 있을 수 있다. 그래서 읽을 때는 [`read`]를 쓴다.
pub fn replace(path: &Path, backup: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = Temp(beside(path, &format!("{}.tmp", std::process::id())));
    let mut file = File::create(&temp.0)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    // 바꾸기 전에 정말 그렇게 적혔는지 본다
    if fs::read(&temp.0)? != bytes {
        return Err(io::Error::other("the file read back differently"));
    }
    let began = Instant::now();
    loop {
        let result = swap(path, backup, &temp.0);
        match result {
            Err(e) if is_busy(&e) && began.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

/// [`replace`]로 쓴 것을 읽는다. 바꾸는 도중에 꺼졌으면 `backup`에 있는 앞의 것을 읽는다
pub fn read(path: &Path, backup: &Path) -> io::Result<Vec<u8>> {
    match fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::read(backup).map_err(|_| e),
        result => result,
    }
}

fn swap(path: &Path, backup: &Path, temp: &Path) -> io::Result<()> {
    if !path.try_exists()? {
        // 처음 쓰거나, 지난번에 바꾸다가 꺼졌다
        return fs::rename(temp, path);
    }
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
    let (to, from, old) = (wide(path), wide(temp), wide(backup));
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
    match result {
        Ok(()) => Ok(()),
        // 앞의 것만 옮기고 새것을 못 옮긴 채 실패할 수 있다(오류 1177). 마저 옮긴다
        Err(_) if !path.try_exists()? => fs::rename(temp, path),
        Err(e) => Err(io::Error::from_raw_os_error(e.code().0 & 0xffff)),
    }
}

/// 다른 프로그램이 잡고 있어서 못 한 것인가
fn is_busy(e: &io::Error) -> bool {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    const UNABLE_TO_REMOVE_REPLACED: i32 = 1175;
    const UNABLE_TO_MOVE_REPLACEMENT: i32 = 1176;
    matches!(
        e.raw_os_error(),
        Some(
            ACCESS_DENIED
                | SHARING_VIOLATION
                | LOCK_VIOLATION
                | UNABLE_TO_REMOVE_REPLACED
                | UNABLE_TO_MOVE_REPLACEMENT
        )
    )
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.file_name().unwrap_or_default());
    name.push(".");
    name.push(suffix);
    path.with_file_name(name)
}

/// 일이 잘못되면 남기지 않는다. 바꿔 끼웠으면 이미 없다
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// 이 프로세스가 살아 있는 동안 아무도 열지 못하는 파일. 프로세스가 죽으면 저절로 풀린다
pub struct Hold(#[expect(dead_code, reason = "들고 있는 것이 일이다")] File);

impl Hold {
    /// 다른 프로세스가 들고 있으면 `None`
    pub fn take(path: &Path) -> io::Result<Option<Self>> {
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0);
        match options.open(path) {
            Ok(file) => Ok(Some(Self(file))),
            Err(e) if is_busy(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }
}
