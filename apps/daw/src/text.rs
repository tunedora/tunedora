//! 콘솔에 나오는 문장. agy가 썼다.

pub const KEYS: &str = "Space: 재생/정지 | Backspace: 울리는 소리 모두 끄기(Panic) | F5: 현재 기본 출력 장치로 다시 시작 | Esc: 종료 | 아래쪽 두 줄 글자 키(Z~, Q~): 건반";
pub const BLOCK_OTHER: &str =
    "요청한 {want}샘플 Block을 장치가 지원하지 않아 {got}샘플로 열었습니다.";
pub const MIDI_NONE: &str = "연결된 MIDI 입력이 없습니다. 컴퓨터 키보드로 연주할 수 있습니다.";
pub const MIDI_OPEN: &str = "MIDI 입력({name})을 사용합니다.";
pub const MIDI_BUSY: &str =
    "MIDI 입력({name})을 열 수 없습니다. 다른 프로그램이 사용 중일 수 있습니다.";
pub const MIDI_GONE: &str = "MIDI 입력({name})이 사라졌습니다. 해당 입력에서 울리던 소리는 껐습니다. 다시 연결하고 F5를 누르면 됩니다.";
pub const NO_PRIORITY: &str = "실시간 우선순위를 얻지 못해 소리가 끊길 수 있습니다.";
pub const DEFAULT_CHANGED: &str = "기본 출력 장치가 바뀌었습니다. 지금은 쓰던 장치로 계속 출력합니다. F5를 누르면 새 장치로 전환합니다.";
pub const EXIT_TIMEOUT: &str =
    "출력 장치가 응답하지 않아 재생을 멈췄습니다. F5를 누르면 다시 시작합니다.";
pub const EXIT_LOST: &str =
    "출력 장치 연결이 끊겨 재생을 멈췄습니다(오류 {code}). F5를 누르면 다시 시작합니다.";
pub const OPEN_FAILED: &str = "출력 장치를 열 수 없습니다: {reason}";
pub const NO_CONSOLE: &str =
    "콘솔이 아니어서 키를 받을 수 없습니다. --seconds로 시간을 지정해 실행하십시오.";
pub const BAD_ARG: &str =
    "{arg}: 알 수 없는 옵션이거나 값이 잘못되었습니다. --help로 사용법을 확인하십시오.";
pub const BAD_FILE: &str = "{path} 파일을 읽을 수 없습니다: {reason}";

pub const BAD_LOG: &str = "{path} 파일에 기록을 쓸 수 없습니다: {reason}";

const OPTIONS: [(&str, &str); 11] = [
    ("--bpm 124", "BPM을 설정합니다(10~999, 기본 124)."),
    (
        "--block default|min|N",
        "Block 길이를 설정합니다(default, min 또는 샘플 수).",
    ),
    (
        "--spare N",
        "장치에 미리 채워 둘 여분의 Block 수를 설정합니다(기본 0). 늘리면 연산이 늦어 생기는 끊김은 줄고 latency는 커지며, 장치가 지원하는 한도까지만 적용됩니다.",
    ),
    (
        "--kick FILE",
        "Kick으로 사용할 WAV 또는 FLAC 파일을 지정합니다.",
    ),
    (
        "--keys kick|tone",
        "건반 소리를 선택합니다. kick은 Kick을 음에 맞춰 재생하고, tone은 누르는 동안 이어지는 소리를 냅니다.",
    ),
    (
        "--seconds N",
        "이 시간이 지나면 종료하고 측정값을 표시합니다.",
    ),
    (
        "--log FILE",
        "Block마다 측정한 시각을 CSV 파일로 기록합니다.",
    ),
    (
        "--test-skip N,N",
        "시험용입니다. 이 번호의 Block 쓰기를 일부러 건너뜁니다.",
    ),
    (
        "--test-late N:MS",
        "시험용입니다. 이 번호의 Block을 일부러 늦게 씁니다(번호:밀리초).",
    ),
    (
        "--test-mute",
        "시험용입니다. 소리를 계산만 하고 스피커로는 내지 않습니다.",
    ),
    (
        "--test-effects",
        "시험용입니다. Windows와 드라이버의 음향 효과를 거쳐 소리를 냅니다. 평소에는 거치지 않습니다.",
    ),
];

pub fn help() -> String {
    let options = OPTIONS
        .map(|(name, what)| format!("  {name:<24}{what}\n"))
        .concat();
    format!("tunedora [OPTIONS]\n\n{options}\n{KEYS}\n")
}

/// `{이름}`을 값으로 바꾼다
pub fn fill(text: &str, words: &[(&str, &str)]) -> String {
    words.iter().fold(text.to_owned(), |s, (name, value)| {
        s.replace(&format!("{{{name}}}"), value)
    })
}
