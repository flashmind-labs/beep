//! The user's instructions for every agent Beep runs, for the window's
//! Instructions view: the editor and saved versions.

use crate::host::State;
use crate::{beep::epoch_ms, error::Result, fleet::projects::desk};
use beep_fleet::Session;
use beep_proto::InstructionsVersion;
use serde::Serialize;
use std::sync::Arc;

/// One saved version as the view shows it.
#[derive(Debug, Serialize)]
pub struct VersionRow {
    version: u32,
    text: String,
    note: String,
    /// In milliseconds since the Unix epoch.
    saved_at: u64,
}

impl From<InstructionsVersion> for VersionRow {
    fn from(v: InstructionsVersion) -> Self {
        Self {
            version: v.version,
            text: v.text,
            note: v.note,
            saved_at: epoch_ms(v.saved_at),
        }
    }
}

/// The newest version, or `None` before the first save.
pub async fn instructions_get(fleet: State<Arc<Session>>) -> Result<Option<VersionRow>> {
    Ok(desk(&fleet).await?.instructions().map(Into::into))
}

/// Saves `text` as the version after `base`.
pub async fn instructions_save(
    fleet: State<Arc<Session>>,
    text: String,
    base: Option<u32>,
    note: String,
) -> Result<VersionRow> {
    let saved = desk(&fleet)
        .await?
        .save_instructions(&text, base, &note)
        .await?;
    Ok(saved.into())
}

/// Every version, newest first.
pub async fn instructions_versions(fleet: State<Arc<Session>>) -> Result<Vec<VersionRow>> {
    let versions = desk(&fleet).await?.instructions_versions();
    Ok(versions.into_iter().map(Into::into).collect())
}
