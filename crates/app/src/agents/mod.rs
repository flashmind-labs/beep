//! Coding agents on the user's machines: their sessions, files, diffs and
//! artifacts, harnesses, sign-ins, custom agents and instructions.

pub mod accounts;
pub mod artifacts;
mod child_reply;
pub mod custom;
pub mod diff;
pub mod file_cache;
pub mod file_reads;
pub mod files;
pub mod files_live;
pub mod flsh_settings;
pub mod follow;
pub mod harnesses;
pub mod instructions;
pub mod kept_folder;
pub mod kept_transcripts;
pub mod media;
pub mod moving;
pub mod outbox;
pub mod overlay;
pub mod pi_settings;
pub mod processes;
pub mod review;
pub mod sessions;
pub mod starts;
pub mod stash;
pub mod steer;
pub mod steering;
pub mod uploads;
