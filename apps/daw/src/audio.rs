//! 오디오 스레드를 띄우고 거둔다.

use crate::args::{Block, Faults};
use std::sync::Arc;
#[allow(clippy::disallowed_types, reason = "소리를 내기 시작하기 전에만 쓴다")]
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tunedora_base::Qpc;
use tunedora_engine::EngineCore;
use tunedora_engine::device::{self, Exit, Lost, OutputPort, StreamClock};
use tunedora_platform::audio::{Com, Output, Periods, Wake};
use tunedora_platform::{event::Event, now, thread::RealtimeThread};

pub struct Opened {
    pub name: String,
    pub rate: u32,
    pub channels: u32,
    pub period: u32,
    pub periods: Periods,
    pub raw: bool,
    pub spare: u32,
}

/// 장치를 열어 두고 엔진을 기다리는 오디오 스레드.
///
/// 샘플레이트를 알아야 엔진을 만들 수 있는데, 장치는 쓰는 스레드에서 열어야 한다. 그래서 둘로 나눈다.
#[allow(clippy::disallowed_types, reason = "소리를 내기 시작하기 전에만 쓴다")]
pub struct Waiting {
    give: Sender<Box<EngineCore>>,
    started: Receiver<Result<Opened, String>>,
    running: Running,
}

pub struct Running {
    stop: Arc<Event>,
    thread: JoinHandle<Option<Ran>>,
    pub opened: Opened,
}

/// 돌려받은 엔진과 끝난 까닭
pub type Ran = (Box<EngineCore>, Exit);

impl Running {
    /// 스스로 끝났나. 장치가 사라지면 그렇게 된다
    pub fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    /// 멈추고 엔진을 돌려받는다. 오디오 스레드가 죽었으면 없다
    pub fn stop(self) -> Option<Ran> {
        self.stop.set();
        self.thread.join().ok()?
    }
}

impl Waiting {
    pub fn rate(&self) -> u32 {
        self.running.opened.rate
    }

    /// 엔진을 넘기고 튼다
    pub fn start(self, core: EngineCore) -> Result<Running, String> {
        let _ = self.give.send(Box::new(core));
        match self.started.recv().map_err(|e| e.to_string()).flatten() {
            Ok(_) => Ok(self.running),
            Err(reason) => {
                self.running.stop();
                Err(reason)
            }
        }
    }
}

/// 기본 출력 장치를 연다. 열렸는지 알 때까지 기다린다
pub fn open_device(block: Block, spare: u32, faults: Faults) -> Result<Waiting, String> {
    let stop = Arc::new(Event::new().map_err(|e| e.to_string())?);
    let heard = Arc::clone(&stop);
    // 채널 둘은 소리를 내기 전에만 쓴다. 그 뒤에는 만지지 않는다
    let (tell, started) = mpsc::channel();
    let (give, given) = mpsc::channel::<Box<EngineCore>>();
    let thread = thread::spawn(move || {
        let mut port = match open(block, spare, heard, faults) {
            Ok(port) => port,
            Err(e) => {
                let _ = tell.send(Err(e.to_string()));
                return None;
            }
        };
        let _ = tell.send(Ok(port.opened()));
        let mut core = given.recv().ok()?;
        let realtime = RealtimeThread::enter();
        core.meters().set_no_priority(!realtime.has_priority());
        let result = port.output.start(port.written as u32);
        let failed = result.is_err();
        let result = result.map(|()| port.opened());
        let _ = tell.send(result.map_err(|e| e.to_string()));
        drop((tell, given));
        // 엔진에는 플러그인이 들어 있어서 어떻게 끝나든 메인이 돌려받아 버린다
        let exit = match failed {
            true => Exit::Stopped,
            false => device::run(&mut port, &mut core),
        };
        Some((core, exit))
    });
    let opened = started.recv().map_err(|e| e.to_string())??;
    Ok(Waiting {
        give,
        started,
        running: Running {
            stop,
            thread,
            opened,
        },
    })
}

fn open(block: Block, spare: u32, stop: Arc<Event>, faults: Faults) -> windows_core::Result<Port> {
    let com = Com::enter()?;
    let output = Output::open(block.0, !faults.effects)?;
    // 장치 버퍼에 들어가는 만큼만 둔다
    let spare = spare.min((output.buffer / output.period).saturating_sub(1));
    Ok(Port {
        written: u64::from(output.period * (1 + spare)), // 틀 때 무음을 먼저 넣는다
        spare,
        output,
        stop,
        faults,
        block: 0,
        _com: com,
    })
}

/// 엔진이 아는 모양으로 장치를 감싼다
struct Port {
    output: Output,
    stop: Arc<Event>,
    faults: Faults,
    block: u64,
    spare: u32,
    written: u64,
    /// 장치보다 나중에 사라져야 한다
    _com: Com,
}

impl Port {
    fn opened(&self) -> Opened {
        let o = &self.output;
        Opened {
            name: o.name.clone(),
            rate: o.rate,
            channels: o.channels,
            period: o.period,
            periods: o.periods,
            raw: o.raw,
            spare: self.spare,
        }
    }
}

fn lost(e: windows_core::Error) -> Lost {
    Lost(e.code().0)
}

impl OutputPort for Port {
    fn rate(&self) -> u32 {
        self.output.rate
    }

    fn channels(&self) -> usize {
        self.output.channels as usize
    }

    fn period(&self) -> u32 {
        self.output.period
    }

    fn buffer(&self) -> u32 {
        self.output.buffer
    }

    fn spare(&self) -> u32 {
        self.spare
    }

    fn now(&self) -> Qpc {
        now()
    }

    fn wait(&mut self, limit: Duration) -> Result<device::Wake, Lost> {
        match self.output.wait(&self.stop, limit) {
            Ok(Wake::Ready) => Ok(device::Wake::Ready),
            Ok(Wake::Stop) => Ok(device::Wake::Stop),
            Ok(Wake::TimedOut) => Ok(device::Wake::TimedOut),
            Err(e) => Err(lost(e)),
        }
    }

    fn padding(&mut self) -> Result<u32, Lost> {
        self.output.padding().map_err(lost)
    }

    fn clock(&mut self) -> Option<StreamClock> {
        let p = self.output.played()?;
        Some(StreamClock {
            played: p.frames,
            at: p.at,
            written: self.written,
        })
    }

    fn write(&mut self, frames: u32, fill: &mut dyn FnMut(&mut [f32])) -> Result<(), Lost> {
        let n = self.block;
        self.block += 1;
        if let Some((_, wait)) = self.faults.late.iter().find(|(b, _)| *b == n) {
            // 시험할 때만 여기로 온다
            thread::sleep(*wait);
        }
        if self.faults.skip.contains(&n) {
            return Ok(());
        }
        let mute = self.faults.mute;
        let fill = &mut |out: &mut [f32]| {
            fill(out);
            if mute {
                out.fill(0.0);
            }
        };
        self.output.write(frames, fill).map_err(lost)?;
        self.written += u64::from(frames);
        Ok(())
    }
}
