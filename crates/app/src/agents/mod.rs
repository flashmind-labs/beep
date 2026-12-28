//! Coding agents on the user's machines: their sessions, files, diffs and
//! artifacts, harnesses, sign-ins, custom agents and instructions.

pub(crate) mod accounts;
pub mod artifacts;
mod child_reply;
pub(crate) mod custom;
pub(crate) mod diff;
pub(crate) mod file_cache;
pub(crate) mod file_reads;
pub(crate) mod files;
pub(crate) mod files_live;
pub(crate) mod flsh_settings;
pub(crate) mod follow;
pub(crate) mod harnesses;
pub(crate) mod instructions;
pub(crate) mod kept_folder;
pub mod kept_transcripts;
pub(crate) mod media;
pub(crate) mod moving;
pub mod opened;
pub mod outbox;
pub mod overlay;
pub(crate) mod pi_settings;
pub(crate) mod processes;
pub(crate) mod review;
pub(crate) mod sessions;
pub(crate) mod starts;
pub(crate) mod stash;
pub(crate) mod steer;
pub mod steering;
pub(crate) mod uploads;
