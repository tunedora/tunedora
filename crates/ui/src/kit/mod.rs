//! 화면의 부품.
//!
//! 화면은 상태를 들고 있지 않는다. 사건이 올 때마다 앱이 지금의 상태로 화면을 처음부터 다시 적고, 부품은
//! 그 자리에서 사건에 답한다. 그래서 화면과 상태가 어긋날 수 없다. 그리는 일은 달라진 칸만 한다.

mod button;
mod clip;
mod edit;
mod id;
mod knob;
mod step;
mod text_box;
pub mod theme;
mod ui;

pub use button::Look;
pub use clip::{Clip, ClipAct, Inside, Part};
pub use id::Id;
pub use knob::{Knob, Turn};
pub use step::{Step, StepAct};
pub use ui::{Kit, Node, Role, Touch, Ui, Wishes};
