use std::fs::File;
use std::io::{self, Cursor};
use std::path::Path;
use std::{error, fmt};
use symphonia::core::errors::Error;
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::{MediaSource, MediaSourceStream};
use tunedora_base::Sample;

/// 소리 파일을 통째로 읽어 메모리에 올린다
pub fn read_file(path: &Path) -> Result<Sample, ReadError> {
    read(Box::new(File::open(path)?))
}

/// 프로그램에 함께 넣은 소리
pub fn read_bytes(bytes: &'static [u8]) -> Result<Sample, ReadError> {
    read(Box::new(Cursor::new(bytes)))
}

fn read(source: Box<dyn MediaSource>) -> Result<Sample, ReadError> {
    let stream = MediaSourceStream::new(source, Default::default());
    let mut format = symphonia::default::get_probe().probe(
        &Hint::new(),
        stream,
        Default::default(),
        Default::default(),
    )?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or(ReadError::NoAudio)?;
    let id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio());
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params.ok_or(ReadError::NoAudio)?, &Default::default())?;

    let (mut rate, mut frames, mut block) = (None, Vec::new(), Vec::<f32>::new());
    while let Some(packet) = format.next_packet()? {
        if packet.track_id != id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(audio) => audio,
            // 상한 조각 하나는 건너뛰고 나머지를 읽는다
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.into()),
        };
        let channels = audio.spec().channels().count().max(1);
        rate = Some(audio.spec().rate());
        audio.copy_to_vec_interleaved(&mut block);
        // 셋째 채널부터는 버린다
        frames.extend(
            block
                .chunks_exact(channels)
                .map(|f| [f[0], *f.get(1).unwrap_or(&f[0])]),
        );
    }
    match rate {
        Some(rate) if rate > 0 && !frames.is_empty() => Ok(Sample {
            rate,
            frames: frames.into(),
        }),
        _ => Err(ReadError::NoAudio),
    }
}

#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    /// 읽을 줄 아는 형식이 아니거나 파일이 상했다
    Format(Error),
    /// 소리가 들어 있지 않다
    NoAudio,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Format(e) => e.fmt(f),
            Self::NoAudio => f.write_str("no audio in the file"),
        }
    }
}

impl error::Error for ReadError {}

impl From<io::Error> for ReadError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<Error> for ReadError {
    fn from(e: Error) -> Self {
        match e {
            Error::IoError(e) => Self::Io(e),
            e => Self::Format(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 16비트 WAV를 손으로 짓는다
    fn wav(rate: u32, channels: u16, samples: &[i16]) -> &'static [u8] {
        let data = samples.len() as u32 * 2;
        let align = channels * 2;
        let mut b = b"RIFF".to_vec();
        b.extend((36 + data).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(channels.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend((rate * u32::from(align)).to_le_bytes());
        b.extend(align.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend(data.to_le_bytes());
        b.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        b.leak()
    }

    #[test]
    fn mono_goes_to_both_sides() {
        let s = read_bytes(wav(44_100, 1, &[0, 16_384, -32_768])).unwrap();
        assert_eq!(s.rate, 44_100);
        assert_eq!(*s.frames, [[0.0; 2], [0.5; 2], [-1.0; 2]]);
    }

    #[test]
    fn stereo_keeps_its_sides() {
        let s = read_bytes(wav(48_000, 2, &[16_384, 0, 0, -16_384])).unwrap();
        assert_eq!(*s.frames, [[0.5, 0.0], [0.0, -0.5]]);
    }

    #[test]
    fn long_files_keep_every_frame() {
        let many: Vec<i16> = (0..100_000).map(|n| (n % 1000) as i16).collect();
        let s = read_bytes(wav(48_000, 1, &many)).unwrap();
        assert_eq!(s.frames.len(), many.len());
        assert_eq!(s.frames[99_999][0], 999.0 / 32_768.0);
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(read_bytes(b"this is not a sound file at all").is_err());
        assert!(read_bytes(wav(48_000, 1, &[])).is_err());
        assert!(matches!(
            read_file(Path::new("no-such-file.wav")),
            Err(ReadError::Io(_))
        ));
    }
}
