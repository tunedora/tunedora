/// 노브 하나
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Param {
    pub id: u32,
    /// 영어로 적는다. 앱이 그대로 보여 준다
    pub name: &'static str,
    pub unit: Unit,
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Unit {
    Db,
    Semitones,
}

impl Unit {
    const fn text(self) -> &'static str {
        match self {
            Unit::Db => "dB",
            Unit::Semitones => "st",
        }
    }
}

impl Param {
    /// 숫자가 아니면 기본값이다
    pub(crate) fn clamp(&self, value: f64) -> f64 {
        if value.is_nan() {
            return self.default;
        }
        value.clamp(self.min, self.max)
    }

    pub(crate) fn show(&self, value: f64) -> String {
        // -0.00으로 적지 않는다
        let rounded = (value * 100.0).round() / 100.0 + 0.0;
        format!("{rounded:.2} {}", self.unit.text())
    }

    pub(crate) fn read(&self, text: &str) -> Option<f64> {
        let text = text.trim();
        let number = text.strip_suffix(self.unit.text()).unwrap_or(text);
        let value: f64 = number.trim().parse().ok()?;
        value.is_finite().then(|| self.clamp(value))
    }
}

/// 범위가 뒤집혔거나 번호가 겹치면 컴파일되지 않는다
pub(crate) const fn check(params: &[Param]) {
    let mut a = 0;
    while a < params.len() {
        let p = &params[a];
        assert!(p.min < p.max, "min must be below max");
        assert!(
            p.min <= p.default && p.default <= p.max,
            "default must be in range"
        );
        let mut b = a + 1;
        while b < params.len() {
            assert!(p.id != params[b].id, "two params share an id");
            b += 1;
        }
        a += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAIN: Param = Param {
        id: 1,
        name: "Gain",
        unit: Unit::Db,
        min: -60.0,
        max: 12.0,
        default: 0.0,
    };

    #[test]
    fn text_goes_there_and_back() {
        assert_eq!(GAIN.show(-0.001), "0.00 dB");
        assert_eq!(GAIN.show(-6.25), "-6.25 dB");
        for text in ["-6.25 dB", " -6.25dB ", "-6.25"] {
            assert_eq!(GAIN.read(text), Some(-6.25));
        }
        assert_eq!(GAIN.read("100"), Some(12.0));
        for text in ["", "dB", "loud", "nan", "inf"] {
            assert_eq!(GAIN.read(text), None, "{text}");
        }
    }

    #[test]
    fn broken_numbers_never_get_in() {
        assert_eq!(GAIN.clamp(f64::NAN), 0.0);
        assert_eq!(GAIN.clamp(f64::INFINITY), 12.0);
    }
}
