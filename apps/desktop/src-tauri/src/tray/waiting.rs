//! What waits on the user, for the tray menu: the questions coding agents
//! ask, as Home lists them under Needs you.

use beep_app::store::lock;
use beep_app::{notices::WaitingRow, targets::CenterTarget};
use std::sync::{Mutex, MutexGuard};

/// The menu id of the item that opens Home for the rest.
#[cfg_attr(mobile, allow(dead_code))]
pub const MORE: &str = "wait-more";
/// Items the menu lists; Home has the rest.
#[cfg_attr(mobile, allow(dead_code))]
pub const SHOWN: usize = 8;
/// The latest list, kept so the tray menu can be built without waiting on
/// the machines.
#[derive(Default)]
pub struct WaitingList {
    entries: Mutex<Vec<WaitingRow>>,
}

impl WaitingList {
    fn slot(&self) -> MutexGuard<'_, Vec<WaitingRow>> {
        lock(&self.entries)
    }

    pub fn entries(&self) -> Vec<WaitingRow> {
        self.slot().clone()
    }

    /// What the item with menu id `id` opens, while it still waits.
    #[cfg_attr(mobile, allow(dead_code))]
    pub fn target(&self, id: &str) -> Option<CenterTarget> {
        self.slot()
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.target.clone())
    }

    /// Replaces the list; true when it changed.
    pub(crate) fn set(&self, entries: Vec<WaitingRow>) -> bool {
        let mut slot = self.slot();

        if *slot == entries {
            return false;
        }
        *slot = entries;
        true
    }
}

/// The count beside the tray icon while anything waits.
#[cfg_attr(mobile, allow(dead_code))]
pub fn badge(count: usize) -> Option<String> {
    (count > 0).then(|| count.to_string())
}

#[cfg_attr(mobile, allow(dead_code))]
pub fn tooltip(count: usize) -> String {
    match count {
        0 => "Beep".into(),
        1 => "Beep: 1 waits on you".into(),
        n => format!("Beep: {n} wait on you"),
    }
}

#[cfg(test)]
#[path = "../tests/tray_waiting.rs"]
mod tests;
