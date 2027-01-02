//! 창 하나와 그 안의 그림, 글자, 입력.
//!
//! 화면을 만드는 쪽은 그릴 것을 [`Scene`]에 차례로 적기만 한다. 앞의 장면과 달라진 칸만 다시 그린다.

mod clipboard;
mod ime;
mod paint;
mod quads;
mod scene;
mod text;
mod tiles;
mod window;

pub use paint::{Canvas, Offscreen};
pub use scene::{Color, Point, Rect, Scene};
pub use text::{Font, Fonts, Layout, Typeface, Weight};
pub use window::{App, Button, Cursor, Event, Key, Mods, Next, Options, Stage, Window, run};
