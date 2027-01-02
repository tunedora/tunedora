use std::time::Duration;
use tunedora_engine::beat::Tempo;
use tunedora_platform::audio::{Period, Periods};

pub struct Args {
    pub tempo: Tempo,
    pub block: Block,
    /// 늘 미리 넣어 둘 여분의 블록 수
    pub spare: u32,
    pub kick: Option<String>,
    pub keys: KeySound,
    pub seconds: Option<f64>,
    pub faults: Faults,
    /// 블록마다의 시각을 적을 파일
    pub log: Option<String>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Block(pub Period);

impl Block {
    /// 부탁한 길이. 장치에 맡겼으면 없다
    pub fn wanted(self, periods: &Periods) -> Option<u32> {
        match self.0 {
            Period::Default => None,
            Period::Min => Some(periods.min),
            Period::Near(n) => Some(n),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum KeySound {
    Kick,
    Tone,
}

/// 시험할 때 일부러 낼 고장
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Faults {
    pub skip: Vec<u64>,
    pub late: Vec<(u64, Duration)>,
    /// 계산만 하고 무음을 낸다
    pub mute: bool,
    /// Windows의 음향 효과를 거친다
    pub effects: bool,
}

impl Args {
    /// 쓰는 법을 물었으면 `None`. 틀렸으면 그 옵션을 돌려준다
    pub fn parse(mut raw: impl Iterator<Item = String>) -> Result<Option<Self>, String> {
        let mut args = Self {
            tempo: Tempo::from_bpm(124.0).ok_or("--bpm")?,
            block: Block(Period::Default),
            spare: 0,
            kick: None,
            keys: KeySound::Kick,
            seconds: None,
            faults: Faults::default(),
            log: None,
        };
        while let Some(name) = raw.next() {
            if matches!(&*name, "--help" | "-h") {
                return Ok(None);
            }
            if name == "--test-mute" {
                args.faults.mute = true;
                continue;
            }
            if name == "--test-effects" {
                args.faults.effects = true;
                continue;
            }
            let value = raw.next().ok_or_else(|| name.clone())?;
            args.set(&name, &value)
                .ok_or_else(|| format!("{name} {value}"))?;
        }
        Ok(Some(args))
    }

    fn set(&mut self, name: &str, value: &str) -> Option<()> {
        match name {
            "--bpm" => self.tempo = Tempo::from_bpm(value.parse().ok()?)?,
            "--block" => {
                self.block = Block(match value {
                    "default" => Period::Default,
                    "min" => Period::Min,
                    n => Period::Near(n.parse().ok().filter(|n| (1..=8192).contains(n))?),
                });
            }
            "--spare" => self.spare = value.parse().ok().filter(|n| *n <= 8)?,
            "--log" => self.log = Some(value.to_owned()),
            "--kick" => self.kick = Some(value.to_owned()),
            "--keys" => {
                self.keys = match value {
                    "kick" => KeySound::Kick,
                    "tone" => KeySound::Tone,
                    _ => return None,
                };
            }
            "--seconds" => {
                let seconds = value.parse().ok()?;
                self.seconds = Some(seconds).filter(|s| (0.1..=86_400.0).contains(s));
                self.seconds?;
            }
            "--test-skip" => {
                self.faults.skip = value
                    .split(',')
                    .map(|n| n.parse().ok())
                    .collect::<Option<_>>()?;
            }
            "--test-late" => {
                let one = |s: &str| {
                    let (n, ms) = s.split_once(':')?;
                    let ms = Some(ms.parse().ok()?).filter(|ms| *ms <= 2000)?;
                    Some((n.parse().ok()?, Duration::from_millis(ms)))
                };
                self.faults.late = value.split(',').map(one).collect::<Option<_>>()?;
            }
            _ => return None,
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Option<Args>, String> {
        Args::parse(line.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn reads_every_option() {
        let a = parse(
            "--bpm 127.5 --block 256 --keys tone --seconds 3 --test-skip 5,9 --test-mute --test-late 7:14",
        )
        .unwrap()
        .unwrap();
        assert_eq!(a.tempo.bpm(), 127.5);
        assert_eq!(a.block, Block(Period::Near(256)));
        assert_eq!((a.keys, a.seconds), (KeySound::Tone, Some(3.0)));
        assert!(a.faults.mute);
        assert_eq!(a.faults.skip, [5, 9]);
        assert_eq!(a.faults.late, [(7, Duration::from_millis(14))]);
    }

    #[test]
    fn names_what_is_wrong() {
        assert!(parse("--help").unwrap().is_none());
        for bad in [
            "--bpm 0",
            "--bpm NaN",
            "--block 0",
            "--seconds -1",
            "--seconds inf",
            "--keys piano",
            "--test-late 7",
            "--what 1",
        ] {
            assert_eq!(parse(bad).err().as_deref(), Some(bad));
        }
        assert_eq!(parse("--bpm").err().as_deref(), Some("--bpm"));
    }
}
