//! 창이 생기기 전의 튠도라. 킥을 박자에 맞춰 틀고, 건반으로 치고, 얼마나 믿을 만한지 잰다.

mod args;
mod audio;
mod keys;
mod report;
mod text;

use args::{Args, KeySound};
use audio::{Running, Start};
use keys::Action;
use std::io::{IsTerminal, Write, stdout};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tunedora_base::midi::MidiMsg;
use tunedora_base::ring::{Producer, ring};
use tunedora_base::{Qpc, Sample};
use tunedora_engine::device::Exit;
use tunedora_engine::{ControlMsg, EngineCore, MeterBoard, Plan, Playback, Setup, TransportCmd};
use tunedora_platform::audio::{Com, DefaultWatch};
use tunedora_platform::console::{Console, use_utf8};
use tunedora_platform::midi::{self, MidiInput};
use tunedora_platform::now;

#[cfg(feature = "rt-check")]
#[global_allocator]
static ALLOC: tunedora_base::rt::CheckedAlloc = tunedora_base::rt::CheckedAlloc;

const KICK: &[u8] = include_bytes!("../../../assets/samples/kick.wav");
const KICK_KEY: u8 = 36;
/// 컴퓨터 키보드의 Z가 내는 음. 여기서 킥이 원래 높이로 난다
const LIVE_KEY: u8 = 48;
/// 미디 입력이 쓰는 큐의 번호. 0번은 컴퓨터 키보드다
const MIDI_INPUT: u8 = 1;

fn main() -> ExitCode {
    use_utf8();
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(Some(args)) => args,
        Ok(None) => {
            print!("{}", text::help());
            return ExitCode::SUCCESS;
        }
        Err(arg) => return fail(2, &text::fill(text::BAD_ARG, &[("arg", &arg)])),
    };
    let kick = match args.kick.as_deref().map_or_else(
        || tunedora_media::read_bytes(KICK),
        |path| tunedora_media::read_file(Path::new(path)),
    ) {
        Ok(sample) => Arc::new(sample),
        Err(e) => {
            let path = args.kick.as_deref().unwrap_or_default();
            let words = [("path", path), ("reason", &e.to_string())];
            return fail(2, &text::fill(text::BAD_FILE, &words));
        }
    };
    let console = Console::open();
    if console.is_none() && args.seconds.is_none() {
        return fail(2, text::NO_CONSOLE);
    }
    match App::new(&args, kick) {
        Ok(app) => app.run(console),
        Err(reason) => fail(1, &reason),
    }
}

fn fail(code: u8, message: &str) -> ExitCode {
    eprintln!("{message}");
    ExitCode::from(code)
}

/// 누르는 동안 되풀이할 소리. 한 바퀴가 440Hz다
fn tone() -> Sample {
    let wave = |n: u32| {
        let x = f64::from(n) / 100.0 * std::f64::consts::TAU;
        ((x.sin() + 0.3 * (2.0 * x).sin() + 0.12 * (3.0 * x).sin()) * 0.3) as f32
    };
    Sample {
        rate: 44_000,
        frames: (0..100).map(|n| [wave(n); 2]).collect(),
    }
}

struct App<'a> {
    args: &'a Args,
    _com: Com,
    watch: DefaultWatch,
    seen_defaults: u32,
    control: Producer<ControlMsg>,
    keyboard: Producer<MidiMsg>,
    midi: Option<MidiInput>,
    midi_lost: u32,
    meters: Arc<MeterBoard>,
    engine: Engine,
}

/// 엔진은 늘 한 곳에만 있다. 오디오 스레드가 들고 있거나 메인이 들고 있다
enum Engine {
    Running(Running),
    Resting(Box<EngineCore>),
    Moving,
}

impl<'a> App<'a> {
    fn new(args: &'a Args, kick: Arc<Sample>) -> Result<Self, String> {
        let com = Com::enter().map_err(|e| e.to_string())?;
        let watch = DefaultWatch::new().map_err(|e| e.to_string())?;
        let (control, control_rx) = ring(1024);
        let (keyboard, keyboard_rx) = ring(1024);
        let (_, midi_rx) = ring(1);
        let meters = Arc::new(MeterBoard::default());
        let live = match args.keys {
            KeySound::Kick => (Arc::clone(&kick), LIVE_KEY, Playback::OneShot),
            KeySound::Tone => (Arc::new(tone()), 69, Playback::Loop),
        };
        let core = EngineCore::new(Setup {
            rate: 48_000, // 장치를 열면 그 값으로 바뀐다
            tempo: args.tempo,
            plan: Plan::every_beat(KICK_KEY),
            pattern: (kick, KICK_KEY),
            live,
            control: control_rx,
            inputs: [keyboard_rx, midi_rx].into(),
            meters: Arc::clone(&meters),
        });
        Ok(Self {
            args,
            _com: com,
            watch,
            seen_defaults: 0,
            control,
            keyboard,
            midi: None,
            midi_lost: 0,
            meters,
            engine: Engine::Resting(Box::new(core)),
        })
    }

    fn run(mut self, console: Option<Console>) -> ExitCode {
        self.start();
        if matches!(self.engine, Engine::Resting(_)) && console.is_none() {
            return ExitCode::FAILURE;
        }
        self.send(ControlMsg::Transport(TransportCmd::Play));
        if console.is_some() {
            println!("{}", text::KEYS);
        }

        let began = Instant::now();
        let end = self.args.seconds.map(Duration::from_secs_f64);
        let mut keys = keys::Piano::default();
        let (mut slow, mut settled) = (Duration::ZERO, None);
        let tick = Duration::from_millis(20);
        while end.is_none_or(|end| began.elapsed() < end) {
            match &console {
                Some(console) => {
                    let input = console.next(tick);
                    // 창이 없으므로 글쇠를 읽은 때를 누른 때로 친다
                    let at = now();
                    let mut quit = false;
                    if let Some(input) = input {
                        keys.take(input, |action| match action {
                            Action::Quit => quit = true,
                            action => self.act(action, at),
                        });
                    }
                    if quit {
                        break;
                    }
                }
                None => std::thread::sleep(tick),
            }
            if settled.is_none() && began.elapsed() >= report::SETTLE {
                settled = Some(self.meters.underruns());
            }
            if began.elapsed() >= slow {
                slow = began.elapsed() + Duration::from_millis(500);
                self.look_around();
                self.show_status();
            }
            match self.engine {
                // 오디오 스레드가 죽어서 엔진을 잃었다. 까닭은 그 스레드가 이미 적었다
                Engine::Moving => break,
                Engine::Resting(_) if console.is_none() => break,
                _ => {}
            }
        }
        drop(console);
        clear_line();
        let lost = self.midi.as_ref().map_or(0, MidiInput::lost);
        match self.stop() {
            Some(core) => {
                report::print(&core, &self.meters, settled, lost);
                ExitCode::SUCCESS
            }
            None => ExitCode::FAILURE,
        }
    }

    /// 지금의 기본 장치와, 열리는 첫 미디 입력을 연다
    fn start(&mut self) {
        let Engine::Resting(mut core) = std::mem::replace(&mut self.engine, Engine::Moving) else {
            return;
        };
        self.seen_defaults = self.watch.changes();
        self.open_midi(&mut core);
        self.engine = match audio::start(core, self.args.block, self.args.faults.clone()) {
            Start::Running(running) => {
                let o = &running.opened;
                say(&report::device(o));
                if let Some(want) = self
                    .args
                    .block
                    .wanted(&o.periods)
                    .filter(|w| *w != o.period)
                {
                    let words = [
                        ("want", &*want.to_string()),
                        ("got", &*o.period.to_string()),
                    ];
                    say(&text::fill(text::BLOCK_OTHER, &words));
                }
                if self.meters.no_priority() {
                    say(text::NO_PRIORITY);
                }
                Engine::Running(running)
            }
            Start::Failed(core, reason) => {
                say(&text::fill(text::OPEN_FAILED, &[("reason", &reason)]));
                Engine::Resting(core)
            }
        };
    }

    fn open_midi(&mut self, core: &mut EngineCore) {
        self.midi = None; // 먼저 닫아야 같은 것을 다시 열 수 있다
        self.midi_lost = 0;
        let names = midi::names();
        if names.is_empty() {
            say(text::MIDI_NONE);
        }
        for (n, name) in (0..).zip(names) {
            let (tx, rx) = ring(1024);
            core.set_input(MIDI_INPUT.into(), rx);
            match MidiInput::open(n, tx) {
                Ok(input) => {
                    say(&text::fill(text::MIDI_OPEN, &[("name", &name)]));
                    self.midi = Some(input);
                    return;
                }
                Err(_) => say(&text::fill(text::MIDI_BUSY, &[("name", &name)])),
            }
        }
    }

    /// 오디오 스레드를 끝내고 엔진을 돌려받는다
    fn stop(&mut self) -> Option<Box<EngineCore>> {
        match std::mem::replace(&mut self.engine, Engine::Moving) {
            Engine::Running(running) => running.stop().map(|(core, _)| core),
            Engine::Resting(core) => Some(core),
            Engine::Moving => None,
        }
    }

    fn act(&mut self, action: Action, at: Qpc) {
        match action {
            Action::Note(bytes) => {
                // 큐가 찰 만큼 글쇠를 빨리 칠 수는 없다. 차면 그 글쇠만 안 들린다
                let _ = self.keyboard.push(MidiMsg { at, bytes });
            }
            Action::PlayStop if self.meters.playing() => self.send(ControlMsg::Stop),
            Action::PlayStop => self.send(ControlMsg::Transport(TransportCmd::Play)),
            Action::Panic => self.send(ControlMsg::Panic),
            Action::Restart => {
                if let Some(core) = self.stop() {
                    self.engine = Engine::Resting(core);
                    self.start();
                }
            }
            Action::Quit => {}
        }
    }

    /// 정지와 패닉을 잃으면 안 된다. 큐가 차 있으면 오디오가 비울 때까지 조금 기다린다
    fn send(&mut self, mut msg: ControlMsg) {
        for _ in 0..100 {
            match self.control.push(msg) {
                Ok(()) => return,
                Err(back) => msg = back,
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// 장치가 사라지거나 바뀌었는지 본다
    fn look_around(&mut self) {
        if let Engine::Running(running) = &self.engine
            && running.is_finished()
            && let Engine::Running(running) = std::mem::replace(&mut self.engine, Engine::Moving)
            && let Some((core, exit)) = running.stop()
        {
            match exit {
                Exit::Stopped => {}
                Exit::TimedOut => say(text::EXIT_TIMEOUT),
                Exit::Lost(e) => {
                    let code = format!("{:#010x}", e.0);
                    say(&text::fill(text::EXIT_LOST, &[("code", &code)]));
                }
            }
            self.engine = Engine::Resting(core);
        }
        if self.watch.changes() != self.seen_defaults {
            self.seen_defaults = self.watch.changes();
            say(text::DEFAULT_CHANGED);
        }
        let Some(input) = &self.midi else { return };
        // 뽑혀도 드라이버는 알려 주지 않아서 이름이 남아 있는지 본다
        if !midi::names().contains(&input.name) {
            say(&text::fill(text::MIDI_GONE, &[("name", &input.name)]));
            self.midi = None;
            self.send(ControlMsg::InputGone(MIDI_INPUT));
        } else if input.lost() != self.midi_lost {
            // 떼는 것을 놓쳤을 수 있다. 걸린 노트가 남지 않게 모두 끈다
            self.midi_lost = input.lost();
            self.send(ControlMsg::InputGone(MIDI_INPUT));
        }
    }

    fn show_status(&self) {
        if stdout().is_terminal() {
            print!("\r\x1b[K{}", report::status(&self.meters, self.args.tempo));
            let _ = stdout().flush();
        }
    }
}

fn clear_line() {
    if stdout().is_terminal() {
        print!("\r\x1b[K");
    }
}

/// 상태 줄을 지우고 한 줄 적는다
fn say(line: &str) {
    clear_line();
    println!("{line}");
}
