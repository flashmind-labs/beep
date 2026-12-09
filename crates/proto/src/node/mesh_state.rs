//! What a mesh's replicated state holds for nodes: the values of the keys
//! `sync/<name>`, `credential/<id>`, `harness/<agent>`, `terminal/<id>` and
//! `session-move/<id>` (and `flsh`, which
//! is a `FlshSettings`). Desktops write them, nodes read them. Encoded as
//! compact msgpack, read by position, like the node link: a field is added
//! at the end with `#[serde(default)]`.

use super::{AgentLogin, EnvSecret, ForgejoLogin, agent::Effort, harness::HarnessConfig};
use crate::SessionId;
use crate::{AgentSlug, ModelId};
use iroh::EndpointId;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};

/// `sync/<name>`: the devices that keep a project in step, and the folder
/// the project has on each. A device not listed does not sync it, and a
/// record that lists none is a pinned project, which never syncs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncSpec {
    pub folders: BTreeMap<EndpointId, String>,
    #[serde(default)]
    pub paused: bool,
    /// Selected ignored folders use independent file sync; off by default.
    #[serde(default)]
    pub ignored: super::sync::IgnoredSync,
    /// Lines in `.gitignore` syntax that every machine applies after the
    /// project's `.beepignore`.
    #[serde(default)]
    pub rules: String,
}

/// `skills/sync`: whether coding agent skills sync across the mesh.
/// An absent record keeps syncing off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSync {
    pub enabled: bool,
}

wire_structs! {
    /// `settings/assistant`: the harness, model and thinking level the Home assistant starts with.
    /// `None` leaves each to the app: the first harness offered, that harness's own model and
    /// thinking level.
    #[derive(Default)]
    #[serde(default)]
    pub struct AssistantSettings {
        pub agent: Option<String>,
        pub model: Option<String>,
        pub effort: Option<Effort>,
        pub fast: Option<bool>,
    }

    /// `settings/editor`: editor preferences shared across desktops.
    /// `None` leaves the choice to each desktop's local storage until saved.
    #[derive(Default)]
    #[serde(default)]
    pub struct EditorSettings {
        pub vim: Option<bool>,
    }

    /// `settings/docker`: whether new sessions give their agent a Docker socket that marks the
    /// containers it starts, so the session lists them and their ports. `None` is on.
    #[derive(Default)]
    #[serde(default)]
    pub struct DockerSettings {
        pub containers: Option<bool>,
    }

    /// `settings/tool-updates`: whether each node installs patch releases of its tools and coding
    /// agents on its own once its agents are idle. `None` is on.
    #[derive(Default)]
    #[serde(default)]
    pub struct ToolUpdateSettings {
        pub patches: Option<bool>,
    }

    /// `settings/dictation`: voice dictation preferences shared across desktops and phones.
    /// `model` is `None` until picked, which uses the first configured speech-to-text model.
    #[derive(Default)]
    #[serde(default)]
    pub struct DictationSettings {
        pub enabled: bool,
        pub model: Option<String>,
    }

    /// `settings/voice`: the live voice mode provider and voices. `provider` is `None` until
    /// picked, which uses the first provider with a saved key.
    #[derive(Default)]
    #[serde(default)]
    pub struct VoiceSettings {
        #[serde(deserialize_with = "lenient_provider")]
        pub provider: Option<VoiceProvider>,
        pub openai_voice: Option<String>,
        pub gemini_model: Option<String>,
        pub gemini_voice: Option<String>,
        pub elevenlabs_agent: Option<String>,
        pub elevenlabs_voice: Option<String>,
    }

    /// `settings/pi`: the fields of pi's `settings.json` every machine shares. `None` leaves the
    /// key to pi (the node removes it when Beep wrote it before).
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
        /// Milliseconds of the last write; 0 is "no record". Every writer bumps it, and a save
        /// names the one it was based on.
        pub revision: u64,
    }

    /// One `packages` entry of pi's settings: its string form, or its object form with resource
    /// filters. The string form is written back when every filter is default.
    #[derive(Default)]
    #[serde(default)]
    pub struct PiPackage {
        pub source: String,
        pub autoload: Option<bool>,
        pub extensions: Vec<String>,
        pub skills: Vec<String>,
        pub prompts: Vec<String>,
        pub themes: Vec<String>,
    }
}

const PI_MAX_ITEMS: usize = 100;

impl PiPackage {
    /// Whether this is a plain source with no filters, which pi writes as a string.
    pub fn is_plain(&self) -> bool {
        self.autoload.is_none()
            && self.extensions.is_empty()
            && self.skills.is_empty()
            && self.prompts.is_empty()
            && self.themes.is_empty()
    }
}

impl PiSettings {
    /// Whether these settings can be saved or imported.
    pub fn check(&self) -> Result<(), crate::ApiError> {
        let bad = || crate::ApiError::bad_request("Enter valid pi settings.");
        let token =
            |value: &str| super::agent::valid_model(value) && !value.contains(char::is_whitespace);

        if self.default_provider.is_some() != self.default_model.is_some() {
            return Err(crate::ApiError::bad_request(
                "Set the provider and the model together.",
            ));
        }

        let singles = [
            &self.default_provider,
            &self.default_model,
            &self.default_thinking_level,
            &self.theme,
        ];

        if singles.into_iter().flatten().any(|value| !token(value)) {
            return Err(bad());
        }

        if let Some(tools) = &self.default_tools
            && (tools.len() > PI_MAX_ITEMS || tools.iter().any(|tool| !token(tool)))
        {
            return Err(bad());
        }

        if let Some(packages) = &self.packages {
            let filters_ok = |filters: &[String]| {
                filters.len() <= PI_MAX_ITEMS
                    && filters.iter().all(|f| super::agent::valid_model(f))
            };

            if packages.len() > PI_MAX_ITEMS
                || packages.iter().any(|package| {
                    !super::agent::valid_model(&package.source)
                        || package.source.trim() != package.source
                        || ![
                            &package.extensions,
                            &package.skills,
                            &package.prompts,
                            &package.themes,
                        ]
                        .into_iter()
                        .all(|filters| filters_ok(filters))
                })
            {
                return Err(bad());
            }
        }

        Ok(())
    }
}

impl DictationSettings {
    /// Whether these settings can be saved.
    pub fn check(&self) -> Result<(), crate::ApiError> {
        match self.model.as_deref() {
            Some(model) if !super::agent::valid_model(model) => {
                Err(crate::ApiError::bad_request("Enter a valid model id."))
            }
            _ => Ok(()),
        }
    }
}

impl VoiceSettings {
    /// Whether these settings can be saved.
    pub fn check(&self) -> Result<(), crate::ApiError> {
        let names = [
            &self.openai_voice,
            &self.gemini_model,
            &self.gemini_voice,
            &self.elevenlabs_agent,
            &self.elevenlabs_voice,
        ];

        if names
            .into_iter()
            .flatten()
            .any(|name| !super::agent::valid_model(name))
        {
            return Err(crate::ApiError::bad_request("Enter a valid voice setting."));
        }

        Ok(())
    }
}

/// Reads a provider name, treating one this build does not know as unset so a newer
/// desktop's choice does not reset the other voice settings.
fn lenient_provider<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<VoiceProvider>, D::Error> {
    let name = Option::<String>::deserialize(deserializer)?;

    Ok(name.and_then(|name| name.parse().ok()))
}

/// A live voice mode provider. Serializes as `openai`, `gemini` and `elevenlabs`, like the
/// matching `ApiKey` names.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, strum::Display, strum::EnumString,
)]
#[strum(serialize_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum VoiceProvider {
    #[strum(serialize = "openai")]
    #[serde(rename = "openai")]
    OpenAi,
    Gemini,
    #[strum(serialize = "elevenlabs")]
    #[serde(rename = "elevenlabs")]
    ElevenLabs,
}

/// `skill-library/<name>`: a library of agent skills from a Git repository, the commit every
/// machine checks out, and where its skills are installed. Desktops write it after a node
/// fetched the repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillLibrary {
    /// The repository each machine clones.
    pub url: String,
    /// The commit every machine checks out.
    pub revision: String,
    /// The skills at `revision`, by folder name.
    pub skills: Vec<LibrarySkill>,
    /// The skills installed in every agent's own skills folder on every machine.
    pub global: Pick,
    /// The skills installed in each project's checkouts, by project (`org/repo`).
    pub projects: BTreeMap<String, Pick>,
    /// The skills installed in each assistant chat's folder and its threads' folders, by the
    /// name of the chat's folder.
    #[serde(default)]
    pub chats: BTreeMap<String, Pick>,
}

/// One skill of a library: its folder name and the description in its SKILL.md.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibrarySkill {
    pub name: String,
    pub description: String,
}

/// Which of a library's skills a place gets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pick {
    #[default]
    None,
    /// Every skill, including ones a later revision adds.
    All,
    /// These skills, by name.
    Only(BTreeSet<String>),
}

impl Pick {
    /// Whether this pick includes the skill `name`.
    pub fn has(&self, name: &str) -> bool {
        match self {
            Pick::None => false,
            Pick::All => true,
            Pick::Only(names) => names.contains(name),
        }
    }
}

/// `project-skills/<org/repo>`: how library skills are installed in a project's checkouts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSkills {
    /// Lists the installed skills in `.git/info/exclude`, so Git never sees them.
    pub keep_out_of_git: bool,
}

impl Default for ProjectSkills {
    fn default() -> Self {
        Self {
            keep_out_of_git: true,
        }
    }
}

/// `settings/project-sync`: a master pause without discarding project preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSyncSettings {
    pub enabled: bool,
    /// Projects individually paused before the master switch was turned off.
    #[serde(default)]
    pub paused_projects: BTreeSet<String>,
    /// No longer read: project sync itself now keeps projects out of Syncthing.
    /// Kept for the positional wire format.
    #[serde(default)]
    pub beep_sync_over_syncthing: bool,
}

impl Default for ProjectSyncSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            paused_projects: BTreeSet::new(),
            beep_sync_over_syncthing: false,
        }
    }
}

/// `project/<org/repo>`: that a project exists, and its repository's web
/// page. Where it is checked out is one `Place` per machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRecord {
    /// The repository's web page.
    pub url: String,
    /// Project-wide Syncthing preference; absent preserves existing settings.
    #[serde(default)]
    pub syncthing_files: Option<bool>,
    /// Preserve local edits before an automatic fast-forward, on idle machines only.
    #[serde(default)]
    pub git_auto_recovery: bool,
    /// The displayed name; the mesh key remains the project's identity.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Repository URL changes, replayed on machines that were offline.
    #[serde(default)]
    pub remote_renames: Vec<RemoteRename>,
    /// The harnesses whose sessions may run in its checkouts; `None` allows
    /// every harness. Each node refuses a session of another harness there.
    #[serde(default)]
    pub harnesses: Option<Vec<AgentSlug>>,
}

impl ProjectRecord {
    /// Whether Syncthing writes the project's folder. With project sync on, an
    /// unset project leaves Syncthing so only Beep sync writes it; with it off,
    /// unset keeps each folder's Syncthing settings as they are.
    pub fn syncthing_choice(&self, sync: &ProjectSyncSettings) -> Option<bool> {
        self.syncthing_files.or((sync.enabled).then_some(false))
    }
}

/// A hosted repository rename; matching fetch and push URLs keep their transport.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteRename {
    pub from: String,
    pub to: String,
}

/// `project/<org/repo>/<machine>`: one machine's checkout of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub folder: String,
    pub imported_ms: u64,
    /// The user's fork cloned as `origin`, as `org/repo`.
    #[serde(default)]
    pub fork: Option<String>,
}

/// `credential/<id>`: one secret every machine of the mesh holds. Its
/// `Debug` prints nothing of the secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Credential {
    /// An env var every process the node starts gets.
    Env(EnvSecret),
    /// A Forgejo or Gitea server teacli signs in to.
    Forgejo(ForgejoLogin),
    /// A coding agent's named account. A node from before names skips it.
    Agent(AgentLogin),
}

/// `terminal/<id>`: a terminal a desktop keeps running on a machine. The
/// node knows its tasks by number; this says which one is which, so every
/// desktop lists the same terminals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalRecord {
    /// `org/repo`, or empty for a terminal of no project.
    pub project: String,
    /// The machine it runs on.
    pub machine: EndpointId,
    pub task: u32,
    /// An interactive terminal, not a view-only task.
    pub pty: bool,
    pub name: String,
    /// What it ran; tells apart a restarted node's task under the same number.
    pub command: String,
    pub cwd: String,
    /// Milliseconds since the Unix epoch.
    pub started_at: u64,
}

/// `session-move/<id>`: a coding agent session a desktop moves from one
/// machine to another. The target reads it, waits for the source to end the
/// session, brings the conversation and the project files, and resumes the
/// session in its own checkout. The latest record of a session names the
/// machine that owns it; deleting it before the target resumes cancels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMove {
    pub agent: AgentSlug,
    /// The agent's own id for the session.
    pub id: SessionId,
    pub from: EndpointId,
    pub to: EndpointId,
    /// The project, by the name `sync/<name>` has.
    pub project: String,
    /// The folder it works in, relative to the project's checkout; empty for
    /// the checkout itself.
    pub path: String,
    /// The session mode it was in, when it said.
    pub mode: Option<String>,
    /// Stop the turn the source is running instead of waiting for it.
    pub stop: bool,
    /// Milliseconds since the Unix epoch.
    pub at: u64,
    /// Was the linked worktree a session moved out of. Sessions run in the
    /// project folder now: always `None` when written, and a node resumes a
    /// record that has one in its project folder. Kept for its place on the
    /// wire.
    #[serde(default)]
    pub worktree: Option<MovedWorktree>,
    /// The model the session runs on, which the target resumes it on.
    /// Added after `worktree`.
    #[serde(default)]
    pub model: Option<ModelId>,
    /// The linked worktrees the session created, as the source names them.
    /// Added after `model`.
    #[serde(default)]
    pub worktrees: Vec<String>,
    /// Set for a session of an assistant chat, which runs in no project:
    /// `project` is empty and `path` is its folder below `root`, with `/`
    /// between the names. Added after `worktrees`.
    #[serde(default)]
    pub conversation: Option<ConversationMove>,
}

/// What a `SessionMove` says of a session of an assistant chat: the chat
/// itself or one of its threads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationMove {
    /// The folder the source keeps its chats in, `<home>/.beep/assistant`.
    pub root: String,
    /// The session had ended: the target keeps it, ended, and does not
    /// start it.
    pub ended: bool,
}

/// The linked worktree in a `SessionMove` from an app from before worktree
/// moves were removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovedWorktree {
    pub branch: String,
    /// The worktree's folder on the source.
    pub from: String,
}

/// `credential-skip/<fingerprint of the key>`: an API key the user removed, so a node's sign-in with
/// it is not imported again. The key is named by its BLAKE3 hash (`SecretText::fingerprint`), which sits in replicated state: it
/// is not reversible and grants no access. A new key for the same provider imports as usual.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialSkip {
    pub provider: crate::ApiKey,
    pub removed_ms: u64,
}

/// A value that is stored in the mesh's state as bytes.
pub trait StateValue: Serialize + DeserializeOwned {
    fn to_bytes(&self) -> Result<Vec<u8>, rmp_serde::encode::Error> {
        rmp_serde::to_vec(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, rmp_serde::decode::Error> {
        crate::lenient::from_slice(bytes)
    }
}

impl StateValue for SyncSpec {}
impl StateValue for SkillSync {}
impl StateValue for AssistantSettings {}
impl StateValue for EditorSettings {}
impl StateValue for DockerSettings {}
impl StateValue for ToolUpdateSettings {}
impl StateValue for DictationSettings {}
impl StateValue for VoiceSettings {}
impl StateValue for PiSettings {}
impl StateValue for SkillLibrary {}
impl StateValue for ProjectSkills {}
impl StateValue for ProjectSyncSettings {}
impl StateValue for Place {}
impl StateValue for ProjectRecord {}
impl StateValue for Credential {}
impl StateValue for CredentialSkip {}
impl StateValue for TerminalRecord {}
impl StateValue for SessionMove {}
impl StateValue for HarnessConfig {}
impl StateValue for crate::FlshSettings {}
impl StateValue for crate::team::TeamRecord {}
impl StateValue for crate::team::ContactRecord {}

/// One saved version of the user's instructions. Each is its own key, `instructions/<ms>.<id>`, so
/// two desktops saving at once keep both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedVersion {
    pub text: String,
    pub note: String,
    pub saved_ms: u64,
}

impl StateValue for SavedVersion {}

#[cfg(test)]
#[path = "../tests/node_mesh_state.rs"]
mod tests;
