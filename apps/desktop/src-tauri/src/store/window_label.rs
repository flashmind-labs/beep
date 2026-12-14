//! Window labels: which project a window apart from the main one shows,
//! written into its label and read back from it.

use serde::{Deserialize, Serialize};

/// The label of the main window.
pub(crate) const LABEL: &str = "center";
/// Labels of the windows that each show one project.
const PROJECT_PREFIX: &str = "project-";

/// What a window apart from the main one shows alone: a project. Its label says which.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Alone {
    Project { project: String },
}

impl Alone {
    /// The window's label: a prefix, then the name in hex, since a label
    /// takes only letters, digits and a few signs.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Project { project } => format!("{PROJECT_PREFIX}{}", hex(project)),
        }
    }

    /// What window `label` shows, `None` for the main one and any other.
    pub(crate) fn of(label: &str) -> Option<Self> {
        let name = label.strip_prefix(PROJECT_PREFIX)?;
        Some(Self::Project {
            project: unhex(name)?,
        })
    }

    /// The window's title until its page names it.
    pub(crate) fn title(&self) -> &str {
        match self {
            Self::Project { project } => project,
        }
    }
}

/// Whether `label` is a window showing a project alone.
pub(crate) fn alone(label: &str) -> bool {
    label.starts_with(PROJECT_PREFIX)
}

/// Whether `label` is a command center window: the main one or a project's.
pub(crate) fn is_center(label: &str) -> bool {
    label == LABEL || alone(label)
}

pub(crate) fn hex(text: &str) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(text.len() * 2);

    for byte in text.bytes() {
        hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(DIGITS[usize::from(byte & 0xf)]));
    }

    hex
}

fn unhex(hex: &str) -> Option<String> {
    if hex.is_empty() || !hex.len().is_multiple_of(2) {
        return None;
    }

    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    String::from_utf8(bytes).ok()
}
