//! The ACP adapters the node installs itself, for agents whose CLI is here
//! without them: a machine with Claude Code or Codex from their native
//! installers and no Node.js. `layout` says where they live, `node_dist`
//! which Node.js to fetch, `install` does it, `installs` keeps at it and
//! `prune` removes the versions nothing runs from.

pub(in crate::agents) mod install;
pub(in crate::agents) mod layout;
mod node_dist;
pub(in crate::agents) mod prune;

#[cfg(test)]
pub(crate) use super::catalog as installs;
pub(crate) use layout::{Installed, installed};
