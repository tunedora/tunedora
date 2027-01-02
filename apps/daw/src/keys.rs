use tunedora_platform::console::{Input, KeyEvent};

pub enum Action {
    Note([u8; 3]),
    PlayStop,
    Panic,
    Restart,
    Quit,
}

const BACKSPACE: u16 = 0x08;
const ESCAPE: u16 = 0x1b;
const SPACE: u16 = 0x20;
const F5: u16 = 0x74;
/// 아래 두 줄은 Z가 도, 위 두 줄은 Q가 그보다 한 옥타브 위의 도다. `,` `.` `/` `;`는 번호가 글자와 다르다
const LOWER: [u16; 17] = [
    b'Z' as u16,
    b'S' as u16,
    b'X' as u16,
    b'D' as u16,
    b'C' as u16,
    b'V' as u16,
    b'G' as u16,
    b'B' as u16,
    b'H' as u16,
    b'N' as u16,
    b'J' as u16,
    b'M' as u16,
    0xbc,
    b'L' as u16,
    0xbe,
    0xba,
    0xbf,
];
const UPPER: [u16; 17] = [
    b'Q' as u16,
    b'2' as u16,
    b'W' as u16,
    b'3' as u16,
    b'E' as u16,
    b'R' as u16,
    b'5' as u16,
    b'T' as u16,
    b'6' as u16,
    b'Y' as u16,
    b'7' as u16,
    b'U' as u16,
    b'I' as u16,
    b'9' as u16,
    b'O' as u16,
    b'0' as u16,
    b'P' as u16,
];
const VELOCITY: u8 = 100;

/// 컴퓨터 키보드를 건반으로 쓴다
#[derive(Default)]
pub struct Piano {
    /// 누르고 있는 글쇠. Windows는 누르고 있으면 누름을 되풀이해서 보낸다
    held: Vec<u16>,
}

impl Piano {
    /// 글쇠 하나가 여러 일이 될 수 있다. 초점을 잃으면 누르던 건반을 모두 뗀다
    pub fn take(&mut self, input: Input, mut act: impl FnMut(Action)) {
        match input {
            Input::Key(key) => {
                if let Some(action) = self.press(key) {
                    act(action);
                }
            }
            Input::FocusLost => {
                let held = std::mem::take(&mut self.held);
                let notes = held.into_iter().filter_map(note_of);
                notes.for_each(|n| act(Action::Note([0x80, n, VELOCITY])));
            }
        }
    }

    fn press(&mut self, key: KeyEvent) -> Option<Action> {
        if key.ctrl && key.down {
            // 다른 프로그램의 단축키가 건반으로 들어오지 않게 한다
            return (key.code == u16::from(b'C')).then_some(Action::Quit);
        }
        let repeat = self.held.contains(&key.code);
        if key.down {
            if repeat {
                return None;
            }
            self.held.push(key.code);
        } else {
            self.held.retain(|k| *k != key.code);
        }
        if let Some(note) = note_of(key.code) {
            let status = if key.down { 0x90 } else { 0x80 };
            return Some(Action::Note([status, note, VELOCITY]));
        }
        match key.code {
            _ if !key.down => None,
            SPACE => Some(Action::PlayStop),
            BACKSPACE => Some(Action::Panic),
            F5 => Some(Action::Restart),
            ESCAPE => Some(Action::Quit),
            _ => None,
        }
    }
}

fn note_of(code: u16) -> Option<u8> {
    let find = |row: &[u16], first: u8| {
        let n = row.iter().position(|k| *k == code)?;
        Some(first + n as u8)
    };
    find(&LOWER, crate::song::LIVE_KEY).or_else(|| find(&UPPER, crate::song::LIVE_KEY + 12))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(down: bool, code: u16) -> KeyEvent {
        KeyEvent {
            down,
            ctrl: false,
            code,
        }
    }

    #[test]
    fn holding_a_key_is_one_note() {
        let mut p = Piano::default();
        let z = u16::from(b'Z');
        assert!(matches!(
            p.press(key(true, z)),
            Some(Action::Note([0x90, 48, _]))
        ));
        assert!(p.press(key(true, z)).is_none());
        assert!(matches!(
            p.press(key(false, z)),
            Some(Action::Note([0x80, 48, _]))
        ));
    }

    #[test]
    fn losing_focus_releases_every_key() {
        let mut p = Piano::default();
        for code in *b"ZXC" {
            p.press(key(true, code.into()));
        }
        let mut released = Vec::new();
        p.take(Input::FocusLost, |a| {
            if let Action::Note([0x80, note, _]) = a {
                released.push(note);
            }
        });
        assert_eq!(released, [48, 50, 52]);
        assert!(p.press(key(true, u16::from(b'Z'))).is_some());
    }

    #[test]
    fn ctrl_c_quits_and_other_shortcuts_are_silent() {
        let mut p = Piano::default();
        let ctrl = |code: u8| KeyEvent {
            down: true,
            ctrl: true,
            code: code.into(),
        };
        assert!(matches!(p.press(ctrl(b'C')), Some(Action::Quit)));
        assert!(p.press(ctrl(b'V')).is_none());
    }

    #[test]
    fn rows_are_an_octave_apart() {
        assert_eq!(note_of(u16::from(b'M')), Some(59));
        assert_eq!(note_of(0xbc), Some(60));
        assert_eq!(note_of(u16::from(b'Q')), Some(60));
        assert_eq!(note_of(u16::from(b'A')), None);
    }
}
