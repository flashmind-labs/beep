//! Unified single-slot status indicator model shared by desktop and mobile UIs.
//!
//! Precedence ensures a row never stacks a spinner beside a dot:
//! NeedsYou > Working > Failed > Unread > Idle.

use serde::{Deserialize, Serialize};

/// The single visual state drawn in a row's 14 px indicator slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RowStatus {
    NeedsYou,
    Working,
    Failed,
    Unread,
    #[default]
    Idle,
}

/// Raw facts about a session or project row before resolving to one indicator.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowStatusFacts {
    pub needs_you: bool,
    pub working: bool,
    pub failed: bool,
    pub unread: bool,
}

impl RowStatus {
    /// Resolves raw session facts to one mutually exclusive status indicator.
    pub fn from_facts(facts: RowStatusFacts) -> Self {
        if facts.needs_you {
            return Self::NeedsYou;
        }
        if facts.working {
            return Self::Working;
        }
        if facts.failed {
            return Self::Failed;
        }
        if facts.unread {
            return Self::Unread;
        }
        Self::Idle
    }

    /// True while the indicator should animate (only the Working state).
    pub fn animates(self) -> bool {
        matches!(self, Self::Working)
    }

    /// Short plain label shown only when attention is required.
    pub fn attention_label(self) -> Option<&'static str> {
        match self {
            Self::NeedsYou => Some("Needs you"),
            Self::Failed => Some("Failed"),
            Self::Working | Self::Unread | Self::Idle => None,
        }
    }
}

#[cfg(test)]
#[path = "tests/status.rs"]
mod tests;
