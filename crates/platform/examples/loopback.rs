//! 스피커로 나가는 소리를 그대로 녹음한다. 정말 끊겼는지는 이것으로 본다.
//!
//! `cargo run --release -p tunedora-platform --example loopback -- 초 파일`
//! 파일에는 32비트 실수가 채널이 섞인 채로 이어진다. `파일.csv`에는 묶음마다 첫 샘플의 번호와
//! 그것이 나간 시각(QPC, ms), 놓친 표시를 적는다.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::time::{Duration, Instant};
use tunedora_platform::audio::Com;
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let seconds: f64 = args.next().ok_or("초")?.parse()?;
    let path = args.next().ok_or("파일")?;
    let mut file = BufWriter::new(File::create(&path)?);
    let mut times = BufWriter::new(File::create(format!("{path}.csv"))?);
    let _com = Com::enter()?;
    // SAFETY: COM 호출은 모두 이 스레드에서 방금 얻은 객체와 살아 있는 지역 변수로 한다.
    // `GetBuffer`가 준 메모리는 `ReleaseBuffer`를 부르기 전에만 읽는다.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let (rate, channels) = ((*format).nSamplesPerSec, (*format).nChannels);
        const ONE_SECOND: i64 = 10_000_000;
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            ONE_SECOND,
            0,
            format,
            None,
        )?;
        CoTaskMemFree(Some(format.cast()));
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let (began, mut total, mut holes) = (Instant::now(), 0u64, 0u32);
        while began.elapsed().as_secs_f64() < seconds {
            std::thread::sleep(Duration::from_millis(50));
            while capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                let mut at = 0;
                capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut at))?;
                writeln!(times, "{total},{:.4},{}", at as f64 / 1e4, flags & 1)?;
                let len = frames as usize * usize::from(channels) * size_of::<f32>();
                if flags & 2 != 0 {
                    file.write_all(&vec![0; len])?; // 무음이라고 알려 준 것
                } else {
                    file.write_all(std::slice::from_raw_parts(data, len))?;
                }
                holes += flags & 1; // 녹음 쪽이 놓쳤다
                total += u64::from(frames);
                capture.ReleaseBuffer(frames)?;
            }
        }
        client.Stop()?;
        println!("{rate} Hz, {channels} ch, {total} frames, 녹음이 놓친 것 {holes}");
    }
    file.flush()?;
    times.flush()?;
    Ok(())
}
