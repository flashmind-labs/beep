//! The user's settings for every machine: coding agent harnesses, flsh, and the saved text of
//! their instructions. They are the same on every machine, so they are one value each in the
//! mesh (`harness/<agent>`, `flsh`, `instructions`), which the nodes read.

use crate::{
    desk::Desk,
    error::{FleetError, Result},
    records::{SavedVersion, WRITES, now_ms, read, scan, time, write},
};
use beep_mesh::{Key, values::settings};
use beep_proto::ModelId;
use beep_proto::{
    ApiError, FlshSettings, HarnessEnv, HarnessSettings, InstructionsVersion,
    MachineHarnessSettings, check_agent, check_compact, check_driver, check_model_compacts,
    check_settings, merged_env,
    node::agent::valid_model,
    node::harness::{AutoCompact, HarnessConfig, HarnessDriver, ModelCompact},
    node::mesh_state::{
        AssistantSettings, DictationSettings, DockerSettings, EditorSettings, PiEntry, PiField,
        PiOffered, PiSettings, PiStamp, SkillSync, StateValue, ToolUpdateSettings, VoiceSettings,
    },
    settings::Changed,
};
use iroh::EndpointId;
use serde_json::Value;
use uuid::Uuid;

/// What `Desk::import_pi` did with the fields offered.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PiImported {
    pub written: usize,
    /// Fields not written: the mesh had moved since the node read it, or the value was refused.
    pub skipped: usize,
}

enum PiPut {
    Written,
    Same,
    Behind,
}

/// The longest instructions, in bytes.
const MAX_TEXT: usize = beep_proto::settings::MAX_INSTRUCTIONS;
const MAX_NOTE: usize = 200;
/// The most versions listed.
const LISTED_VERSIONS: usize = 50;

fn settings_of(config: Option<&HarnessConfig>) -> HarnessSettings {
    match config {
        None => HarnessSettings {
            enabled: true,
            program: String::new(),
            home: String::new(),
            args: Vec::new(),
            env: Vec::new(),
        },
        Some(config) => HarnessSettings {
            enabled: config.enabled,
            program: config.program.clone().unwrap_or_default(),
            home: config.home.clone().unwrap_or_default(),
            args: config.args.clone(),
            // Never the values.
            env: config
                .env
                .iter()
                .map(|var| HarnessEnv {
                    name: var.name.clone(),
                    value: None,
                })
                .collect(),
        },
    }
}

fn version(index: usize, saved: &SavedVersion) -> InstructionsVersion {
    InstructionsVersion {
        version: u32::try_from(index + 1).unwrap_or(u32::MAX),
        text: saved.text.clone(),
        note: saved.note.clone(),
        saved_at: time(saved.saved_ms),
    }
}

impl Desk {
    /// Whether coding agent skills sync across the mesh, off until turned on.
    pub fn skill_sync_enabled(&self) -> bool {
        read::<SkillSync>(&self.mesh, &Key::SkillSync)
            .unwrap_or_default()
            .enabled
    }

    /// Pauses or resumes skill syncing on every machine, leaving existing files in place.
    pub async fn set_skill_sync_enabled(&self, enabled: bool) -> Result<()> {
        write(&self.mesh, Key::SkillSync, Some(&SkillSync { enabled })).await
    }

    fn harness_key(agent: &str) -> Key {
        Key::Harness(agent.to_owned())
    }

    /// Where a machine's own program path and home folder for `agent` are kept: what is a path on
    /// one machine must not reach another.
    fn harness_device_key(agent: &str, machine: EndpointId) -> Key {
        Key::Harness(format!("{agent}/{machine}"))
    }

    /// Each machine's settings for `agent`: the same on all of them, but for its own program path
    /// and home folder.
    pub fn harness_settings(&self, agent: &str) -> Result<Vec<MachineHarnessSettings>> {
        check_agent(agent)?;
        let shared = read::<HarnessConfig>(&self.mesh, &Self::harness_key(agent));
        let shared = settings_of(shared.as_ref());
        Ok(self
            .mesh
            .code_hosts()
            .into_iter()
            .map(|status| {
                let own = read::<HarnessConfig>(
                    &self.mesh,
                    &Self::harness_device_key(agent, status.device.id),
                );
                let mut settings = shared.clone();
                settings.program = own
                    .as_ref()
                    .and_then(|own| own.program.clone())
                    .unwrap_or_default();
                settings.home = own.and_then(|own| own.home).unwrap_or_default();
                MachineHarnessSettings {
                    machine_id: status.device.id.to_string(),
                    machine_name: status.device.name,
                    settings,
                }
            })
            .collect())
    }

    /// Saves the settings for `agent`, as edited on `machine`: the part every machine shares, and
    /// that machine's own program path and home folder. A variable with no value keeps the saved
    /// one. Returns how many machines have the shared part.
    pub async fn save_harness_settings(
        &self,
        machine: &str,
        agent: &str,
        settings: HarnessSettings,
    ) -> Result<u32> {
        let (id, devices) = self.known_machine(machine)?;
        let paths = Some((id, settings.program.clone(), settings.home.clone()));
        self.save_harness(agent, settings, paths.into_iter().collect())
            .await?;
        Ok(devices)
    }

    /// Default model for new sessions, shared by every machine.
    pub fn harness_default_model(&self, agent: &str) -> Result<Option<ModelId>> {
        check_agent(agent)?;
        Ok(read::<HarnessConfig>(&self.mesh, &Self::harness_key(agent))
            .and_then(|config| config.default_model))
    }

    pub async fn save_harness_default_model(
        &self,
        agent: &str,
        model: Option<ModelId>,
    ) -> Result<()> {
        check_agent(agent)?;

        if model
            .as_ref()
            .is_some_and(|model| !valid_model(model.as_ref()))
        {
            return Err(FleetError::refused("Enter a valid model id."));
        }

        self.update_harness(agent, |config| config.default_model = model)
            .await
    }

    /// How the nodes drive `agent`, the same on every machine.
    pub fn harness_driver(&self, agent: &str) -> Result<HarnessDriver> {
        check_agent(agent)?;
        Ok(read::<HarnessConfig>(&self.mesh, &Self::harness_key(agent))
            .map(|config| config.driver)
            .unwrap_or_default())
    }

    /// Saves how the nodes drive `agent`, for every machine. Only Claude Code and Codex run
    /// directly.
    pub async fn save_harness_driver(&self, agent: &str, driver: HarnessDriver) -> Result<()> {
        check_agent(agent)?;
        check_driver(agent, driver)?;

        self.update_harness(agent, |config| config.driver = driver)
            .await
    }

    /// When the nodes compact `agent`'s sessions, the same on every machine; `None` is the default.
    pub fn harness_compact(&self, agent: &str) -> Result<Option<AutoCompact>> {
        check_agent(agent)?;
        Ok(read::<HarnessConfig>(&self.mesh, &Self::harness_key(agent)).and_then(|c| c.compact))
    }

    /// Saves when the nodes compact `agent`'s sessions, for every machine.
    pub async fn save_harness_compact(
        &self,
        agent: &str,
        compact: Option<AutoCompact>,
    ) -> Result<()> {
        check_agent(agent)?;

        check_compact(compact)?;

        self.update_harness(agent, |config| config.compact = compact)
            .await
    }

    /// Model compaction rules shared by every machine.
    pub fn harness_model_compacts(&self, agent: &str) -> Result<Vec<ModelCompact>> {
        check_agent(agent)?;
        Ok(read::<HarnessConfig>(&self.mesh, &Self::harness_key(agent))
            .map(|c| c.compact_models)
            .unwrap_or_default())
    }

    /// Saves exact model overrides without changing the harness-wide setting.
    pub async fn save_harness_model_compacts(
        &self,
        agent: &str,
        rules: Vec<ModelCompact>,
    ) -> Result<()> {
        check_agent(agent)?;

        check_model_compacts(agent, &rules)?;

        self.update_harness(agent, |config| config.compact_models = rules)
            .await
    }

    /// Saves `settings` for every machine. The program path and home folder, which are paths on
    /// the machine it was edited on, go to all of them only with `include_program`.
    pub async fn save_harness_settings_all(
        &self,
        from_machine: &str,
        agent: &str,
        settings: HarnessSettings,
        include_program: bool,
    ) -> Result<u32> {
        let (_, devices) = self.known_machine(from_machine)?;
        let paths = match include_program {
            true => self
                .mesh
                .code_hosts()
                .into_iter()
                .map(|status| {
                    (
                        status.device.id,
                        settings.program.clone(),
                        settings.home.clone(),
                    )
                })
                .collect(),
            false => Vec::new(),
        };
        self.save_harness(agent, settings, paths).await?;
        Ok(devices)
    }

    /// Changes one field of the shared settings of `agent` and keeps the rest.
    async fn update_harness(
        &self,
        agent: &str,
        change: impl FnOnce(&mut HarnessConfig),
    ) -> Result<()> {
        let _write = WRITES.lock().await;
        let key = Self::harness_key(agent);
        let mut config =
            read::<HarnessConfig>(&self.mesh, &key).unwrap_or_else(|| HarnessConfig::new(agent));
        change(&mut config);
        write(&self.mesh, key, Some(&config)).await
    }

    /// Sets one setting by its dotted key (`beep_proto::settings::Settings::keys`) to a JSON
    /// value, as an agent asked and the user approved. It keeps the checks of the `save_*` calls.
    /// `before` is the value the user was shown: when the setting differs now, something else
    /// changed it while the user decided, and nothing is written. The keys a desktop keeps for
    /// itself are only checked; the app applies them.
    pub async fn set_setting(&self, key: &str, value: Value, before: Option<Value>) -> Result<()> {
        // Read and write under one lock, so nothing is lost between them.
        let _write = WRITES.lock().await;
        let mut settings = settings(&self.mesh);

        if let Some(before) = before
            && settings.get().get(key) != Some(&before)
        {
            return Err(ApiError::Conflict {
                message: format!("{key} changed since the user was asked. Read it again."),
            }
            .into());
        }

        let mesh = &self.mesh;

        match settings.set(key, value).map_err(FleetError::refused)? {
            Changed::Flsh => write(mesh, Key::Flsh, Some(&settings.flsh)).await,
            Changed::Harness(agent) => {
                let config = settings.harnesses.get(&agent);
                write(mesh, Self::harness_key(&agent), config).await
            }
            Changed::SkillSync => {
                let sync = SkillSync {
                    enabled: settings.skill_sync,
                };
                write(mesh, Key::SkillSync, Some(&sync)).await
            }
            Changed::Docker => write(mesh, Key::Docker, Some(&settings.docker)).await,
            Changed::ToolUpdates => {
                write(mesh, Key::ToolUpdates, Some(&settings.tool_updates)).await
            }
            Changed::Editor => write(mesh, Key::Editor, Some(&settings.editor)).await,
            Changed::Assistant => write(mesh, Key::Assistant, Some(&settings.assistant)).await,
            Changed::Dictation => write(mesh, Key::Dictation, Some(&settings.dictation)).await,
            Changed::Voice => write(mesh, Key::Voice, Some(&settings.voice)).await,
            Changed::Instructions => {
                let held = u32::try_from(self.saved_versions().len()).unwrap_or(u32::MAX);
                self.append_version(&settings.instructions, Some(held), "beep_settings")
                    .await
                    .map(drop)
            }
            Changed::Local => Ok(()),
        }
    }

    fn known_machine(&self, machine: &str) -> Result<(EndpointId, u32)> {
        let machines = self.mesh.code_hosts();
        let id = machines
            .iter()
            .map(|status| status.device.id)
            .find(|id| id.to_string() == machine)
            .ok_or(FleetError::NotFound)?;
        Ok((id, u32::try_from(machines.len()).unwrap_or(u32::MAX)))
    }

    async fn save_harness(
        &self,
        agent: &str,
        settings: HarnessSettings,
        paths: Vec<(EndpointId, String, String)>,
    ) -> Result<()> {
        check_agent(agent)?;
        let settings = check_settings(settings)?;
        let _write = WRITES.lock().await;
        let key = Self::harness_key(agent);
        let mut kept =
            read::<HarnessConfig>(&self.mesh, &key).unwrap_or_else(|| HarnessConfig::new(agent));
        let config = HarnessConfig {
            agent: agent.to_owned(),
            enabled: settings.enabled,
            program: None,
            home: None,
            args: settings.args,
            env: merged_env(std::mem::take(&mut kept.env), settings.env),
            ..kept
        };
        write(&self.mesh, key, Some(&config)).await?;

        let blank = |text: String| Some(text).filter(|text| !text.is_empty());

        for (machine, program, home) in paths {
            let own = HarnessConfig {
                program: blank(program),
                home: blank(home),
                ..HarnessConfig::new(agent)
            };
            let key = Self::harness_device_key(agent, machine);

            match (&own.program, &own.home) {
                (None, None) => {
                    if self.mesh.get(&key).is_some() {
                        self.mesh.set(key, None).await?;
                    }
                }
                _ => write(&self.mesh, key, Some(&own)).await?,
            }
        }

        Ok(())
    }

    /// flsh's settings as the user set them.
    pub fn flsh(&self) -> FlshSettings {
        read::<FlshSettings>(&self.mesh, &Key::Flsh).unwrap_or_default()
    }

    pub async fn save_flsh(&self, settings: &FlshSettings) -> Result<()> {
        settings
            .check()
            .map_err(|e| FleetError::refused(e.to_string()))?;
        write(&self.mesh, Key::Flsh, Some(settings)).await
    }

    /// The harness, model and thinking level the Home assistant starts with.
    pub fn assistant(&self) -> AssistantSettings {
        read::<AssistantSettings>(&self.mesh, &Key::Assistant).unwrap_or_default()
    }

    pub async fn save_assistant(&self, settings: &AssistantSettings) -> Result<()> {
        write(&self.mesh, Key::Assistant, Some(settings)).await
    }

    /// Editor preferences shared across desktops.
    pub fn editor(&self) -> EditorSettings {
        read::<EditorSettings>(&self.mesh, &Key::Editor).unwrap_or_default()
    }

    pub async fn save_editor(&self, settings: &EditorSettings) -> Result<()> {
        write(&self.mesh, Key::Editor, Some(settings)).await
    }

    /// Whether new sessions list the Docker containers they start, on until turned off.
    pub fn docker_containers(&self) -> bool {
        read::<DockerSettings>(&self.mesh, &Key::Docker)
            .and_then(|settings| settings.containers)
            .unwrap_or(true)
    }

    pub async fn set_docker_containers(&self, enabled: bool) -> Result<()> {
        let settings = DockerSettings {
            containers: Some(enabled),
        };
        write(&self.mesh, Key::Docker, Some(&settings)).await
    }

    /// Whether nodes install patch releases of their tools on their own, on until turned off.
    pub fn tool_patch_updates(&self) -> bool {
        read::<ToolUpdateSettings>(&self.mesh, &Key::ToolUpdates)
            .and_then(|settings| settings.patches)
            .unwrap_or(true)
    }

    pub async fn set_tool_patch_updates(&self, enabled: bool) -> Result<()> {
        let settings = ToolUpdateSettings {
            patches: Some(enabled),
        };
        write(&self.mesh, Key::ToolUpdates, Some(&settings)).await
    }

    /// Voice dictation preferences shared across desktops and phones.
    pub fn dictation(&self) -> DictationSettings {
        read::<DictationSettings>(&self.mesh, &Key::Dictation).unwrap_or_default()
    }

    pub async fn save_dictation(&self, settings: &DictationSettings) -> Result<()> {
        settings.check()?;
        write(&self.mesh, Key::Dictation, Some(settings)).await
    }

    /// Live voice mode provider and voices shared across desktops.
    pub fn voice(&self) -> VoiceSettings {
        read::<VoiceSettings>(&self.mesh, &Key::Voice).unwrap_or_default()
    }

    pub async fn save_voice(&self, settings: &VoiceSettings) -> Result<()> {
        settings.check()?;
        write(&self.mesh, Key::Voice, Some(settings)).await
    }

    /// The pi settings every machine shares: each field as the mesh holds it.
    pub fn pi(&self) -> PiSettings {
        let mut settings = PiSettings::default();

        for (key, entry) in scan::<PiEntry>(&self.mesh, "settings/pi/") {
            if let Key::Pi(field) = key {
                settings.set(field, entry.value);
            }
        }

        settings
    }

    /// Writes the `fields` of `settings` as the user set them: one key each, so another
    /// machine's change to a field not named here stays, and the last writer of a field wins.
    /// A field left unset is written as "unset", not deleted, so it replicates. A field that fails
    /// its check is not written and the others are; the first failure is returned after.
    pub async fn save_pi(&self, settings: &PiSettings, fields: &[PiField]) -> Result<PiSettings> {
        let _write = WRITES.lock().await;
        let mut refused = None;

        for field in fields {
            if *field == PiField::Unknown {
                continue;
            }

            match settings.check_field(*field) {
                Ok(()) => {
                    self.put_pi(settings, *field, None).await?;
                }
                Err(e) => {
                    refused.get_or_insert(e);
                }
            }
        }

        match refused {
            Some(e) => Err(e.into()),
            None => Ok(self.pi()),
        }
    }

    /// Writes the fields a node offers from its settings file. A field is written only while the
    /// mesh still holds the write the node based it on (`PiOffered::base`, none when the mesh held
    /// none), so a change made since is not overwritten with an older view: that field is skipped
    /// and the node offers it again once it has caught up. A field that fails its check is skipped
    /// too, and never blocks the others.
    pub async fn import_pi(
        &self,
        settings: &PiSettings,
        offered: &[PiOffered],
    ) -> Result<PiImported> {
        let _write = WRITES.lock().await;
        let mut imported = PiImported::default();

        for offer in offered {
            if offer.field == PiField::Unknown {
                continue;
            }

            if settings.check_field(offer.field).is_err() {
                imported.skipped += 1;
                continue;
            }

            match self.put_pi(settings, offer.field, Some(offer.base)).await? {
                PiPut::Written => imported.written += 1,
                PiPut::Same => {}
                PiPut::Behind => imported.skipped += 1,
            }
        }

        Ok(imported)
    }

    /// Writes one pi field. With a `base` (an import), only if the mesh's write of it is that one.
    /// The caller holds `WRITES`.
    async fn put_pi(
        &self,
        settings: &PiSettings,
        field: PiField,
        base: Option<Option<PiStamp>>,
    ) -> Result<PiPut> {
        let key = Key::Pi(field);
        // The value and its stamp from one snapshot.
        let held = self.mesh.get_stamped(&key);
        let stamp = held.as_ref().map(|(_, stamp)| PiStamp::from(*stamp));

        if base.is_some_and(|base| base != stamp) {
            return Ok(PiPut::Behind);
        }

        let value = settings.get(field);
        let held_value = held
            .as_ref()
            .and_then(|(bytes, _)| StateValue::from_bytes(bytes).ok())
            .map(|entry: PiEntry| entry.value);

        if held_value.as_ref() == Some(&value) {
            return Ok(PiPut::Same);
        }

        let bytes = StateValue::to_bytes(&PiEntry { value }).map_err(anyhow::Error::from)?;

        if let Some(base) = base {
            // Checked next to the write: a change that arrived since is not overwritten.
            let expected = base.map(|stamp| (stamp.at_ms, stamp.origin));

            if !self.mesh.set_if_stamp(key, expected, bytes).await? {
                return Ok(PiPut::Behind);
            }
        } else if stamp.is_some() {
            self.mesh.set(key, Some(bytes)).await?;
        } else if !self.mesh.set_if_new(key, bytes).await? {
            return Ok(PiPut::Behind);
        }

        Ok(PiPut::Written)
    }

    /// Every saved version with its key, oldest first.
    fn saved_versions(&self) -> Vec<(Key, SavedVersion)> {
        let mut versions: Vec<(Key, SavedVersion)> = scan(&self.mesh, "instructions/");
        versions.sort_by(|a, b| (a.1.saved_ms, &a.0).cmp(&(b.1.saved_ms, &b.0)));
        versions
    }

    /// The newest saved version of the user's instructions.
    pub fn instructions(&self) -> Option<InstructionsVersion> {
        let versions = self.saved_versions();
        let (_, last) = versions.last()?;
        Some(version(versions.len() - 1, last))
    }

    /// Every saved version, the newest first.
    pub fn instructions_versions(&self) -> Vec<InstructionsVersion> {
        let versions = self.saved_versions();
        versions
            .iter()
            .enumerate()
            .rev()
            .take(LISTED_VERSIONS)
            .map(|(index, (_, saved))| version(index, saved))
            .collect()
    }

    /// Saves `text` as the next version, unless `base` is not the newest. Each version is its own
    /// key, so a version another desktop saves at the same moment is kept beside this one.
    pub async fn save_instructions(
        &self,
        text: &str,
        base: Option<u32>,
        note: &str,
    ) -> Result<InstructionsVersion> {
        if text.len() > MAX_TEXT {
            return Err(FleetError::refused("Instructions can be at most 16 KB."));
        }

        let note = note.trim();

        if note.len() > MAX_NOTE || note.chars().any(char::is_control) {
            return Err(FleetError::refused(format!(
                "A note can be at most {MAX_NOTE} characters on one line."
            )));
        }

        let _write = WRITES.lock().await;
        self.append_version(text, base, note).await
    }

    /// `save_instructions` once its text and note are checked and the write lock is held.
    async fn append_version(
        &self,
        text: &str,
        base: Option<u32>,
        note: &str,
    ) -> Result<InstructionsVersion> {
        let held = self.saved_versions().len();
        let newest = u32::try_from(held).unwrap_or(u32::MAX);

        if base.unwrap_or(0) != newest {
            return Err(ApiError::Conflict {
                message: format!("Version {newest} was saved since. Load it, then edit again."),
            }
            .into());
        }

        let saved = SavedVersion {
            text: text.to_owned(),
            note: note.to_owned(),
            saved_ms: now_ms(),
        };
        let key = Key::InstructionVersion(format!("{}.{}", saved.saved_ms, Uuid::new_v4()));
        write(&self.mesh, key, Some(&saved)).await?;
        Ok(version(held, &saved))
    }
}
