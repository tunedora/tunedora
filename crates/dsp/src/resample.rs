use std::borrow::Cow;
use std::f64::consts::PI;

/// 한쪽으로 보는 샘플 수. 길수록 가파르고 무겁다
const REACH: usize = 32;
/// Kaiser 창의 모양. 막는 대역이 -100dB쯤이 된다
const BETA: f64 = 10.0;
/// 들을 수 있는 대역의 끝을 얼마나 남기나. 1이면 나이퀴스트까지다
const PASS: f64 = 0.94;

/// 샘플레이트를 바꾼다. 미리 해 두는 일이라 느려도 깨끗하게 한다.
///
/// 시작하는 때는 그대로다. 밀리거나 늦지 않는다.
pub fn resample(from: &[[f32; 2]], from_rate: u32, to_rate: u32) -> Cow<'_, [[f32; 2]]> {
    if from_rate == to_rate || from_rate == 0 || to_rate == 0 {
        return Cow::Borrowed(from);
    }
    let common = gcd(from_rate, to_rate);
    let (up, down) = ((to_rate / common) as usize, (from_rate / common) as usize);
    // 낮출 때는 새 나이퀴스트에 맞춰 더 넓게 본다
    let scale = (up as f64 / down as f64).min(1.0) * PASS;
    let reach = (REACH as f64 / scale).ceil() as usize;
    let taps = reach * 2;
    // 출력 샘플이 놓일 수 있는 자리는 `up`가지뿐이다
    let mut table = Vec::with_capacity(up * taps);
    for phase in 0..up {
        let offset = phase as f64 / up as f64;
        let at = table.len();
        table.extend((0..taps).map(|k| {
            let x = k as f64 - (reach as f64 - 1.0) - offset;
            kernel(x, scale, reach as f64)
        }));
        // 가지마다 합을 1로 맞춘다. 그러지 않으면 아주 작은 떨림이 생긴다
        let sum: f64 = table[at..].iter().sum();
        table[at..].iter_mut().for_each(|t| *t /= sum);
    }
    let table: Vec<f32> = table.into_iter().map(|t| t as f32).collect();

    let length = (from.len() * up).div_ceil(down);
    let frames = (0..length).map(|n| {
        let (at, phase) = (n * down / up, n * down % up);
        let taps = &table[phase * taps..(phase + 1) * taps];
        let first = at as isize - (reach as isize - 1);
        // 앞뒤로 넘치는 곳은 무음이다
        let skip = usize::try_from(-first).unwrap_or(0);
        let start = usize::try_from(first).unwrap_or(0).min(from.len());
        let mut sum = [0.0f32; 2];
        for (t, [l, r]) in taps.iter().skip(skip).zip(&from[start..]) {
            sum[0] += t * l;
            sum[1] += t * r;
        }
        sum
    });
    frames.collect()
}

fn kernel(x: f64, scale: f64, reach: f64) -> f64 {
    let inside = 1.0 - (x / reach).powi(2);
    if inside <= 0.0 {
        return 0.0;
    }
    let t = PI * x * scale;
    let sinc = if t == 0.0 { 1.0 } else { t.sin() / t };
    sinc * bessel(BETA * inside.sqrt()) / bessel(BETA)
}

/// 0차 변형 베셀 함수
fn bessel(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for n in 1..40 {
        term *= (x / 2.0 / f64::from(n)).powi(2);
        sum += term;
    }
    sum
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f64, frames: usize) -> Vec<[f32; 2]> {
        let at = |n: usize| (n as f64 * hz * 2.0 * PI / f64::from(rate)).sin() as f32;
        (0..frames).map(|n| [at(n), -at(n)]).collect()
    }

    /// 앞뒤 끝을 빼고 가장 크게 벌어진 차이(dB)
    fn error(got: &[[f32; 2]], want: &[[f32; 2]]) -> f64 {
        let n = got.len().min(want.len());
        let pairs = got[200..n - 200].iter().zip(&want[200..]);
        let worst = pairs.map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()));
        20.0 * f64::from(worst.fold(0.0, f32::max)).log10()
    }

    #[test]
    fn sines_come_out_as_the_same_sines() {
        for (from, to) in [
            (44_100, 48_000),
            (48_000, 44_100),
            (96_000, 48_000),
            (22_050, 48_000),
        ] {
            let top = f64::from(from.min(to)) / 2.0;
            for hz in [50.0, 1000.0, top * 0.5, top * 0.85] {
                let input = sine(from, hz, from as usize / 4);
                let got = resample(&input, from, to);
                let db = error(&got, &sine(to, hz, to as usize / 4));
                assert!(db < -85.0, "{from} {to} {hz}: {db:.1}dB");
            }
        }
    }

    #[test]
    fn what_cannot_fit_is_taken_out() {
        // 48kHz에서는 24kHz까지만 담는다. 남으면 없던 낮은 소리로 접힌다
        let input = sine(96_000, 30_000.0, 24_000);
        let got = resample(&input, 96_000, 48_000);
        assert!(error(&got, &vec![[0.0; 2]; 12_000]) < -85.0);
    }

    #[test]
    fn length_and_start_stay_where_they_were() {
        let mut click = vec![[0.0; 2]; 441];
        click[147] = [1.0; 2];
        let got = resample(&click, 44_100, 48_000);
        assert_eq!(got.len(), 480);
        let peak = (0..480).max_by(|a, b| got[*a][0].total_cmp(&got[*b][0]));
        assert_eq!(peak, Some(160));
        assert_eq!(*resample(&click, 44_100, 44_100), *click);
    }
}
