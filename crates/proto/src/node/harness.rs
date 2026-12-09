//! The coding agent harnesses on a node (Claude Code, Codex, pi, ...): what
//! the node finds of each, asked with `SessionsRequest::Harnesses` on
//! `agents/1`, and the user's settings for them, which the mesh carries and the node
//! applies when it starts one.
//!
//! Like the rest of the node link these are compact msgpack, so a field is
//! added only at the end with `#[serde(default)]`.

pub use output::{clean_output, failure_line};

use super::EnvSecret;
use crate::{AgentSlug, ModelId};
use serde::{Deserialize, Serialize};

/// A harness Beep knows: where it keeps its home and how it installs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Harness {
    /// Its slug, the agent's name on the node, such as `claude`.
    pub agent: &'static str,
    /// The variable that moves its home and config folder.
    pub home_var: &'static str,
    /// Its home folder when that variable is not set.
    pub home_default: &'static str,
    /// The npm package of its CLI, when it ships on npm.
    pub npm: Option<&'static str>,
}

/// The harnesses Beep knows, in the order the apps list them.
pub const HARNESSES: &[Harness] = &[
    Harness {
        agent: "claude",
        home_var: "CLAUDE_CONFIG_DIR",
        home_default: "~/.claude",
        npm: Some("@anthropic-ai/claude-code"),
    },
    Harness {
        agent: "codex",
        home_var: "CODEX_HOME",
        home_default: "~/.codex",
        npm: Some("@openai/codex"),
    },
    Harness {
        agent: "pi",
        home_var: "PI_CODING_AGENT_DIR",
        home_default: "~/.pi/agent",
        npm: Some("@earendil-works/pi-coding-agent"),
    },
    // Its config is under `~/.gemini/antigravity-cli` and nothing but the
    // home moves it; its sign-in is in the OS keyring.
    Harness {
        agent: "agy",
        home_var: "HOME",
        home_default: "~",
        npm: None,
    },
    Harness {
        agent: "flsh",
        home_var: "FLASHMIND_HOME",
        home_default: "~/.flashmind",
        npm: None,
    },
    Harness {
        agent: "opencode",
        home_var: "OPENCODE_CONFIG_DIR",
        home_default: "~/.config/opencode",
        npm: Some("opencode-ai"),
    },
    Harness {
        agent: "hermes",
        home_var: "HERMES_HOME",
        home_default: "~/.hermes",
        npm: None,
    },
];

/// The harness `agent` names, when Beep knows it.
pub fn harness(agent: &str) -> Option<&'static Harness> {
    HARNESSES.iter().find(|harness| harness.agent == agent)
}

/// What a node found of each harness, for `SessionsReply::Harnesses`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HarnessReport {
    pub harnesses: Vec<HarnessInfo>,
    /// When the newest versions were last looked up, in Unix seconds; 0
    /// when never.
    pub checked_at: u64,
}

/// One harness on a node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HarnessInfo {
    pub agent: String,
    /// Its CLI is on the node's `PATH`.
    pub installed: bool,
    /// The node can start it: the CLI and the ACP adapter it needs are
    /// there. Only these are offered.
    pub runnable: bool,
    /// Its version, such as `2.1.312`, as its `--version` says.
    pub version: Option<String>,
    /// The newest version published, when it could be looked up.
    pub latest: Option<String>,
    /// Where the CLI is.
    pub cli_path: Option<String>,
    /// What the node starts for a session, with the user's settings left
    /// out: the CLI itself or its ACP adapter.
    pub program: Option<String>,
    /// Whether it is signed in, when that can be read on the machine.
    pub signed_in: Option<bool>,
    /// Who it is signed in as, when it says.
    pub account: Option<String>,
    /// The plan of that account, such as `max`, when it says.
    pub plan: Option<String>,
    /// The command `UpdateHarness` runs: an install while it is missing,
    /// an update after. `None` when the node knows of none.
    pub install: Option<String>,
}

/// The user's settings for the harnesses on one machine, sent in full
/// after the welcome and whenever they change. A harness with none runs
/// as the node finds it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    pub harnesses: Vec<HarnessConfig>,
    /// The user's flsh settings, the same on every machine, which the node
    /// writes to flsh's config before it starts flsh. `None` until the
    /// user saves some: the node then
    /// leaves flsh's config alone.
    pub flsh: Option<crate::FlshSettings>,
    /// The user's shared pi settings by field, which the node merges into pi's `settings.json`.
    pub pi: std::collections::BTreeMap<PiField, PiHeld>,
}

/// How the node starts one harness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessConfig {
    pub agent: String,
    /// Off: the node refuses to start it.
    #[serde(default = "on")]
    pub enabled: bool,
    /// The program to start in place of the one the node found.
    #[serde(default)]
    pub program: Option<String>,
    /// The folder its home variable (`Harness::home_var`) is set to.
    #[serde(default)]
    pub home: Option<String>,
    /// Added after the node's own arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// Set on its process, over everything else.
    #[serde(default)]
    pub env: Vec<EnvSecret>,
    /// When the node compacts its sessions. `None` is the default: on, at
    /// `AutoCompact::DEFAULT_PERCENT`.
    #[serde(default)]
    pub compact: Option<AutoCompact>,
    /// Model rules checked between turns, over the harness setting.
    #[serde(default)]
    pub compact_models: Vec<ModelCompact>,
    /// Model for new sessions when none is explicitly requested.
    #[serde(default)]
    pub default_model: Option<ModelId>,
    /// How the node drives it. Only Claude Code and Codex offer `Direct`;
    /// a node that runs neither directly uses ACP.
    #[serde(default)]
    pub driver: HarnessDriver,
    /// No longer read: projects limit their harnesses instead
    /// (`ProjectRecord::harnesses`). Kept for the positional wire format.
    #[serde(default)]
    pub spawns: Option<Vec<AgentSlug>>,
}

/// How the node drives a harness.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessDriver {
    /// Through its ACP adapter, or the ACP the CLI speaks itself.
    #[default]
    Acp,
    /// The node speaks to the CLI itself: Claude Code's stream-json, or
    /// Codex's `app-server`.
    Direct,
    /// A way a newer desktop names; the node uses ACP.
    #[serde(other)]
    Other,
}

/// A compaction override for an exact harness model id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCompact {
    pub model: ModelId,
    pub compact: AutoCompact,
}

/// Whether and when the node compacts a harness's sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoCompact {
    /// Off: the node never sends `/compact`.
    pub enabled: bool,
    /// Compact once the conversation fills this percent of the window, 1 to
    /// 100. `None` is `DEFAULT_PERCENT`.
    #[serde(default)]
    pub percent: Option<u8>,
    /// Compact once the conversation reaches this many tokens. When set it
    /// wins over `percent`. Added last: a node that predates it reads
    /// `percent` alone.
    #[serde(default)]
    pub tokens: Option<u64>,
}

impl AutoCompact {
    /// The percent used when none is set.
    pub const DEFAULT_PERCENT: u8 = 80;

    /// Whether `percent` is one the node accepts.
    pub fn valid_percent(percent: u8) -> bool {
        (1..=100).contains(&percent)
    }
}

fn on() -> bool {
    true
}

impl HarnessConfig {
    /// The settings of a harness nobody changed.
    pub fn new(agent: &str) -> Self {
        Self {
            agent: agent.to_owned(),
            enabled: true,
            program: None,
            home: None,
            args: Vec::new(),
            env: Vec::new(),
            compact: None,
            compact_models: Vec::new(),
            default_model: None,
            driver: HarnessDriver::Acp,
            spawns: None,
        }
    }
}

/// The version in what a CLI's `--version` printed, such as `2.1.312` in
/// `2.1.312 (Claude Code)` or `codex-cli 0.166.0`: the first word that
/// starts with a digit (after an optional `v`) and has a dot in it.
pub fn parse_version(output: &str) -> Option<String> {
    output.split_whitespace().find_map(|word| {
        let word = word.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';' | '"'));
        let word = word.strip_prefix('v').unwrap_or(word);
        let starts = word.chars().next().is_some_and(|c| c.is_ascii_digit());
        let clean = word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
        (starts && clean && word.contains('.')).then(|| word.to_owned())
    })
}

/// Whether `latest` is newer than `current`, comparing the dotted numbers
/// of each; a pre-release (`1.2.0-beta`) counts as its numbers.
pub fn is_newer(latest: &str, current: &str) -> bool {
    fn numbers(version: &str) -> Vec<u64> {
        version
            .split(['-', '+'])
            .next()
            .unwrap_or_default()
            .split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    }
    let (latest, current) = (numbers(latest), numbers(current));
    let len = latest.len().max(current.len());
    let at = |list: &[u64], i: usize| list.get(i).copied().unwrap_or(0);

    for i in 0..len {
        match at(&latest, i).cmp(&at(&current, i)) {
            std::cmp::Ordering::Greater => return true,
            std::cmp::Ordering::Less => return false,
            std::cmp::Ordering::Equal => {}
        }
    }

    false
}

/// Whether `latest` is a patch release over `current`: both are exactly
/// three all-digit parts, with the same major and minor and a higher patch.
/// Pre-releases, build metadata, a `v` prefix and other shapes are not.
pub fn is_patch(latest: &str, current: &str) -> bool {
    fn parts(version: &str) -> Option<[u64; 3]> {
        let mut parts = version.split('.');
        let mut next = || {
            let part = parts.next()?;
            let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| part.parse().ok()).flatten()
        };
        let found = [next()?, next()?, next()?];

        parts.next().is_none().then_some(found)
    }

    match (parts(latest), parts(current)) {
        (Some([lm, ln, lp]), Some([cm, cn, cp])) => lm == cm && ln == cn && lp > cp,
        _ => false,
    }
}

mod output {
    //! Turning what an install or update command printed into text a person
    //! can read: terminal escapes, progress bars and spinners taken out, and
    //! the lines that say why it failed picked from the end.

    const ESC: char = '\u{1b}';
    const BEL: char = '\u{7}';
    /// The one-character C1 forms of CSI and OSC.
    const CSI: char = '\u{9b}';
    const OSC: char = '\u{9d}';
    /// Left where an escape was taken out, so a line that held only escapes
    /// is told from a blank one. Never in the text otherwise: control
    /// characters are dropped.
    const MARK: char = '\u{1}';

    /// `text` as a person reads it: ANSI and OSC escapes removed, each line
    /// as a terminal leaves it after carriage returns overwrote it, progress
    /// glyphs dropped, lines left with no words dropped, repeats and runs of
    /// blank lines folded into one.
    pub fn clean_output(text: &str) -> String {
        let plain = strip_escapes(skip_cut_escape(text));
        let mut lines: Vec<String> = Vec::new();

        for raw in plain.split('\n') {
            let escaped = raw.contains(MARK);
            let raw = raw.replace(MARK, "");
            let line = match last_overwrite(&raw) {
                Some(line) => line,
                None => {
                    // A blank line stays; one that held only escapes goes.
                    if !escaped {
                        lines.push(String::new());
                    }
                    continue;
                }
            };
            let had_glyphs = line.chars().any(is_progress_glyph);
            let line: String = line.chars().filter(|c| !is_progress_glyph(*c)).collect();
            let line = if had_glyphs {
                line.split_whitespace().collect::<Vec<_>>().join(" ")
            } else {
                line.trim_end().to_owned()
            };

            if !line.chars().any(char::is_alphabetic) {
                // Only bars, glyphs or numbers.
                continue;
            }

            if lines.last() == Some(&line) {
                continue;
            }

            lines.push(line);
        }

        let mut out = String::new();
        let mut blank = false;

        for line in lines {
            if line.is_empty() {
                blank = !out.is_empty();
                continue;
            }

            if !out.is_empty() {
                out.push_str(if blank { "\n\n" } else { "\n" });
            }
            blank = false;
            out.push_str(&line);
        }

        out
    }

    /// The lines of `clean` (as `clean_output` gives it) that say why the
    /// command failed, on one line of at most about `max` characters: from
    /// the earliest error line that still fits to the end, or else the start
    /// of the last error line, or else the last words.
    pub fn failure_line(clean: &str, max: usize) -> String {
        let lines: Vec<String> = clean
            .lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|line| !line.is_empty())
            .collect();
        let joined = |from: usize| lines[from..].join(" ");
        let errors: Vec<usize> = (0..lines.len())
            .filter(|&i| mentions_error(&lines[i]))
            .collect();
        if let Some(&last) = errors.last() {
            if let Some(&from) = errors
                .iter()
                .find(|&&from| joined(from).chars().count() <= max)
            {
                return joined(from);
            }

            return head(&joined(last), max);
        }

        tail(&joined(0), max)
    }

    /// Whether `line` reads as an error.
    fn mentions_error(line: &str) -> bool {
        let lower = line.to_lowercase();
        ["error", "err!", "fatal", "failed", "denied", "not found"]
            .iter()
            .any(|word| lower.contains(word))
    }

    /// The first `max` characters of `text`, cut at a space.
    fn head(text: &str, max: usize) -> String {
        if text.chars().count() <= max {
            return text.to_owned();
        }

        let cut: String = text.chars().take(max).collect();
        let cut = match cut.rfind(' ') {
            Some(space) if space > max / 2 => &cut[..space],
            _ => &cut,
        };
        format!("{}…", cut.trim_end())
    }

    /// The last `max` characters of `text`, cut at a space.
    fn tail(text: &str, max: usize) -> String {
        let count = text.chars().count();

        if count <= max {
            return text.to_owned();
        }

        let cut: String = text.chars().skip(count - max).collect();
        let cut = match cut.find(' ') {
            Some(space) if space < max / 2 => &cut[space + 1..],
            _ => &cut,
        };
        format!("…{}", cut.trim_start())
    }

    /// `text` without the rest of an SGR escape whose start was cut off, such
    /// as the `238m` left when output is cut to its last characters.
    fn skip_cut_escape(text: &str) -> &str {
        let digits = text
            .find(|c: char| !(c.is_ascii_digit() || c == ';'))
            .unwrap_or(text.len());
        if digits > 0 && text[digits..].starts_with('m') {
            &text[digits + 1..]
        } else {
            text
        }
    }

    /// `text` without its ANSI escapes (CSI, OSC, DCS and the short ones) and
    /// control characters other than newline, tab and carriage return.
    fn strip_escapes(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();

        while let Some(c) = chars.next() {
            match c {
                ESC => match chars.next() {
                    Some('[') => {
                        skip_csi(&mut chars);
                        out.push(MARK);
                    }
                    Some(']' | 'P' | 'X' | '^' | '_') => {
                        skip_string(&mut chars);
                        out.push(MARK);
                    }
                    // Charset and other short escapes: intermediates, then one
                    // final character.
                    Some(' '..='/') => {
                        while chars.next_if(|c| (' '..='/').contains(c)).is_some() {}
                        chars.next();
                        out.push(MARK);
                    }
                    _ => out.push(MARK),
                },
                CSI => {
                    skip_csi(&mut chars);
                    out.push(MARK);
                }
                OSC => {
                    skip_string(&mut chars);
                    out.push(MARK);
                }
                '\n' | '\t' | '\r' => out.push(c),
                c if c.is_control() => {}
                c => out.push(c),
            }
        }

        out
    }

    /// Past a CSI sequence's parameters, intermediates and final byte.
    fn skip_csi(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
        while chars.next_if(|c| ('0'..='?').contains(c)).is_some() {}
        while chars.next_if(|c| (' '..='/').contains(c)).is_some() {}
        chars.next_if(|c| ('@'..='~').contains(c));
    }

    /// Past an OSC (or DCS) string, which BEL or ESC `\` ends.
    fn skip_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
        while let Some(c) = chars.next() {
            match c {
                BEL => return,
                ESC => {
                    chars.next_if_eq(&'\\');
                    return;
                }
                _ => {}
            }
        }
    }

    /// What a terminal shows of `line` after its carriage returns: the last
    /// part with something in it. `None` when it is blank.
    fn last_overwrite(line: &str) -> Option<&str> {
        line.split('\r').rev().find(|part| !part.trim().is_empty())
    }

    /// Block elements, shades and braille spinners: progress bars and logos.
    fn is_progress_glyph(c: char) -> bool {
        matches!(c, '\u{2580}'..='\u{259f}' | '\u{2800}'..='\u{28ff}' | '\u{25a0}'..='\u{25ff}')
    }
}

wire_structs! {
    /// The fields of pi's `settings.json` every machine shares, as the page reads and saves them.
    /// `None` leaves the key to pi. On the mesh each field is its own key (`PiField`), so the last
    /// writer of a field wins without touching the others.
    #[derive(Default)]
    #[serde(default)]
    pub struct PiSettings {
        pub default_provider: Option<String>,
        pub default_model: Option<String>,
        pub default_thinking_level: Option<String>,
        pub default_tools: Option<Vec<String>>,
        pub theme: Option<String>,
        pub hide_thinking_block: Option<bool>,
        pub packages: Option<Vec<PiPackage>>,
    }

    /// One `packages` entry of pi's settings: its string form, or its object form with resource
    /// filters. A filter list that is `Some` even when empty is pi's "none of these", so the
    /// string form is written only when every filter is `None`.
    #[derive(Default)]
    #[serde(default)]
    pub struct PiPackage {
        pub source: String,
        pub autoload: Option<bool>,
        pub extensions: Option<Vec<String>>,
        pub skills: Option<Vec<String>>,
        pub prompts: Option<Vec<String>>,
        pub themes: Option<Vec<String>>,
    }

    /// `settings/pi/<field>`: one shared field as a machine last wrote it. `None` is "unset", which
    /// is written rather than deleted so it replicates.
    #[derive(Default)]
    #[serde(default)]
    pub struct PiEntry {
        pub value: Option<PiValue>,
    }
}

/// The stamp the mesh gives a write: its time in milliseconds and the device that made it. The
/// mesh orders writes by it, so a different stamp is a different write and a greater one a later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PiStamp {
    pub at_ms: u64,
    pub origin: iroh::EndpointId,
}

impl From<(u64, iroh::EndpointId)> for PiStamp {
    fn from((at_ms, origin): (u64, iroh::EndpointId)) -> Self {
        Self { at_ms, origin }
    }
}

/// A shared field as the mesh holds it, or as Beep last wrote it into pi's file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PiHeld {
    pub value: Option<PiValue>,
    /// The mesh write the value is from.
    pub stamp: PiStamp,
}

/// One field a node offers, and the stamp of the mesh write it based the change on: `None` when
/// the mesh held none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PiOffered {
    pub field: PiField,
    #[serde(default)]
    pub base: Option<PiStamp>,
}

/// A shared pi setting, named as its mesh key and its `settings.json` key.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    strum::AsRefStr,
    strum::EnumString,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum PiField {
    DefaultProvider,
    DefaultModel,
    DefaultThinkingLevel,
    DefaultTools,
    Theme,
    HideThinkingBlock,
    Packages,
    /// A field a newer Beep shares that this one does not know.
    #[serde(other)]
    #[strum(disabled)]
    Unknown,
}

impl PiField {
    /// The fields this build shares.
    pub const KNOWN: [PiField; 7] = [
        PiField::DefaultProvider,
        PiField::DefaultModel,
        PiField::DefaultThinkingLevel,
        PiField::DefaultTools,
        PiField::Theme,
        PiField::HideThinkingBlock,
        PiField::Packages,
    ];
}

impl std::fmt::Display for PiField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `Unknown` is disabled for strum, whose `as_ref` panics on it.
        match self {
            PiField::Unknown => f.write_str("unknown"),
            known => f.write_str(known.as_ref()),
        }
    }
}

/// The value of one `PiField`; the variant is the field's type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PiValue {
    Text(String),
    List(Vec<String>),
    Flag(bool),
    Packages(Vec<PiPackage>),
}

const PI_MAX_ITEMS: usize = 100;

impl PiPackage {
    /// Whether this is a plain source with no filters, which pi writes as a string.
    pub fn is_plain(&self) -> bool {
        self.autoload.is_none()
            && self.extensions.is_none()
            && self.skills.is_none()
            && self.prompts.is_none()
            && self.themes.is_none()
    }
}

impl PiSettings {
    /// The value of `field`, `None` when unset.
    pub fn get(&self, field: PiField) -> Option<PiValue> {
        match field {
            PiField::DefaultProvider => self.default_provider.clone().map(PiValue::Text),
            PiField::DefaultModel => self.default_model.clone().map(PiValue::Text),
            PiField::DefaultThinkingLevel => self.default_thinking_level.clone().map(PiValue::Text),
            PiField::DefaultTools => self.default_tools.clone().map(PiValue::List),
            PiField::Theme => self.theme.clone().map(PiValue::Text),
            PiField::HideThinkingBlock => self.hide_thinking_block.map(PiValue::Flag),
            PiField::Packages => self.packages.clone().map(PiValue::Packages),
            PiField::Unknown => None,
        }
    }

    /// Sets `field`. A value of another type than the field's leaves it unset.
    pub fn set(&mut self, field: PiField, value: Option<PiValue>) {
        match (field, value) {
            (PiField::DefaultProvider, Some(PiValue::Text(v))) => self.default_provider = Some(v),
            (PiField::DefaultProvider, _) => self.default_provider = None,
            (PiField::DefaultModel, Some(PiValue::Text(v))) => self.default_model = Some(v),
            (PiField::DefaultModel, _) => self.default_model = None,
            (PiField::DefaultThinkingLevel, Some(PiValue::Text(v))) => {
                self.default_thinking_level = Some(v);
            }
            (PiField::DefaultThinkingLevel, _) => self.default_thinking_level = None,
            (PiField::DefaultTools, Some(PiValue::List(v))) => self.default_tools = Some(v),
            (PiField::DefaultTools, _) => self.default_tools = None,
            (PiField::Theme, Some(PiValue::Text(v))) => self.theme = Some(v),
            (PiField::Theme, _) => self.theme = None,
            (PiField::HideThinkingBlock, Some(PiValue::Flag(v))) => {
                self.hide_thinking_block = Some(v);
            }
            (PiField::HideThinkingBlock, _) => self.hide_thinking_block = None,
            (PiField::Packages, Some(PiValue::Packages(v))) => self.packages = Some(v),
            (PiField::Packages, _) => self.packages = None,
            (PiField::Unknown, _) => {}
        }
    }

    /// Whether these settings can be saved or imported: every field passes `check_field`.
    pub fn check(&self) -> Result<(), crate::ApiError> {
        PiField::KNOWN
            .into_iter()
            .try_for_each(|field| self.check_field(field))
    }

    /// Whether the value of `field` can be saved or imported. One bad field does not make
    /// another one wrong.
    pub fn check_field(&self, field: PiField) -> Result<(), crate::ApiError> {
        let bad = || crate::ApiError::bad_request(format!("Enter a valid {field}."));
        let token =
            |value: &str| super::agent::valid_model(value) && !value.contains(char::is_whitespace);
        let filters_ok = |filters: &Option<Vec<String>>| {
            filters.as_ref().is_none_or(|filters| {
                filters.len() <= PI_MAX_ITEMS
                    && filters.iter().all(|f| super::agent::valid_model(f))
            })
        };
        let ok = match (field, self.get(field)) {
            (PiField::Unknown, _) => false,
            (_, None) => true,
            (_, Some(PiValue::Text(text))) => token(&text),
            (_, Some(PiValue::List(tools))) => {
                tools.len() <= PI_MAX_ITEMS && tools.iter().all(|tool| token(tool))
            }
            (_, Some(PiValue::Flag(_))) => true,
            (_, Some(PiValue::Packages(packages))) => {
                packages.len() <= PI_MAX_ITEMS
                    && packages.iter().all(|package| {
                        super::agent::valid_model(&package.source)
                            && package.source.trim() == package.source
                            && filters_ok(&package.extensions)
                            && filters_ok(&package.skills)
                            && filters_ok(&package.prompts)
                            && filters_ok(&package.themes)
                    })
            }
        };

        if ok { Ok(()) } else { Err(bad()) }
    }
}

#[cfg(test)]
mod default_model_tests {
    use super::*;

    #[test]
    fn a_harness_config_from_before_default_models_still_reads() {
        let legacy = (
            "codex",
            true,
            Option::<String>::None,
            Option::<String>::None,
            Vec::<String>::new(),
            Vec::<EnvSecret>::new(),
            Option::<AutoCompact>::None,
            Vec::<ModelCompact>::new(),
        );
        let bytes = rmp_serde::to_vec(&legacy).unwrap();
        let config: HarnessConfig = crate::lenient::from_slice(&bytes).unwrap();
        assert_eq!(config.default_model, None);
        let mut config = config;
        config.default_model = Some(ModelId::new("model-large"));
        let bytes = rmp_serde::to_vec(&config).unwrap();
        let decoded: HarnessConfig = crate::lenient::from_slice(&bytes).unwrap();
        assert_eq!(decoded, config);
    }

    #[test]
    fn a_harness_config_from_before_drivers_runs_on_acp() {
        let legacy = (
            "claude",
            true,
            Option::<String>::None,
            Option::<String>::None,
            Vec::<String>::new(),
            Vec::<EnvSecret>::new(),
            Option::<AutoCompact>::None,
            Vec::<ModelCompact>::new(),
            Option::<ModelId>::None,
        );
        let bytes = rmp_serde::to_vec(&legacy).unwrap();
        let config: HarnessConfig = crate::lenient::from_slice(&bytes).unwrap();
        assert_eq!(config.driver, HarnessDriver::Acp);

        let config = HarnessConfig {
            driver: HarnessDriver::Direct,
            ..HarnessConfig::new("claude")
        };
        let bytes = rmp_serde::to_vec(&config).unwrap();
        let decoded: HarnessConfig = crate::lenient::from_slice(&bytes).unwrap();
        assert_eq!(decoded, config);
    }

    #[test]
    fn a_driver_a_newer_desktop_names_reads_as_other() {
        let bytes = rmp_serde::to_vec("relay").unwrap();
        let driver: HarnessDriver = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!(driver, HarnessDriver::Other);
    }
}
