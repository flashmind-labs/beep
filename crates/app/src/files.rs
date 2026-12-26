//! Names for the files the app saves and the pictures it takes.

use crate::error::{DesktopError, Result};
use beep_proto::ApiError;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// What the windows show for a file or picture a machine no longer has.
pub const GONE: &str = "No longer available";

/// `result`, with the machine's not-found as `GONE`.
pub fn gone<T>(result: Result<T>) -> Result<T> {
    match result {
        Err(DesktopError::Api(ApiError::NotFound {})) => Err(DesktopError::BadRequest(GONE.into())),
        other => other,
    }
}

/// `name` in `dir`, or the first of `name 2`, `name 3` and so on that is
/// free, the way Finder numbers a copy.
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);

    if !path.exists() {
        return path;
    }

    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    (2..1000)
        .map(|n| dir.join(format!("{stem} {n}{ext}")))
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join(format!("{stem} {}{ext}", Uuid::new_v4())))
}

/// Whether `mime` is a picture type plain enough to put in a data URL.
pub fn image_mime(mime: &str) -> bool {
    mime.strip_prefix("image/").is_some_and(|sub| {
        !sub.is_empty()
            && sub
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    })
}

/// `name` without anything that would leave the file's folder.
pub fn file_name(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .trim_start_matches('.');
    if base.is_empty() {
        "file".into()
    } else {
        base.into()
    }
}

#[cfg(test)]
#[path = "tests/files.rs"]
mod tests;
