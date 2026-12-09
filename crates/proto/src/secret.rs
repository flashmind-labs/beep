//! Text that must not show up in logs, such as a token on its way to the
//! server or to a node.

use serde::{Deserialize, Serialize};
use std::fmt;

/// A secret as it crosses the wire. It encodes as plain text, but its
/// `Debug` prints nothing of it, so a stray `{:?}` on a message that holds
/// one cannot leak it.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretText(String);

impl SecretText {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The longest key or token taken.
    pub const MAX_LEN: usize = 4096;

    /// The secret without surrounding blanks, when it looks like a key or token: not empty, not
    /// too long and with no blank inside.
    pub fn token(&self) -> Option<&str> {
        let text = self.0.trim();

        (!text.is_empty() && text.len() <= Self::MAX_LEN && !text.contains(char::is_whitespace))
            .then_some(text)
    }

    /// The BLAKE3 hash of the secret in hex, to name it without holding it. It is not reversible
    /// and grants no access.
    pub fn fingerprint(&self) -> String {
        blake3::hash(self.0.as_bytes()).to_hex().to_string()
    }

    /// The secret itself. Call it only where the value is used.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretText(hidden)")
    }
}
