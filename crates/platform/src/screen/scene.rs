use super::text::Layout;
use std::ops::Range;
use std::rc::Rc;

/// 길이의 단위는 배율 100%에서의 픽셀이다. 배율은 그릴 때 곱한다
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> Point {
        Point {
            x: self.x + self.w / 2.0,
            y: self.y + self.h / 2.0,
        }
    }

    pub fn is_empty(&self) -> bool {
        // 숫자가 아닌 것도 빈 것으로 본다
        !(self.w > 0.0 && self.h > 0.0)
    }

    pub fn contains(&self, p: Point) -> bool {
        (self.x..self.right()).contains(&p.x) && (self.y..self.bottom()).contains(&p.y)
    }

    /// 안쪽으로 줄인다. 음수면 넓힌다
    pub fn inset(&self, by: f32) -> Self {
        let (w, h) = (self.w - by * 2.0, self.h - by * 2.0);
        Self::new(self.x + by, self.y + by, w.max(0.0), h.max(0.0))
    }

    pub fn intersect(&self, other: &Self) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        Self::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
    }

    /// 왼쪽을 떼어 준다. 남은 것보다 많이 떼지 않는다
    pub fn cut_left(&mut self, w: f32) -> Self {
        let w = w.min(self.w).max(0.0);
        let cut = Self { w, ..*self };
        self.x += w;
        self.w -= w;
        cut
    }

    pub fn cut_right(&mut self, w: f32) -> Self {
        let w = w.min(self.w).max(0.0);
        self.w -= w;
        Self::new(self.right(), self.y, w, self.h)
    }

    pub fn cut_top(&mut self, h: f32) -> Self {
        let h = h.min(self.h).max(0.0);
        let cut = Self { h, ..*self };
        self.y += h;
        self.h -= h;
        cut
    }

    pub fn cut_bottom(&mut self, h: f32) -> Self {
        let h = h.min(self.h).max(0.0);
        self.h -= h;
        Self::new(self.x, self.bottom(), self.w, h)
    }
}

/// 빨강, 초록, 파랑, 불투명도
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Color(pub [u8; 4]);

impl Color {
    /// `0xRRGGBB`
    pub const fn rgb(hex: u32) -> Self {
        Self([(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255])
    }

    /// `to` 쪽으로 `t`(0~1)만큼 섞는다
    pub fn mix(self, to: Self, t: f32) -> Self {
        let mut out = self.0;
        for (a, b) in out.iter_mut().zip(to.0) {
            *a = (f32::from(*a) + (f32::from(b) - f32::from(*a)) * t).round() as u8;
        }
        Self(out)
    }

    pub fn alpha(self, a: f32) -> Self {
        let [r, g, b, _] = self.0;
        Self([r, g, b, (a * 255.0).round() as u8])
    }
}

pub(super) enum Shape {
    Fill {
        rect: Rect,
        radius: f32,
    },
    Stroke {
        rect: Rect,
        radius: f32,
        width: f32,
    },
    Line {
        points: Range<usize>,
        width: f32,
    },
    Area {
        points: Range<usize>,
    },
    /// 가운데 줄에서 위아래로 벌어진 막대들
    Bars {
        rect: Rect,
        levels: Range<usize>,
    },
    Text {
        layout: Rc<Layout>,
        at: Point,
    },
}

pub(super) struct Cmd {
    pub shape: Shape,
    pub color: Color,
    /// 이 밖은 그리지 않는다
    pub clip: Rect,
    /// 그림이 `clip`에 걸려 잘린다. 잘리지 않으면 자르는 일을 건너뛴다
    pub cut: bool,
    /// 그림이 닿는 곳. `clip` 안이다
    pub bounds: Rect,
    /// 그림이 같으면 같다
    pub hash: u64,
}

/// 화면 한 장에 그릴 것의 목록. 뒤의 것이 위에 놓인다
pub struct Scene {
    pub(super) background: Color,
    pub(super) cmds: Vec<Cmd>,
    pub(super) points: Vec<Point>,
    pub(super) levels: Vec<f32>,
    clip: Rect,
}

impl Scene {
    pub fn new(background: Color) -> Self {
        Self {
            background,
            cmds: Vec::new(),
            points: Vec::new(),
            levels: Vec::new(),
            clip: EVERYWHERE,
        }
    }

    /// 비우고 다시 적는다. 자리는 그대로 쓴다
    pub fn clear(&mut self) {
        self.cmds.clear();
        self.points.clear();
        self.levels.clear();
        self.clip = EVERYWHERE;
    }

    pub fn len(&self) -> usize {
        self.cmds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }

    pub fn clip(&self) -> Rect {
        self.clip
    }

    /// 그리는 곳을 `rect` 안으로 좁히고 앞의 것을 돌려준다. 다 그리면 [`Scene::set_clip`]으로 되돌린다
    pub fn push_clip(&mut self, rect: Rect) -> Rect {
        let before = self.clip;
        self.clip = before.intersect(&rect);
        before
    }

    pub fn set_clip(&mut self, clip: Rect) {
        self.clip = clip;
    }

    pub fn fill(&mut self, rect: Rect, radius: f32, color: Color) {
        let radius = radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0);
        let hash = hash(1, &[rect.x, rect.y, rect.w, rect.h, radius]);
        self.push(Shape::Fill { rect, radius }, color, rect, hash);
    }

    /// 선은 `rect`의 안쪽에 놓인다
    pub fn stroke(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        let radius = radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0);
        let hash = hash(2, &[rect.x, rect.y, rect.w, rect.h, radius, width]);
        let shape = Shape::Stroke {
            rect,
            radius,
            width,
        };
        self.push(shape, color, rect, hash);
    }

    /// 점을 차례로 잇는 선
    pub fn line(&mut self, points: impl IntoIterator<Item = Point>, width: f32, color: Color) {
        if let Some((points, bounds, hash)) = self.take(points, 3) {
            let hash = mix(hash, width.to_bits().into());
            let bounds = bounds.inset(-width);
            self.push(Shape::Line { points, width }, color, bounds, hash);
        }
    }

    /// 점을 차례로 이어 닫은 안쪽
    pub fn area(&mut self, points: impl IntoIterator<Item = Point>, color: Color) {
        if let Some((points, bounds, hash)) = self.take(points, 4) {
            self.push(Shape::Area { points }, color, bounds, hash);
        }
    }

    /// 파형. 고른 간격으로 잰 크기(0~1)를 가운데 줄에서 위아래로 벌려 그린다. 픽셀 한 줄마다 그 안에서
    /// 가장 큰 값을 쓰므로 짧은 소리도 사라지지 않는다
    pub fn wave(&mut self, rect: Rect, levels: &[f32], color: Color) {
        let from = self.levels.len();
        self.levels.extend_from_slice(levels);
        let head = hash(6, &[rect.x, rect.y, rect.w, rect.h]);
        let hash = levels.iter().fold(head, |h, v| mix(h, v.to_bits().into()));
        let levels = from..self.levels.len();
        self.push(Shape::Bars { rect, levels }, color, rect, hash);
    }

    /// 글의 왼쪽 위를 `at`에 놓는다
    pub fn text(&mut self, layout: &Rc<Layout>, at: Point, color: Color) {
        let bounds = Rect::new(at.x, at.y, layout.width, layout.height);
        let hash = mix(hash(5, &[at.x, at.y]), layout.hash);
        let layout = Rc::clone(layout);
        // 기울거나 꼬리가 긴 글자는 제자리를 조금 벗어난다
        self.push(Shape::Text { layout, at }, color, bounds.inset(-3.0), hash);
    }

    fn take(
        &mut self,
        points: impl IntoIterator<Item = Point>,
        kind: u64,
    ) -> Option<(Range<usize>, Rect, u64)> {
        let from = self.points.len();
        self.points.extend(points);
        let new = &self.points[from..];
        let first = new.first().filter(|_| new.len() > 1)?;
        let (mut low, mut high, mut all) = (*first, *first, kind);
        for p in new {
            low = Point {
                x: low.x.min(p.x),
                y: low.y.min(p.y),
            };
            high = Point {
                x: high.x.max(p.x),
                y: high.y.max(p.y),
            };
            all = mix(
                all,
                u64::from(p.x.to_bits()) << 32 | u64::from(p.y.to_bits()),
            );
        }
        let bounds = Rect::new(low.x, low.y, high.x - low.x, high.y - low.y);
        Some((from..self.points.len(), bounds, all))
    }

    fn push(&mut self, shape: Shape, color: Color, bounds: Rect, hash: u64) {
        // 가장자리는 옆 픽셀까지 번진다
        let Rect { x, y, w, h } = bounds;
        let whole = [x, y, w, h].iter().all(|v| v.is_finite());
        let all = bounds.inset(-1.0);
        let bounds = all.intersect(&self.clip);
        if !whole || bounds.is_empty() || color.0[3] == 0 {
            return;
        }
        let c = self.clip;
        let edge = [c.x, c.y, c.w, c.h].map(|v| u64::from(v.to_bits()));
        let hash = mix(hash, u32::from_le_bytes(color.0).into());
        self.cmds.push(Cmd {
            shape,
            color,
            clip: self.clip,
            cut: bounds != all,
            bounds,
            hash: edge.into_iter().fold(hash, mix),
        });
    }
}

const EVERYWHERE: Rect = Rect::new(-1e6, -1e6, 2e6, 2e6);

fn hash(kind: u64, values: &[f32]) -> u64 {
    let bits = values.iter().map(|v| u64::from(v.to_bits()));
    bits.fold(kind, mix)
}

pub(super) fn mix(h: u64, v: u64) -> u64 {
    let x = (h ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^ (x >> 29)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cutting_never_takes_more_than_there_is() {
        let mut r = Rect::new(10.0, 10.0, 100.0, 50.0);
        assert_eq!(r.cut_left(30.0), Rect::new(10.0, 10.0, 30.0, 50.0));
        assert_eq!(r.cut_right(20.0), Rect::new(90.0, 10.0, 20.0, 50.0));
        assert_eq!(r.cut_top(5.0), Rect::new(40.0, 10.0, 50.0, 5.0));
        assert_eq!(r.cut_bottom(999.0), Rect::new(40.0, 15.0, 50.0, 45.0));
        assert!(r.is_empty());
    }

    #[test]
    fn what_cannot_be_seen_is_not_kept() {
        let mut s = Scene::new(Color::rgb(0));
        let all = s.push_clip(Rect::new(0.0, 0.0, 10.0, 10.0));
        s.fill(Rect::new(50.0, 0.0, 5.0, 5.0), 0.0, Color::rgb(1));
        s.fill(Rect::new(0.0, 0.0, 5.0, 5.0), 0.0, Color::rgb(1).alpha(0.0));
        s.fill(Rect::new(f32::NAN, 0.0, 5.0, 5.0), 0.0, Color::rgb(1));
        assert!(s.is_empty());
        s.set_clip(all);
        s.fill(Rect::new(50.0, 0.0, 5.0, 5.0), 0.0, Color::rgb(1));
        assert_eq!(s.len(), 1);
    }
}
