use std::f64::consts::PI;

/// Kaiser 창을 씌운 sinc. `x`는 샘플 수, `scale`은 남길 대역(1이 나이퀴스트), `reach`는 한쪽 길이
pub fn kernel(x: f64, scale: f64, reach: f64, beta: f64) -> f64 {
    let inside = 1.0 - (x / reach).powi(2);
    if inside <= 0.0 {
        return 0.0;
    }
    let t = PI * x * scale;
    let sinc = if t == 0.0 { 1.0 } else { t.sin() / t };
    sinc * bessel(beta * inside.sqrt()) / bessel(beta)
}

/// 0차 변형 베셀 함수
fn bessel(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for n in 1..40 {
        term *= (x / 2.0 / f64::from(n)).powi(2);
        sum += term;
        if term < sum * 1e-12 {
            break;
        }
    }
    sum
}
