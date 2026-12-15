//! Minisign release signature verification (`minisign-verify`) and Beep update
//! manifest (`latest.json` / `minor.json`) parsing.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};

/// Beep's desktop release signing public key (base64-encoded Minisign `.pub`).
pub const BEEP_RELEASE_PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDg4RkVCMkU1QkI5N0VDRUIKUldUcjdKZTc1YkwraUJnYWY0YmVpSW8vZlZXV0U1aDN4SllyR3YxRUdQQThOZ1ZYMDZZdTYrTzAK";

/// Signed installer entry under `UpdateFeedEntry::platforms` (keyed by `<os>-<arch>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformUpdateAsset {
    pub url: String,
    pub signature: String,
}

/// Beep desktop release manifest (`latest.json` and `minor.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateFeedEntry {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub pub_date: Option<String>,
    #[serde(default)]
    pub platforms: BTreeMap<String, PlatformUpdateAsset>,
}

impl UpdateFeedEntry {
    /// Parses a release manifest JSON payload.
    pub fn from_json_str(raw: &str) -> Result<Self> {
        serde_json::from_str(raw).context("parsing Beep update feed manifest")
    }

    /// Parses a release manifest JSON byte buffer.
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self> {
        serde_json::from_slice(bytes).context("parsing Beep update feed manifest bytes")
    }

    /// Looks up the signed asset for an explicit `<os>-<arch>` key (e.g. `"linux-x86_64"`).
    pub fn asset_for(&self, platform_key: &str) -> Option<&PlatformUpdateAsset> {
        self.platforms.get(platform_key)
    }

    /// Looks up the signed asset matching the current compiled target OS and architecture.
    pub fn asset_for_current_platform(&self) -> Option<&PlatformUpdateAsset> {
        current_platform_key().and_then(|key| self.asset_for(key))
    }
}

/// Manifest key under `platforms` matching Beep's `stage-desktop-release.py` and R2 release layout.
pub const fn current_platform_key() -> Option<&'static str> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some("darwin-aarch64")
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        Some("darwin-x86_64")
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Some("linux-x86_64")
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        Some("linux-aarch64")
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Some("windows-x86_64")
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        Some("windows-aarch64")
    }
    #[cfg(not(any(
        all(
            target_os = "macos",
            any(target_arch = "aarch64", target_arch = "x86_64")
        ),
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(
            target_os = "windows",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
    )))]
    {
        None
    }
}

/// Default release manifest URL for the active OS (`latest.json` in developer mode, `minor.json` otherwise).
pub const fn default_feed_url(developer_mode: bool) -> &'static str {
    #[cfg(target_os = "macos")]
    {
        if developer_mode {
            "https://releases.flashmind.com/beep/macos/latest.json"
        } else {
            "https://releases.flashmind.com/beep/macos/minor.json"
        }
    }
    #[cfg(target_os = "windows")]
    {
        if developer_mode {
            "https://releases.flashmind.com/beep/windows/latest.json"
        } else {
            "https://releases.flashmind.com/beep/windows/minor.json"
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if developer_mode {
            "https://releases.flashmind.com/beep/linux/latest.json"
        } else {
            "https://releases.flashmind.com/beep/linux/minor.json"
        }
    }
}

/// Verifies `payload` against a Minisign `public_key` and `signature_text`.
///
/// Accepts raw base64 public keys (`RW...`), multi-line `minisign.pub` text, and
/// base64-wrapped `.pub` / `.sig` strings produced by Beep's desktop release bundler.
pub fn verify_signature(public_key: &str, payload: &[u8], signature_text: &str) -> Result<()> {
    let key = parse_public_key(public_key)?;
    let signature = parse_signature(signature_text)?;

    key.verify(payload, &signature, true)
        .context("minisign payload verification failed")
}

/// Decodes a Minisign `PublicKey` from raw base64, multi-line `.pub`, or base64-wrapped `.pub`.
pub fn parse_public_key(public_key: &str) -> Result<PublicKey> {
    let trimmed = public_key.trim();
    anyhow::ensure!(!trimmed.is_empty(), "minisign public key must not be empty");

    if trimmed.contains('\n') {
        return PublicKey::decode(trimmed).context("decoding minisign.pub public key");
    }

    if let Ok(pk) = PublicKey::from_base64(trimmed) {
        return Ok(pk);
    }

    if let Some(unwrapped) = decode_base64_utf8(trimmed) {
        let inner = unwrapped.trim();
        if inner.contains('\n') {
            return PublicKey::decode(inner).context("decoding base64-wrapped minisign.pub key");
        }
        return PublicKey::from_base64(inner).context("decoding base64-wrapped minisign key");
    }

    Err(anyhow::anyhow!("invalid minisign public key encoding"))
}

/// Decodes a Minisign `Signature` from multi-line `.sig` text or base64-wrapped `.sig` text.
pub fn parse_signature(signature_text: &str) -> Result<Signature> {
    let trimmed = signature_text.trim();
    anyhow::ensure!(!trimmed.is_empty(), "minisign signature must not be empty");

    if trimmed.contains('\n') {
        return Signature::decode(trimmed).context("decoding minisign signature");
    }

    if let Some(unwrapped) = decode_base64_utf8(trimmed) {
        return Signature::decode(unwrapped.trim())
            .context("decoding base64-wrapped minisign signature");
    }

    Err(anyhow::anyhow!("invalid minisign signature encoding"))
}

fn decode_base64_utf8(input: &str) -> Option<String> {
    let bytes = decode_standard_base64(input)?;
    String::from_utf8(bytes).ok()
}

fn decode_standard_base64(input: &str) -> Option<Vec<u8>> {
    let filtered: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let (chunks, remainder) = filtered.as_chunks::<4>();
    if chunks.is_empty() || !remainder.is_empty() {
        return None;
    }

    let mut out = Vec::with_capacity(chunks.len() * 3);
    for (chunk_idx, &[b0, b1, b2, b3]) in chunks.iter().enumerate() {
        let is_last = chunk_idx + 1 == chunks.len();
        let pad = if b3 == b'=' {
            if !is_last {
                return None;
            }
            if b2 == b'=' { 2 } else { 1 }
        } else {
            0
        };
        if b0 == b'=' || b1 == b'=' || (b2 == b'=' && b3 != b'=') {
            return None;
        }

        let v0 = b64_val(b0)?;
        let v1 = b64_val(b1)?;
        let v2 = if pad == 2 { 0 } else { b64_val(b2)? };
        let v3 = if pad >= 1 { 0 } else { b64_val(b3)? };

        let triple =
            (u32::from(v0) << 18) | (u32::from(v1) << 12) | (u32::from(v2) << 6) | u32::from(v3);

        out.push(((triple >> 16) & 0xFF) as u8);
        if pad < 2 {
            out.push(((triple >> 8) & 0xFF) as u8);
        }
        if pad == 0 {
            out.push((triple & 0xFF) as u8);
        }
    }

    Some(out)
}

const fn b64_val(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BEEP_RELEASE_PUBLIC_KEY, UpdateFeedEntry, current_platform_key, parse_public_key,
        verify_signature,
    };

    const TEST_PUBKEY_RAW: &str = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
    const TEST_PUBKEY_FILE: &str = "untrusted comment: minisign public key E7620F1842B4E81F\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n";
    const TEST_PREHASHED_SIG: &str = "untrusted comment: signature from minisign secret key\nRUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=\ntrusted comment: timestamp:1556193335\tfile:test\ny/rUw2y8/hOUYjZU71eHp/Wo1KZ40fGy2VJEDl34XMJM+TX48Ss/17u3IvIfbVR1FkZZSNCisQbuQY+bHwhEBg==";
    const TEST_LEGACY_SIG: &str = "untrusted comment: signature from minisign secret key\nRWQf6LRCGA9i59SLOFxz6NxvASXDJeRtuZykwQepbDEGt87ig1BNpWaVWuNrm73YiIiJbq71Wi+dP9eKL8OC351vwIasSSbXxwA=\ntrusted comment: timestamp:1555779966\tfile:test\nQtKMXWyYcwdpZAlPF7tE2ENJkRd1ujvKjlj1m9RtHTBnZPa5WKU5uWRs5GoP5M/VqE81QFuMKI5k/SfNQUaOAA==";

    fn encode_b64(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in input.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |acc, (i, &b)| acc | (u32::from(b) << (16 - 8 * i)));
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    #[test]
    fn verifies_valid_minisign_payloads_across_raw_and_wrapped_formats() {
        verify_signature(TEST_PUBKEY_RAW, b"test", TEST_PREHASHED_SIG)
            .expect("raw key + prehashed sig");
        verify_signature(TEST_PUBKEY_FILE, b"test", TEST_LEGACY_SIG)
            .expect("minisign.pub + legacy sig");

        let wrapped_pub = encode_b64(TEST_PUBKEY_FILE.as_bytes());
        let wrapped_sig = encode_b64(TEST_PREHASHED_SIG.as_bytes());
        verify_signature(&wrapped_pub, b"test", &wrapped_sig)
            .expect("base64-wrapped pubkey + base64-wrapped sig");

        parse_public_key(BEEP_RELEASE_PUBLIC_KEY).expect("production Beep release key decodes");
    }

    #[test]
    fn rejects_tampered_payload_comment_and_wrong_key() {
        assert!(verify_signature(TEST_PUBKEY_RAW, b"tampered", TEST_PREHASHED_SIG).is_err());

        let tampered_comment = TEST_PREHASHED_SIG.replace("file:test", "file:evil");
        assert!(verify_signature(TEST_PUBKEY_RAW, b"test", &tampered_comment).is_err());

        assert!(verify_signature(BEEP_RELEASE_PUBLIC_KEY, b"test", TEST_PREHASHED_SIG).is_err());
        assert!(verify_signature("", b"test", TEST_PREHASHED_SIG).is_err());
        assert!(verify_signature(TEST_PUBKEY_RAW, b"test", "not-a-signature").is_err());
    }

    #[test]
    fn parses_beep_release_manifest_format() {
        let json = r####"{
            "version": "0.8.30",
            "notes": "### Fixed\n- Native GPUI startup geometry.",
            "pub_date": "2026-12-15T18:00:00Z",
            "platforms": {
                "linux-x86_64": {
                    "signature": "sig-linux",
                    "url": "https://example.com/beep/linux/Beep-0.8.30-x86_64.AppImage"
                },
                "windows-x86_64": {
                    "signature": "sig-win",
                    "url": "https://example.com/beep/windows/Beep-0.8.30-x86_64.exe"
                },
                "darwin-aarch64": {
                    "signature": "sig-mac",
                    "url": "https://example.com/beep/macos/Beep-0.8.30-aarch64.app.tar.gz"
                }
            }
        }"####;

        let feed = UpdateFeedEntry::from_json_str(json).expect("manifest parses");
        assert_eq!(feed.version, "0.8.30");
        assert_eq!(feed.pub_date.as_deref(), Some("2026-12-15T18:00:00Z"));
        assert!(feed.notes.contains("Native GPUI"));

        let linux = feed.asset_for("linux-x86_64").expect("linux-x86_64 entry");
        assert_eq!(linux.signature, "sig-linux");
        assert!(linux.url.ends_with(".AppImage"));

        if let Some(current_key) = current_platform_key()
            && feed.platforms.contains_key(current_key)
        {
            assert!(feed.asset_for_current_platform().is_some());
        }
    }
}
