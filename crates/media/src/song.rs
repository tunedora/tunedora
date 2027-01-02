use std::io::{Cursor, Read, Write};
use std::sync::Arc;
use std::{error, fmt};
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// 곡의 구조가 든 항목
const PROJECT: &str = "project.json";
/// 풀었을 때 이보다 크면 열지 않는다. 노트 10만 개인 곡이 5MB다. 읽는 동안 이것의 몇 배에서 백 배가 넘는
/// 메모리를 쓸 수 있어서 넉넉히 두지 않는다
const MAX_PROJECT: u64 = 64 << 20;
const MAX_ENTRIES: usize = 20_000;

/// 곡 파일 하나에 든 것. 파일은 zip이다.
///
/// 이 판이 모르는 항목은 압축을 풀지 않고 지녔다가 그대로 옮겨 적는다.
#[derive(Clone)]
pub struct Song {
    pub project: Vec<u8>,
    rest: Option<Rest>,
}

/// 읽은 파일과 그 안의 모르는 항목
#[derive(Clone)]
struct Rest {
    file: Arc<[u8]>,
    entries: Arc<[usize]>,
}

impl Song {
    pub fn new(project: Vec<u8>) -> Self {
        Self {
            project,
            rest: None,
        }
    }

    /// 파일의 내용을 읽는다. 남이 준 파일일 수 있으므로 적힌 크기를 믿지 않는다
    pub fn read(file: impl Into<Arc<[u8]>>) -> Result<Self, SongError> {
        Self::read_up_to(file.into(), MAX_PROJECT)
    }

    fn read_up_to(file: Arc<[u8]>, limit: u64) -> Result<Self, SongError> {
        let broken = |e: ZipError| match e {
            // 곡이었던 것과 처음부터 아닌 것을 가린다
            ZipError::InvalidArchive(_) if !file.starts_with(b"PK") => SongError::NotASong,
            e => SongError::Damaged(e.to_string()),
        };
        let mut zip = ZipArchive::new(Cursor::new(Arc::clone(&file))).map_err(broken)?;
        if zip.len() > MAX_ENTRIES {
            return Err(SongError::TooBig);
        }
        // 한 자료를 여러 항목이 함께 가리키면 옮겨 적을 때 터무니없이 커진다
        if zip.has_overlapping_entries()? {
            return Err(SongError::Damaged("overlapping entries".into()));
        }
        let at = zip.index_for_name(PROJECT).ok_or(SongError::NotASong)?;
        let mut project = Vec::new();
        zip.by_index(at)?
            .take(limit + 1)
            .read_to_end(&mut project)?;
        if project.len() as u64 > limit {
            return Err(SongError::TooBig);
        }
        let entries: Arc<[usize]> = (0..zip.len()).filter(|n| *n != at).collect();
        let rest = (!entries.is_empty()).then_some(Rest { file, entries });
        Ok(Self { project, rest })
    }

    /// 파일에 적을 내용. 같은 곡이면 늘 같다.
    ///
    /// 다시 열지 못할 만큼 크면 적지 않는다.
    pub fn write(&self) -> Result<Vec<u8>, SongError> {
        self.write_up_to(MAX_PROJECT)
    }

    fn write_up_to(&self, limit: u64) -> Result<Vec<u8>, SongError> {
        if self.project.len() as u64 > limit {
            return Err(SongError::TooBig);
        }
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(PROJECT, options)?;
        zip.write_all(&self.project)?;
        if let Some(rest) = &self.rest {
            let mut from = ZipArchive::new(Cursor::new(&*rest.file))?;
            for n in rest.entries.iter() {
                zip.raw_copy_file(from.by_index_raw(*n)?)?;
            }
        }
        Ok(zip.finish()?.into_inner())
    }
}

#[derive(Debug)]
pub enum SongError {
    /// 곡 파일이 아니다
    NotASong,
    /// 곡이라고 보기에는 너무 크다
    TooBig,
    /// 상했거나 읽을 줄 모르는 방식으로 묶었다
    Damaged(String),
}

impl fmt::Display for SongError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl error::Error for SongError {}

impl From<ZipError> for SongError {
    fn from(e: ZipError) -> Self {
        Self::Damaged(e.to_string())
    }
}

impl From<std::io::Error> for SongError {
    fn from(e: std::io::Error) -> Self {
        Self::Damaged(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 나중 판이 쓸 만한 항목을 더한 곡 파일
    fn from_the_future(project: &[u8]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zip.start_file("states/abc", stored).unwrap();
        zip.write_all(&[7; 5000]).unwrap();
        zip.start_file(PROJECT, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(project).unwrap();
        zip.start_file("versions/1/이름.txt", SimpleFileOptions::default())
            .unwrap();
        zip.write_all("둘째 후렴".as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    fn entry(file: &[u8], name: &str) -> Vec<u8> {
        let mut zip = ZipArchive::new(Cursor::new(file)).unwrap();
        let mut bytes = Vec::new();
        zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn what_is_written_is_what_is_read() {
        let project = br#"{"format":[1,0]}"#.repeat(1000);
        let file = Song::new(project.clone()).write().unwrap();
        assert!(file.len() < project.len() / 10);
        let back = Song::read(file.clone()).unwrap();
        assert_eq!(back.project, project);
        assert_eq!(back.write().unwrap(), file);
    }

    #[test]
    fn unknown_entries_are_carried_over() {
        let mut song = Song::read(from_the_future(b"old")).unwrap();
        song.project = b"new".to_vec();
        // 두 번 저장해도 그대로다
        let once = song.write().unwrap();
        let twice = Song::read(once).unwrap().write().unwrap();
        assert_eq!(entry(&twice, PROJECT), b"new");
        assert_eq!(entry(&twice, "states/abc"), [7; 5000]);
        assert_eq!(entry(&twice, "versions/1/이름.txt"), "둘째 후렴".as_bytes());
    }

    #[test]
    fn a_small_file_that_blows_up_is_refused() {
        let file = Song::new(vec![b' '; 10_000_000]).write().unwrap();
        assert!(file.len() < 50_000);
        let read = |limit| Song::read_up_to(file.clone().into(), limit);
        assert!(matches!(read(9_999_999), Err(SongError::TooBig)));
        assert!(read(10_000_000).is_ok());
        // 다시 열지 못할 것은 적지도 않는다
        let song = Song::new(vec![b' '; 101]);
        assert!(matches!(song.write_up_to(100), Err(SongError::TooBig)));
        assert!(song.write_up_to(101).is_ok());
    }

    #[test]
    fn other_files_are_not_songs() {
        for file in [&b""[..], b"RIFF....WAVE", br#"{"format":[1,0]}"#] {
            assert!(matches!(Song::read(file), Err(SongError::NotASong)));
        }
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("word/document.xml", SimpleFileOptions::default())
            .unwrap();
        let file = zip.finish().unwrap().into_inner();
        assert!(matches!(Song::read(file), Err(SongError::NotASong)));
    }

    #[test]
    fn a_song_cut_short_is_damaged() {
        let file = from_the_future(b"project");
        let cut = &file[..file.len() - 40];
        assert!(matches!(Song::read(cut), Err(SongError::Damaged(_))));
    }

    /// 항목 여럿이 한 자료를 가리키게 목차를 고친다
    #[test]
    fn entries_that_share_their_data_are_refused() {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for name in [PROJECT, "a", "b"] {
            zip.start_file(name, stored).unwrap();
            zip.write_all(&[1; 1000]).unwrap();
        }
        let mut file = zip.finish().unwrap().into_inner();
        assert!(Song::read(file.clone()).is_ok());
        // 목차의 항목은 PK\x01\x02로 시작하고 42번째 바이트에 자료의 자리를 적는다
        let entries: Vec<usize> = (0..file.len() - 4)
            .filter(|n| file[*n..].starts_with(b"PK\x01\x02"))
            .collect();
        let place = file[entries[1] + 42..entries[1] + 46].to_vec();
        file[entries[2] + 42..entries[2] + 46].copy_from_slice(&place);
        assert!(matches!(Song::read(file), Err(SongError::Damaged(_))));
    }

    #[test]
    fn damaged_files_never_crash() {
        let good = from_the_future(&br#"{"format":[1,0],"n":"#.repeat(300));
        let (mut x, mut opened) = (9u64, 0);
        let mut dice = |sides: usize| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (x >> 33) as usize % sides
        };
        for _ in 0..20_000 {
            let mut bad = good.clone();
            for _ in 0..=dice(4) {
                let at = dice(bad.len());
                match dice(4) {
                    0 => bad.truncate(at.max(1)),
                    1 => bad[at] = [0, 0xff, 0x7f, 0x80][dice(4)],
                    _ => bad[at] ^= 1 << dice(8),
                }
            }
            if let Ok(song) = Song::read(bad) {
                opened += 1;
                let _ = song.write();
            }
        }
        assert!(opened > 100, "{opened}");
    }
}
