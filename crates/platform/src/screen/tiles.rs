//! 장면을 칸으로 나눠 어느 칸이 달라졌는지 본다.

use super::scene::{Scene, mix};

/// 칸 하나의 크기(픽셀)
const TILE: u32 = 48;
/// 다시 그릴 곳이 이보다 많이 나뉘면 하나로 묶는다
const MAX_AREAS: usize = 24;

/// 픽셀로 잰 네모
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) struct Area {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

/// 앞 장면의 칸마다 무엇을 그렸는지
#[derive(Default)]
pub(super) struct Tiles {
    size: (u32, u32),
    scale: f32,
    before: Vec<u64>,
    now: Vec<u64>,
}

impl Tiles {
    /// 다음 장면은 모두 다시 그린다
    pub fn forget(&mut self) {
        self.before.clear();
    }

    /// 달라진 곳. 같으면 비어 있다
    pub fn changed(&mut self, scene: &Scene, size: (u32, u32), scale: f32) -> Vec<Area> {
        let (columns, rows) = (size.0.div_ceil(TILE), size.1.div_ceil(TILE));
        let first = u32::from_le_bytes(scene.background.0);
        self.now.clear();
        self.now.resize((columns * rows) as usize, first.into());
        for c in &scene.cmds {
            let cell = |v: f32, most: u32| ((v * scale).max(0.0) as u32 / TILE).min(most);
            let columns_in = cell(c.bounds.x, columns)..=cell(c.bounds.right(), columns - 1);
            for row in cell(c.bounds.y, rows)..=cell(c.bounds.bottom(), rows - 1) {
                let from = (row * columns) as usize;
                for column in columns_in.clone() {
                    let tile = &mut self.now[from + column as usize];
                    *tile = mix(*tile, c.hash);
                }
            }
        }
        let all = self.before.len() != self.now.len() || self.size != size || self.scale != scale;
        (self.size, self.scale) = (size, scale);
        let areas = if all {
            vec![Area {
                left: 0,
                top: 0,
                right: size.0,
                bottom: size.1,
            }]
        } else {
            self.gather(columns as usize, size)
        };
        std::mem::swap(&mut self.before, &mut self.now);
        areas
    }

    /// 달라진 칸을 옆으로 잇고, 위의 줄과 폭이 같으면 아래로도 잇는다
    fn gather(&self, columns: usize, size: (u32, u32)) -> Vec<Area> {
        let mut areas: Vec<Area> = Vec::new();
        let rows = self.now.chunks(columns).zip(self.before.chunks(columns));
        for (row, (now, before)) in (0u32..).zip(rows) {
            let differs = |n: usize| now[n] != before[n];
            let mut at = 0;
            while at < columns {
                if !differs(at) {
                    at += 1;
                    continue;
                }
                let end = (at..columns).find(|n| !differs(*n)).unwrap_or(columns);
                let new = Area {
                    left: at as u32 * TILE,
                    top: row * TILE,
                    right: (end as u32 * TILE).min(size.0),
                    bottom: ((row + 1) * TILE).min(size.1),
                };
                let above = areas
                    .iter_mut()
                    .find(|a| a.bottom == new.top && (a.left, a.right) == (new.left, new.right));
                match above {
                    Some(a) => a.bottom = new.bottom,
                    None => areas.push(new),
                }
                at = end;
            }
        }
        if areas.len() > MAX_AREAS {
            let whole = |a: Area, b: Area| Area {
                left: a.left.min(b.left),
                top: a.top.min(b.top),
                right: a.right.max(b.right),
                bottom: a.bottom.max(b.bottom),
            };
            areas = areas.into_iter().reduce(whole).into_iter().collect();
        }
        areas
    }
}

#[cfg(test)]
mod tests {
    use super::super::scene::{Color, Rect};
    use super::*;

    fn scene(x: f32) -> Scene {
        let mut s = Scene::new(Color::rgb(0x101010));
        s.fill(Rect::new(0.0, 0.0, 900.0, 500.0), 0.0, Color::rgb(0x202020));
        s.fill(Rect::new(x, 100.0, 10.0, 10.0), 2.0, Color::rgb(0xff0000));
        s
    }

    #[test]
    fn only_what_moved_is_drawn_again() {
        let mut t = Tiles::default();
        let size = (960, 540);
        let all = t.changed(&scene(60.0), size, 1.0);
        assert_eq!((all.len(), all[0].right, all[0].bottom), (1, 960, 540));
        assert_eq!(t.changed(&scene(60.0), size, 1.0), []);
        // 둘째 칸에서 열한째 칸으로 옮겼다
        let moved = t.changed(&scene(500.0), size, 1.0);
        let at = |n: u32| Area {
            left: n * 48,
            top: 96,
            right: (n + 1) * 48,
            bottom: 144,
        };
        assert_eq!(moved, [at(1), at(10)]);
        assert_eq!(t.changed(&scene(500.0), size, 1.25).len(), 1);
    }
}
