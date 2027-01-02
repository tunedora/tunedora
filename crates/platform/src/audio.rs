//! WASAPI 공유 모드 출력.

use crate::event::{Event, wait_any};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tunedora_base::Qpc;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{FALSE, PROPERTYKEY};
use windows::Win32::Media::Audio::{
    AUDCLNT_E_ENGINE_PERIODICITY_LOCKED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMOPTIONS_RAW, AudioCategory_Other, AudioClientProperties, DEVICE_STATE, EDataFlow,
    ERole, IAudioClient3, IAudioClock, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, eConsole, eRender,
};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
use windows::core::{Error, HRESULT, PCWSTR, Result, implement};

/// 이 스레드에서 COM을 쓴다. 장치를 만지는 스레드마다 하나씩 들고 있어야 한다
pub struct Com(());

impl Com {
    pub fn enter() -> Result<Self> {
        // SAFETY: 짝이 되는 CoUninitialize는 같은 스레드의 Drop에서 부른다.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Self(()))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: `enter`에서 성공한 호출과 짝이다.
        unsafe { CoUninitialize() };
    }
}

/// 장치가 낼 수 있는 블록 길이. 단위는 샘플
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Periods {
    pub default: u32,
    /// 길이는 이것의 배수여야 한다
    pub step: u32,
    pub min: u32,
    pub max: u32,
}

impl Periods {
    /// `want`에 가장 가까운, 장치가 받아 주는 길이
    pub fn nearest(&self, want: u32) -> u32 {
        let step = self.step.max(1);
        let steps = (want + step / 2) / step;
        (steps * step).clamp(self.min, self.max)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Period {
    Default,
    Min,
    Near(u32),
}

/// 열린 출력 하나. 만든 스레드에서만 쓴다
pub struct Output {
    client: IAudioClient3,
    render: IAudioRenderClient,
    clock: IAudioClock,
    clock_hz: u64,
    ready: Event,
    pub name: String,
    pub rate: u32,
    pub channels: u32,
    pub periods: Periods,
    /// 실제로 열린 블록 길이
    pub period: u32,
    /// 장치 버퍼의 길이
    pub buffer: u32,
    /// 음향 효과를 거치지 않는다
    pub raw: bool,
}

const RAW: AudioClientProperties = AudioClientProperties {
    cbSize: size_of::<AudioClientProperties>() as u32,
    bIsOffload: FALSE,
    eCategory: AudioCategory_Other,
    Options: AUDCLNT_STREAMOPTIONS_RAW,
};

/// 왜 깨어났나
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Wake {
    Ready,
    Stop,
    TimedOut,
}

/// 장치가 지금까지 튼 양. `played`는 샘플이다
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Played {
    pub frames: f64,
    pub at: Qpc,
}

impl Output {
    /// 지금의 기본 출력 장치를 연다. 아직 소리는 나지 않는다
    ///
    /// `raw`면 Windows와 드라이버가 거는 음향 효과를 거치지 않게 해 달라고 한다.
    /// 장치가 받아 주지 않으면 그냥 연다.
    pub fn open(want: Period, raw: bool) -> Result<Self> {
        // 거절하는 때가 장치마다 다를 수 있다. 어디서 실패했든 한 번은 그냥 열어 본다
        match Self::open_with(want, raw) {
            Err(_) if raw => Self::open_with(want, false),
            result => result,
        }
    }

    fn open_with(want: Period, raw: bool) -> Result<Self> {
        let device = default_device()?;
        // SAFETY: 아래의 COM 호출은 모두 이 스레드에서 방금 얻은 객체와 살아 있는 지역 변수로 한다.
        // `GetMixFormat`이 준 메모리는 `MixFormat`이 들고 있다가 놓는다.
        unsafe {
            let client: IAudioClient3 = device.Activate(CLSCTX_ALL, None)?;
            let raw = raw && client.SetClientProperties(&RAW).is_ok();
            let format = MixFormat(client.GetMixFormat()?);
            if !format.is_float() {
                return Err(Error::new(
                    HRESULT(0x8889_0008u32 as i32),
                    "the mix format is not 32-bit float",
                ));
            }
            let mut periods = Periods {
                default: 0,
                step: 0,
                min: 0,
                max: 0,
            };
            client.GetSharedModeEnginePeriod(
                format.0,
                &mut periods.default,
                &mut periods.step,
                &mut periods.min,
                &mut periods.max,
            )?;
            let period = match want {
                Period::Default => periods.default,
                Period::Min => periods.min,
                Period::Near(n) => periods.nearest(n),
            };
            let init = |n| {
                client.InitializeSharedAudioStream(
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    n,
                    format.0,
                    None,
                )
            };
            let period = match init(period) {
                Ok(()) => period,
                // 다른 앱이 길이를 이미 정해 두었다. 그 길이로 연다
                Err(e) if e.code() == AUDCLNT_E_ENGINE_PERIODICITY_LOCKED => {
                    let (mut same, mut now) = (std::ptr::null_mut(), 0);
                    client.GetCurrentSharedModeEnginePeriod(&mut same, &mut now)?;
                    drop(MixFormat(same));
                    init(now)?;
                    now
                }
                Err(e) => return Err(e),
            };
            let ready = Event::new()?;
            client.SetEventHandle(ready.handle())?;
            let clock: IAudioClock = client.GetService()?;
            Ok(Self {
                render: client.GetService()?,
                clock_hz: clock.GetFrequency()?,
                clock,
                ready,
                name: friendly_name(&device).unwrap_or_default(),
                rate: format.rate(),
                channels: format.channels(),
                periods,
                period,
                buffer: client.GetBufferSize()?,
                raw,
                client,
            })
        }
    }

    /// 무음을 먼저 `frames`만큼 넣고 튼다
    pub fn start(&mut self, frames: u32) -> Result<()> {
        self.write(frames, |out| out.fill(0.0))?;
        // SAFETY: `client`는 초기화를 마쳤고 이벤트도 달았다.
        unsafe { self.client.Start() }
    }

    /// 장치가 다음 블록을 달라고 할 때까지 기다린다. `stop`이 켜져 있으면 그쪽이 먼저다
    pub fn wait(&self, stop: &Event, limit: Duration) -> Result<Wake> {
        Ok(match wait_any([stop, &self.ready], limit)? {
            Some(0) => Wake::Stop,
            Some(_) => Wake::Ready,
            None => Wake::TimedOut,
        })
    }

    /// 장치 버퍼에 아직 남은 샘플 수
    pub fn padding(&self) -> Result<u32> {
        // SAFETY: 초기화를 마친 `client`에 부른다.
        unsafe { self.client.GetCurrentPadding() }
    }

    /// 샘플 `frames`개를 쓴다. `fill`에는 채널이 섞인 버퍼를 준다
    pub fn write(&mut self, frames: u32, fill: impl FnOnce(&mut [f32])) -> Result<()> {
        // SAFETY: `GetBuffer`가 준 메모리는 `ReleaseBuffer`를 부를 때까지 우리 것이고,
        // 믹스 포맷이 32비트 실수임을 열 때 확인했으므로 길이는 `frames * channels`개다.
        unsafe {
            let data = self.render.GetBuffer(frames)?.cast::<f32>();
            let len = frames as usize * self.channels as usize;
            fill(std::slice::from_raw_parts_mut(data, len));
            self.render.ReleaseBuffer(frames, 0)
        }
    }

    pub fn played(&self) -> Option<Played> {
        let (mut position, mut at) = (0, 0);
        // SAFETY: 살아 있는 지역 변수 둘에 쓴다.
        unsafe { self.clock.GetPosition(&mut position, Some(&mut at)) }.ok()?;
        Some(Played {
            frames: position as f64 * f64::from(self.rate) / self.clock_hz.max(1) as f64,
            // 장치가 주는 시각은 100ns 단위다
            at: Qpc(i64::try_from(at).ok()?.checked_mul(100)?),
        })
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // SAFETY: 초기화를 마친 `client`에 부른다. 틀지 않았어도 해가 없다.
        let _ = unsafe { self.client.Stop() };
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    // SAFETY: 부르는 스레드가 `Com`을 들고 있다. 아니면 오류가 돌아올 뿐이다.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn default_device() -> Result<IMMDevice> {
    // SAFETY: 방금 얻은 객체에 부른다.
    unsafe { enumerator()?.GetDefaultAudioEndpoint(eRender, eConsole) }
}

fn friendly_name(device: &IMMDevice) -> Result<String> {
    // SAFETY: 살아 있는 객체에 부르고, 돌려받은 값은 스스로 메모리를 놓는다.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ)?;
        Ok(store.GetValue(&PKEY_Device_FriendlyName)?.to_string())
    }
}

/// COM이 준 포맷. 다 쓰면 놓는다
struct MixFormat(*mut WAVEFORMATEX);

impl MixFormat {
    fn rate(&self) -> u32 {
        // SAFETY: `GetMixFormat`이 성공해서 준 포인터다.
        unsafe { (*self.0).nSamplesPerSec }
    }

    fn channels(&self) -> u32 {
        // SAFETY: 위와 같다.
        u32::from(unsafe { (*self.0).nChannels })
    }

    fn is_float(&self) -> bool {
        const EXTENSIBLE: u16 = 0xfffe;
        const IEEE_FLOAT: u16 = 3;
        // SAFETY: 위와 같다. 꼬리표가 EXTENSIBLE이면 뒤에 확장 칸이 이어진다.
        unsafe {
            let (tag, bits) = ((*self.0).wFormatTag, (*self.0).wBitsPerSample);
            bits == 32
                && match tag {
                    IEEE_FLOAT => true,
                    EXTENSIBLE => {
                        let sub = (*self.0.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat;
                        sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
                    }
                    _ => false,
                }
        }
    }
}

impl Drop for MixFormat {
    fn drop(&mut self) {
        // SAFETY: COM이 할당해 준 포인터이고 주인은 `self` 하나다.
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

/// 기본 출력 장치가 몇 번 바뀌었는지 센다
pub struct DefaultWatch {
    list: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    count: Arc<AtomicU32>,
}

impl DefaultWatch {
    pub fn new() -> Result<Self> {
        let count = Arc::new(AtomicU32::new(0));
        let list = enumerator()?;
        let client: IMMNotificationClient = Notify(Arc::clone(&count)).into();
        // SAFETY: `client`는 등록을 푸는 Drop까지 `self`가 들고 있다.
        unsafe { list.RegisterEndpointNotificationCallback(&client)? };
        Ok(Self {
            list,
            client,
            count,
        })
    }

    pub fn changes(&self) -> u32 {
        self.count.load(Ordering::Relaxed)
    }
}

impl Drop for DefaultWatch {
    fn drop(&mut self) {
        // SAFETY: `new`에서 등록한 그 객체다.
        let _ = unsafe {
            self.list
                .UnregisterEndpointNotificationCallback(&self.client)
        };
    }
}

#[implement(IMMNotificationClient)]
struct Notify(Arc<AtomicU32>);

impl IMMNotificationClient_Impl for Notify_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_period_is_one_the_device_takes() {
        let p = Periods {
            default: 480,
            step: 32,
            min: 128,
            max: 480,
        };
        assert_eq!(p.nearest(256), 256);
        assert_eq!(p.nearest(250), 256);
        assert_eq!(p.nearest(1), 128);
        assert_eq!(p.nearest(9000), 480);
        let only = Periods {
            step: 480,
            min: 480,
            ..p
        };
        assert_eq!(only.nearest(256), 480);
    }
}
