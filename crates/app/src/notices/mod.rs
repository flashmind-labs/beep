//! Notices from the machines of the mesh: routing each one, the bell, and what waits on the
//! user. Entry point: `serve`.

mod forge;
mod notice;
mod route;
mod waiting;
mod watch;

pub use forge::follow_reads;
pub use notice::{Action, Buttons, Notice};
pub use route::{answer_agent, follow_actions, serve, show_new};
pub use waiting::{ITEM, WaitingRow, follow as follow_waiting};
pub use watch::{Looks, follow, pushed_moves};
