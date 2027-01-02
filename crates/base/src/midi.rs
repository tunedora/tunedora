use crate::Qpc;

/// 미디 한 조각과 그것이 들어온 시각. 16바이트다
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MidiMsg {
    pub at: Qpc,
    pub bytes: [u8; 3],
}

/// 지금 읽는 것만. 나머지는 건너뛴다
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MidiEvent {
    NoteOn {
        channel: u8,
        key: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        key: u8,
    },
    /// CC120과 CC123
    AllOff {
        channel: u8,
    },
}

impl MidiMsg {
    pub fn event(self) -> Option<MidiEvent> {
        let [status, a, b] = self.bytes;
        let (channel, key) = (status & 0x0f, a & 0x7f);
        match (status & 0xf0, b & 0x7f) {
            // 세기가 0인 Note-On은 Note-Off다
            (0x90, 0) | (0x80, _) => Some(MidiEvent::NoteOff { channel, key }),
            (0x90, velocity) => Some(MidiEvent::NoteOn {
                channel,
                key,
                velocity,
            }),
            (0xb0, _) if key == 120 || key == 123 => Some(MidiEvent::AllOff { channel }),
            _ => None,
        }
    }
}

const _: () = assert!(size_of::<MidiMsg>() == 16);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_knows() {
        let read = |bytes| MidiMsg { at: Qpc(0), bytes }.event();
        let off = Some(MidiEvent::NoteOff {
            channel: 2,
            key: 60,
        });
        assert_eq!(
            read([0x92, 60, 100]),
            Some(MidiEvent::NoteOn {
                channel: 2,
                key: 60,
                velocity: 100
            })
        );
        assert_eq!(read([0x92, 60, 0]), off);
        assert_eq!(read([0x82, 60, 64]), off);
        assert_eq!(read([0xb0, 123, 0]), Some(MidiEvent::AllOff { channel: 0 }));
        assert_eq!(read([0xb0, 1, 64]), None);
        assert_eq!(read([0xf8, 0, 0]), None);
    }
}
