//! Notices from the machines of the mesh: routing each one, the bell, and what waits on the
//! user. Entry point: `serve`.

mod forge;
mod route;
mod waiting;
mod watch;

pub use forge::follow_reads;
pub use route::{Action, answer_agent, follow_actions, serve, show_new};
pub use waiting::{ITEM, NeedsYou, follow as follow_waiting, needs_you};
pub use watch::{Looks, follow, pushed_moves};
