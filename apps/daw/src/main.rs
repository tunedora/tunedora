//! 창이 생기기 전의 튠도라. 킥을 박자에 맞춰 틀고, 건반으로 치고, 얼마나 믿을 만한지 잰다.

mod args;
mod audio;
mod keys;
mod report;
mod song;
mod text;

use args::Args;
use audio::Running;
use keys::Action;
use song::Demo;
use std::io::{IsTerminal, Write, stdout};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tunedora_app::rack::Rack;
use tunedora_base::midi::MidiMsg;
use tunedora_base::ring::{Consumer, Producer, ring};
use tunedora_base::{Qpc, Sample};
use tunedora_engine::device::Exit;
use tunedora_engine::{Conductor, ControlMsg, EngineCore, MeterBoard, TransportCmd};
use tunedora_platform::audio::{Com, DefaultWatch};
use tunedora_platform::console::{Console, use_utf8};
use tunedora_platform::midi::{self, MidiInput};
use tunedora_platform::now;

#[cfg(feature = "rt-check")]
#[global_allocator]
static ALLOC: tunedora_base::rt::CheckedAlloc = tunedora_base::rt::CheckedAlloc;

const KICK: &[u8] = include_bytes!("../../../assets/samples/kick.wav");
/// 기록할 블록 수. 10ms 블록으로 40분이 넘는다
const LOG_BLOCKS: usize = 1 << 18;
/// 미디 입력이 쓰는 큐의 번호. 0번은 컴퓨터 키보드다
const MIDI_INPUT: u8 = 1;

fn main() -> ExitCode {
    use_utf8();
    now(); // 처음 한 번은 락을 잡는다. 오디오 스레드보다 먼저 부른다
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
        Ok(sample) => sample,
        Err(e) => {
            let path = args.kick.as_deref().unwrap_or_default();
            let words = [("path", path), ("reason", &e.to_string())];
            return fail(2, &text::fill(text::BAD_FILE, &words));
        }
    };
    // 쓸 수 없는 자리면 다 재기 전에 안다
    if let Some(path) = &args.log
        && let Err(e) = std::fs::File::create(path)
    {
        let words = [("path", &**path), ("reason", &*e.to_string())];
        return fail(2, &text::fill(text::BAD_LOG, &words));
    }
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

struct App<'a> {
    args: &'a Args,
    watch: DefaultWatch,
    seen_defaults: u32,
    demo: Demo,
    rack: Rack,
    kick: Arc<Sample>,
    conductor: Option<Conductor>,
    keyboard: Option<Producer<MidiMsg>>,
    midi: Option<MidiInput>,
    /// 열 때 이름이 같던 미디 입력의 수. 줄면 어느 것이 뽑혔는지 알 수 없다
    midi_twins: usize,
    midi_lost: u32,
    meters: Arc<MeterBoard>,
    /// 소리를 내는 중이 아니면 없다
    running: Option<Running>,
    /// 마지막으로 돌려받은 엔진. 잰 것이 들어 있다
    last: Option<Box<EngineCore>>,
    /// 오디오 스레드가 죽었다
    dead: bool,
    /// 위의 COM 객체가 모두 사라진 뒤에 닫아야 한다
    _com: Com,
}

impl<'a> App<'a> {
    fn new(args: &'a Args, kick: Sample) -> Result<Self, String> {
        let com = Com::enter().map_err(|e| e.to_string())?;
        let watch = DefaultWatch::new().map_err(|e| e.to_string())?;
        let demo = song::demo(args.tempo.bpm(), &kick).map_err(|e| e.to_string())?;
        Ok(Self {
            args,
            watch,
            seen_defaults: 0,
            demo,
            rack: Rack::open().map_err(|e| format!("{e:?}"))?,
            kick: Arc::new(kick),
            conductor: None,
            keyboard: None,
            midi: None,
            midi_twins: 0,
            midi_lost: 0,
            meters: Arc::new(MeterBoard::default()),
            running: None,
            last: None,
            dead: false,
            _com: com,
        })
    }

    fn run(mut self, console: Option<Console>) -> ExitCode {
        self.start();
        if self.running.is_none() && console.is_none() {
            return ExitCode::FAILURE;
        }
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
            if let Some(conductor) = &mut self.conductor {
                conductor.tick();
            }
            if settled.is_none() && began.elapsed() >= report::SETTLE {
                settled = Some(self.meters.underruns());
            }
            if began.elapsed() >= slow {
                slow = began.elapsed() + Duration::from_millis(500);
                self.look_around();
                self.show_status();
            }
            // 죽은 까닭은 그 스레드가 이미 적었다
            if self.dead || (self.running.is_none() && console.is_none()) {
                break;
            }
        }
        // 키를 받을 사람이 없는데 장치를 잃었으면 부탁받은 시간을 채우지 못한 것이다
        let whole = console.is_some() || self.running.is_some();
        drop(console);
        clear_line();
        let lost = self.midi.as_ref().map_or(0, MidiInput::lost);
        self.stop();
        let Some(core) = self.last.take().filter(|_| !self.dead) else {
            return ExitCode::FAILURE;
        };
        report::print(&core, &self.meters, settled, lost);
        if let Some(path) = &self.args.log
            && let Err(e) = report::write_log(Path::new(path), &core.stats.blocks)
        {
            let words = [("path", &**path), ("reason", &*e.to_string())];
            return fail(1, &text::fill(text::BAD_LOG, &words));
        }
        if whole {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }

    /// 지금의 기본 장치와, 열리는 첫 미디 입력을 연다
    fn start(&mut self) {
        self.seen_defaults = self.watch.changes();
        let (args, faults) = (self.args, self.args.faults.clone());
        let waiting = match audio::open_device(args.block, args.spare, faults) {
            Ok(waiting) => waiting,
            Err(reason) => {
                return say(&text::fill(text::OPEN_FAILED, &[("reason", &reason)]));
            }
        };
        let rate = waiting.rate();
        let (keyboard, keyboard_rx) = ring(1024);
        let midi_rx = self.open_midi();
        let project = self.demo.project.clone();
        let inputs = [keyboard_rx, midi_rx].into();
        let meters = Arc::clone(&self.meters);
        let (mut conductor, mut core) =
            Conductor::new(project, rate, inputs, meters, self.rack.instruments());
        conductor.add_sound(self.demo.kick, Arc::clone(&self.kick));
        conductor.send(ControlMsg::Keys(Some(self.demo.keys)));
        conductor.tick();
        match &self.last {
            // 틀던 자리에서 이어 간다. 멈춰 있었으면 멈춘 채다
            Some(old) => core.resume(old),
            None => conductor.transport(TransportCmd::Play),
        }
        if args.log.is_some() {
            core.stats.blocks.reserve_exact(LOG_BLOCKS);
        }
        let running = match waiting.start(core) {
            Ok(running) => running,
            Err(reason) => {
                return say(&text::fill(text::OPEN_FAILED, &[("reason", &reason)]));
            }
        };
        let o = &running.opened;
        say(&report::device(o));
        let want = args.block.wanted(&o.periods);
        if let Some(want) = want.filter(|w| *w != o.period) {
            let words = [
                ("want", &*want.to_string()),
                ("got", &*o.period.to_string()),
            ];
            say(&text::fill(text::BLOCK_OTHER, &words));
        }
        if self.meters.no_priority() {
            say(text::NO_PRIORITY);
        }
        (self.conductor, self.keyboard) = (Some(conductor), Some(keyboard));
        self.running = Some(running);
    }

    /// 열리는 것이 없으면 아무것도 들어오지 않는 큐를 준다
    fn open_midi(&mut self) -> Consumer<MidiMsg> {
        self.midi = None; // 먼저 닫아야 같은 것을 다시 열 수 있다
        self.midi_lost = 0;
        let names = midi::names();
        if names.is_empty() {
            say(text::MIDI_NONE);
        }
        for (n, name) in (0..).zip(&names) {
            let (tx, rx) = ring(1024);
            match MidiInput::open(n, tx) {
                Ok(input) => {
                    say(&text::fill(text::MIDI_OPEN, &[("name", name)]));
                    self.midi_twins = count(&names, name);
                    self.midi = Some(input);
                    return rx;
                }
                Err(_) => say(&text::fill(text::MIDI_BUSY, &[("name", name)])),
            }
        }
        ring(1).1
    }

    /// 오디오 스레드를 끝내고 엔진을 돌려받는다
    fn stop(&mut self) -> Option<Exit> {
        let running = self.running.take()?;
        let ran = running.stop();
        // 지휘자는 엔진과 짝이다. 다시 틀 때 새로 만든다. 소리의 마지막 주인이므로 오디오가 멎은 뒤에 버린다
        (self.conductor, self.keyboard) = (None, None);
        let Some((core, exit)) = ran else {
            self.dead = true;
            return None;
        };
        self.last = Some(core);
        Some(exit)
    }

    fn act(&mut self, action: Action, at: Qpc) {
        if let Action::Restart = action {
            self.stop();
            return self.start();
        }
        // 장치가 없으면 들을 엔진도 없다
        let (Some(conductor), Some(keyboard)) = (&mut self.conductor, &mut self.keyboard) else {
            return;
        };
        match action {
            Action::Note(bytes) => {
                // 큐가 찰 만큼 글쇠를 빨리 칠 수는 없다. 차면 그 글쇠만 안 들린다
                let _ = keyboard.push(MidiMsg { at, bytes });
            }
            Action::PlayStop if self.meters.playing() => conductor.transport(TransportCmd::Stop),
            Action::PlayStop => conductor.transport(TransportCmd::Play),
            Action::Panic => conductor.send(ControlMsg::Panic),
            Action::Restart | Action::Quit => {}
        }
    }

    /// 장치가 사라지거나 바뀌었는지 본다
    fn look_around(&mut self) {
        if self.running.as_ref().is_some_and(Running::is_finished) {
            match self.stop() {
                None | Some(Exit::Stopped) => {}
                Some(Exit::TimedOut) => say(text::EXIT_TIMEOUT),
                Some(Exit::Lost(e)) => {
                    let code = format!("{:#010x}", e.0);
                    say(&text::fill(text::EXIT_LOST, &[("code", &code)]));
                }
            }
        }
        if self.watch.changes() != self.seen_defaults {
            self.seen_defaults = self.watch.changes();
            if self.running.is_some() {
                say(text::DEFAULT_CHANGED);
            }
        }
        let Some(input) = &self.midi else { return };
        // 뽑혀도 드라이버는 알려 주지 않아서 이름이 남아 있는지 본다
        let twins = count(&midi::names(), &input.name);
        let gone = twins < self.midi_twins;
        self.midi_twins = twins;
        let lost = input.lost();
        if gone {
            say(&text::fill(text::MIDI_GONE, &[("name", &input.name)]));
            self.midi = None;
        } else if lost == self.midi_lost {
            return;
        }
        // 떼는 것을 놓쳤을 수 있다. 걸린 노트가 남지 않게 모두 끈다
        self.midi_lost = lost;
        if let Some(conductor) = &mut self.conductor {
            conductor.send(ControlMsg::InputGone(MIDI_INPUT));
        }
    }

    fn show_status(&self) {
        if stdout().is_terminal() {
            print!("\r\x1b[K{}", report::status(&self.meters, self.args.tempo));
            let _ = stdout().flush();
        }
    }
}

fn count(names: &[String], name: &str) -> usize {
    names.iter().filter(|n| *n == name).count()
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
