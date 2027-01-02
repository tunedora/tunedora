/// 튀지 않게 곧은 선으로 옮겨 가는 값. 샘플마다 움직이므로 블록의 길이와 상관없이 같다
#[derive(Copy, Clone, Debug, Default)]
pub struct Ramp {
    now: f32,
    target: f32,
    step: f32,
    left: u32,
}

impl Ramp {
    pub fn new(value: f32) -> Self {
        Self {
            now: value,
            target: value,
            step: 0.0,
            left: 0,
        }
    }

    /// `frames`에 걸쳐 `target`으로 간다. 이미 그리로 가는 중이면 그대로 둔다
    pub fn set(&mut self, target: f32, frames: u32) {
        if target == self.target {
            return;
        }
        self.target = target;
        self.left = frames.max(1);
        self.step = (target - self.now) / self.left as f32;
    }

    pub fn advance(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            self.now = if self.left == 0 {
                self.target
            } else {
                self.now + self.step
            };
        }
        self.now
    }

    /// 다 갈 때까지 남은 샘플 수
    pub fn left(&self) -> u32 {
        self.left
    }

    /// 지금의 값. 움직이지 않는다
    pub fn value(&self) -> f32 {
        self.now
    }

    /// 가고 있는 곳
    pub fn target(&self) -> f32 {
        self.target
    }

    /// 다 갔으면 그 값
    pub fn settled(&self) -> Option<f32> {
        (self.left == 0).then_some(self.now)
    }
}

/// 튀지 않게 바꾸는 데 걸리는 샘플 수. 5ms다
pub fn fade_frames(rate: u32) -> u32 {
    (rate / 200).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_straight_and_lands_exactly() {
        let mut r = Ramp::new(0.0);
        r.set(1.0, 4);
        r.set(1.0, 1); // 가는 중에 같은 곳을 다시 시켜도 서두르지 않는다
        let steps: Vec<f32> = (0..5).map(|_| r.advance()).collect();
        assert_eq!(steps, [0.25, 0.5, 0.75, 1.0, 1.0]);
        r.set(0.0, 2);
        assert_eq!((r.advance(), r.settled()), (0.5, None));
        r.set(1.0, 1); // 도중에 돌아선다
        assert_eq!((r.advance(), r.settled()), (1.0, Some(1.0)));
    }
}
