//! The user's settings as a coding agent reads and sets them: dotted keys over the values the
//! mesh holds (`flsh.zdr`, `harness.claude.enabled`, `docker.containers`...), as JSON.
//!
//! A node reads them from its replica and checks a change with `Settings::set` before it asks
//! the user. A desktop checks it again and writes the section it changed, with `Desk::set_setting`.

use crate::{
    ApiError, FlshSettings, HarnessEnv, HarnessSettings, ModelId, SecretText, check_agent,
    check_compact, check_driver, check_model_compacts, check_settings,
    node::{
        EnvSecret,
        agent::{Effort, valid_model},
        harness::{AutoCompact, HARNESSES, HarnessConfig, HarnessDriver, ModelCompact},
        mesh_state::{
            AssistantSettings, DictationSettings, DockerSettings, EditorSettings,
            ToolUpdateSettings, VoiceProvider, VoiceSettings,
        },
    },
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// The longest instructions, in bytes.
pub const MAX_INSTRUCTIONS: usize = 16 * 1024;

/// The skins a desktop offers, as `skin.ts` lists them.
pub const SKINS: &[&str] = &[
    "flashmind",
    "linear",
    "studio",
    "glass",
    "glass-clear",
    "classic",
    "quiet",
    "github",
    "zed",
    "tokyo",
    "mocha",
    "nord",
    "gruvbox",
    "rosepine",
    "geist",
    "mono",
    "paper",
    "solarized",
    "macos",
    "glass-light",
    "warm",
];

/// How a project's front page lays out, as `skin.ts` lists them.
pub const LAYOUTS: &[&str] = &["board", "list"];

/// The settings every machine shares, as the mesh holds them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    pub flsh: FlshSettings,
    /// By agent. An agent with none runs with its defaults.
    pub harnesses: BTreeMap<String, HarnessConfig>,
    pub skill_sync: bool,
    pub docker: DockerSettings,
    pub tool_updates: ToolUpdateSettings,
    pub editor: EditorSettings,
    pub assistant: AssistantSettings,
    pub dictation: DictationSettings,
    pub voice: VoiceSettings,
    /// The newest saved text of the user's instructions.
    pub instructions: String,
}

/// What a `Settings::set` changed, so the desktop knows which record to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changed {
    Flsh,
    /// One agent's shared settings.
    Harness(String),
    SkillSync,
    Docker,
    ToolUpdates,
    Editor,
    Assistant,
    Dictation,
    Voice,
    Instructions,
    /// A key one desktop keeps for itself (`Settings::is_local`): nothing in the mesh.
    Local,
}

impl Settings {
    /// Whether `key` is kept by each desktop on its own, not in the mesh.
    pub fn is_local(key: &str) -> bool {
        matches!(key, "theme" | "theme.system" | "layout.project")
    }

    /// Every key with the values it takes, for an agent to read.
    pub fn keys() -> Vec<(String, String)> {
        let on_off = "true, false or null (the default)";
        let rows = [
            ("flsh.zdr", on_off.to_owned()),
            ("flsh.allow_fallbacks", on_off.to_owned()),
            ("flsh.sort", "price, throughput, latency or null".to_owned()),
            (
                "flsh.quantizations",
                "a list of int4, int8, fp4, fp6, fp8, fp16, bf16, fp32, unknown; [] is any"
                    .to_owned(),
            ),
            (
                "flsh.autocompact",
                "{\"enabled\": bool, \"tokens\": 1000 to 10000000 or null} or null".to_owned(),
            ),
            (
                "flsh.stream_idle_timeout_secs",
                "seconds above 0, or null".to_owned(),
            ),
            (
                "flsh.models",
                "the whole list of per-model rules: {model, autocompact, inherits_compaction, \
                 quantizations, only}"
                    .to_owned(),
            ),
            ("harness.<agent>.enabled", "true or false".to_owned()),
            (
                "harness.<agent>.args",
                "a list of launch arguments".to_owned(),
            ),
            (
                "harness.<agent>.driver",
                "acp or direct (direct: claude and codex only)".to_owned(),
            ),
            (
                "harness.<agent>.default_model",
                "a model id, or null".to_owned(),
            ),
            (
                "harness.<agent>.compact",
                "{\"enabled\": bool, \"percent\": 1 to 100, \"tokens\": above 0} or null"
                    .to_owned(),
            ),
            (
                "harness.<agent>.compact_models",
                "a list of {model, compact}, for claude, codex and pi".to_owned(),
            ),
            (
                "harness.<agent>.env.<NAME>",
                "a text value, or null to remove; write-only, get lists names".to_owned(),
            ),
            ("skills.sync", "true or false".to_owned()),
            ("docker.containers", on_off.to_owned()),
            ("tools.patch_updates", on_off.to_owned()),
            ("editor.vim", on_off.to_owned()),
            ("assistant.agent", "an agent name, or null".to_owned()),
            ("assistant.model", "a model id, or null".to_owned()),
            (
                "assistant.effort",
                "off, minimal, low, medium, high, xhigh, max, none, ultra or null".to_owned(),
            ),
            ("assistant.fast", on_off.to_owned()),
            ("dictation.enabled", "true or false".to_owned()),
            ("dictation.model", "a model id, or null".to_owned()),
            (
                "voice.provider",
                "openai, gemini, elevenlabs or null".to_owned(),
            ),
            (
                "voice.openai_voice, voice.gemini_model, voice.gemini_voice, \
                 voice.elevenlabs_agent, voice.elevenlabs_voice",
                "a name, or null".to_owned(),
            ),
            (
                "instructions",
                format!("the whole text, at most {MAX_INSTRUCTIONS} bytes"),
            ),
            ("theme", format!("one of {}", SKINS.join(", "))),
            ("theme.system", "true or false".to_owned()),
            ("layout.project", LAYOUTS.join(" or ")),
        ];

        rows.into_iter()
            .map(|(key, values)| (key.to_owned(), values))
            .collect()
    }

    /// Every mesh key with its value, as a JSON object. A harness's environment is its variable
    /// names only, under `harness.<agent>.env`.
    pub fn get(&self) -> Value {
        let mut out = Map::new();
        let mut put = |key: &str, value: Value| {
            out.insert(key.to_owned(), value);
        };
        let flsh = &self.flsh;
        put("flsh.zdr", json!(flsh.zdr));
        put("flsh.allow_fallbacks", json!(flsh.allow_fallbacks));
        put("flsh.sort", json!(flsh.sort));
        put("flsh.quantizations", json!(flsh.quantizations));
        put("flsh.autocompact", json!(flsh.autocompact));
        put(
            "flsh.stream_idle_timeout_secs",
            json!(flsh.stream_idle_timeout_secs),
        );
        put("flsh.models", json!(flsh.models));

        let mut agents: Vec<&str> = HARNESSES.iter().map(|harness| harness.agent).collect();

        for agent in self.harnesses.keys() {
            if !agents.contains(&agent.as_str()) {
                agents.push(agent);
            }
        }

        for agent in agents {
            let config = self
                .harnesses
                .get(agent)
                .cloned()
                .unwrap_or_else(|| HarnessConfig::new(agent));
            let names: Vec<&str> = config.env.iter().map(|var| var.name.as_str()).collect();
            put(&format!("harness.{agent}.enabled"), json!(config.enabled));
            put(&format!("harness.{agent}.args"), json!(config.args));
            put(
                &format!("harness.{agent}.driver"),
                json!(match config.driver {
                    HarnessDriver::Direct => "direct",
                    HarnessDriver::Acp | HarnessDriver::Other => "acp",
                }),
            );
            put(
                &format!("harness.{agent}.default_model"),
                json!(config.default_model),
            );
            put(&format!("harness.{agent}.compact"), json!(config.compact));
            put(
                &format!("harness.{agent}.compact_models"),
                json!(config.compact_models),
            );
            put(&format!("harness.{agent}.env"), json!(names));
        }

        put("skills.sync", json!(self.skill_sync));
        put(
            "docker.containers",
            json!(self.docker.containers.unwrap_or(true)),
        );
        put(
            "tools.patch_updates",
            json!(self.tool_updates.patches.unwrap_or(true)),
        );
        put("editor.vim", json!(self.editor.vim));
        put("assistant.agent", json!(self.assistant.agent));
        put("assistant.model", json!(self.assistant.model));
        put("assistant.effort", json!(self.assistant.effort));
        put("assistant.fast", json!(self.assistant.fast));
        put("dictation.enabled", json!(self.dictation.enabled));
        put("dictation.model", json!(self.dictation.model));
        put("voice.provider", json!(self.voice.provider));
        put("voice.openai_voice", json!(self.voice.openai_voice));
        put("voice.gemini_model", json!(self.voice.gemini_model));
        put("voice.gemini_voice", json!(self.voice.gemini_voice));
        put("voice.elevenlabs_agent", json!(self.voice.elevenlabs_agent));
        put("voice.elevenlabs_voice", json!(self.voice.elevenlabs_voice));
        put("instructions", json!(self.instructions));

        Value::Object(out)
    }

    /// Sets `key` to `value`, or says why it cannot be set. Nothing changes when it cannot.
    pub fn set(&mut self, key: &str, value: Value) -> Result<Changed, String> {
        if let Some((agent, field)) = harness_key(key) {
            check_agent(agent).map_err(plain)?;
            let mut config = self
                .harnesses
                .get(agent)
                .cloned()
                .unwrap_or_else(|| HarnessConfig::new(agent));
            set_harness(&mut config, field, value)?;
            self.harnesses.insert(agent.to_owned(), config);

            return Ok(Changed::Harness(agent.to_owned()));
        }

        if let Some(field) = key.strip_prefix("flsh.") {
            let mut next = self.flsh.clone();

            match field {
                "zdr" => next.zdr = take(key, value)?,
                "allow_fallbacks" => next.allow_fallbacks = take(key, value)?,
                "sort" => next.sort = take(key, value)?,
                "quantizations" => next.quantizations = take(key, value)?,
                "autocompact" => next.autocompact = take(key, value)?,
                "stream_idle_timeout_secs" => next.stream_idle_timeout_secs = take(key, value)?,
                "models" => next.models = take(key, value)?,
                _ => return Err(unknown(key)),
            }

            next.check().map_err(|e| e.to_string())?;
            self.flsh = next;

            return Ok(Changed::Flsh);
        }

        match key {
            "skills.sync" => {
                self.skill_sync = take(key, value)?;
                Ok(Changed::SkillSync)
            }
            "docker.containers" => {
                self.docker.containers = take(key, value)?;
                Ok(Changed::Docker)
            }
            "tools.patch_updates" => {
                self.tool_updates.patches = take(key, value)?;
                Ok(Changed::ToolUpdates)
            }
            "editor.vim" => {
                self.editor.vim = take(key, value)?;
                Ok(Changed::Editor)
            }
            "assistant.agent" | "assistant.model" | "assistant.effort" | "assistant.fast" => {
                let mut next = self.assistant.clone();

                match key {
                    "assistant.agent" => {
                        next.agent = take(key, value)?;

                        if let Some(agent) = &next.agent {
                            check_agent(agent).map_err(plain)?;
                        }
                    }
                    "assistant.model" => {
                        next.model = take(key, value)?;

                        if next.model.as_deref().is_some_and(|m| !valid_model(m)) {
                            return Err("Enter a valid model id.".to_owned());
                        }
                    }
                    "assistant.effort" => next.effort = take::<Option<Effort>>(key, value)?,
                    _ => next.fast = take(key, value)?,
                }

                self.assistant = next;
                Ok(Changed::Assistant)
            }
            "dictation.enabled" | "dictation.model" => {
                let mut next = self.dictation.clone();

                if key == "dictation.enabled" {
                    next.enabled = take(key, value)?;
                } else {
                    next.model = take(key, value)?;
                }

                next.check().map_err(plain)?;
                self.dictation = next;
                Ok(Changed::Dictation)
            }
            "voice.provider"
            | "voice.openai_voice"
            | "voice.gemini_model"
            | "voice.gemini_voice"
            | "voice.elevenlabs_agent"
            | "voice.elevenlabs_voice" => {
                let mut next = self.voice.clone();

                match key {
                    "voice.provider" => next.provider = take::<Option<VoiceProvider>>(key, value)?,
                    "voice.openai_voice" => next.openai_voice = take(key, value)?,
                    "voice.gemini_model" => next.gemini_model = take(key, value)?,
                    "voice.gemini_voice" => next.gemini_voice = take(key, value)?,
                    "voice.elevenlabs_agent" => next.elevenlabs_agent = take(key, value)?,
                    _ => next.elevenlabs_voice = take(key, value)?,
                }

                next.check().map_err(plain)?;
                self.voice = next;
                Ok(Changed::Voice)
            }
            "instructions" => {
                let text: String = take(key, value)?;

                if text.len() > MAX_INSTRUCTIONS {
                    return Err(format!(
                        "Instructions can be at most {} KB.",
                        MAX_INSTRUCTIONS / 1024
                    ));
                }

                self.instructions = text;
                Ok(Changed::Instructions)
            }
            "theme" => {
                let id: String = take(key, value)?;

                if !SKINS.contains(&id.as_str()) {
                    return Err(format!(
                        "{id:?} is not a theme. Use one of: {}.",
                        SKINS.join(", ")
                    ));
                }

                Ok(Changed::Local)
            }
            "theme.system" => {
                take::<bool>(key, value)?;
                Ok(Changed::Local)
            }
            "layout.project" => {
                let layout: String = take(key, value)?;

                if !LAYOUTS.contains(&layout.as_str()) {
                    return Err(format!("A layout is {}.", LAYOUTS.join(" or ")));
                }

                Ok(Changed::Local)
            }
            _ => Err(unknown(key)),
        }
    }
}

/// The agent and the field after it of a `harness.<agent>.<field>` key. A field can have dots of
/// its own (`env.<NAME>`).
pub fn harness_key(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix("harness.")?.split_once('.')
}

/// Sets `field` of one agent's shared settings, or says why it cannot be set. Nothing changes
/// when it cannot. The program and home folder are paths on one machine, so they are not here.
pub fn set_harness(config: &mut HarnessConfig, field: &str, value: Value) -> Result<(), String> {
    let key = format!("harness.{}.{field}", config.agent);
    let agent = config.agent.clone();

    if let Some(name) = field.strip_prefix("env.") {
        let secret: Option<String> = take(&key, value)?;
        // The names of the rest and this one, as `check_settings` checks them: the name, the
        // value's size and how many there are.
        let mut env: Vec<HarnessEnv> = config
            .env
            .iter()
            .filter(|var| var.name != name)
            .map(|var| HarnessEnv {
                name: var.name.clone(),
                value: None,
            })
            .collect();
        env.push(HarnessEnv {
            name: name.to_owned(),
            value: Some(SecretText::new(secret.clone().unwrap_or_default())),
        });
        let checked = check_settings(HarnessSettings {
            enabled: true,
            program: String::new(),
            home: String::new(),
            args: Vec::new(),
            env,
        })
        .map_err(plain)?;
        let name = checked
            .env
            .last()
            .map(|var| var.name.clone())
            .unwrap_or_default();
        config.env.retain(|var| var.name != name);

        if let Some(secret) = secret {
            config.env.push(EnvSecret {
                name,
                value: SecretText::new(secret),
            });
        }

        return Ok(());
    }

    match field {
        "enabled" => config.enabled = take(&key, value)?,
        "args" => {
            let args: Vec<String> = take(&key, value)?;
            config.args = check_settings(HarnessSettings {
                enabled: true,
                program: String::new(),
                home: String::new(),
                args,
                env: Vec::new(),
            })
            .map_err(plain)?
            .args;
        }
        "driver" => {
            let driver = match take::<String>(&key, value)?.as_str() {
                "acp" => HarnessDriver::Acp,
                "direct" => HarnessDriver::Direct,
                other => return Err(format!("A driver is acp or direct, not {other:?}.")),
            };
            check_driver(&agent, driver).map_err(plain)?;
            config.driver = driver;
        }
        "default_model" => {
            let model: Option<ModelId> = take(&key, value)?;

            if model
                .as_ref()
                .is_some_and(|model| !valid_model(model.as_ref()))
            {
                return Err("Enter a valid model id.".to_owned());
            }

            config.default_model = model;
        }
        "compact" => {
            let compact: Option<AutoCompact> = take(&key, value)?;
            check_compact(compact).map_err(plain)?;
            config.compact = compact;
        }
        "compact_models" => {
            let rules: Vec<ModelCompact> = take(&key, value)?;
            check_model_compacts(&agent, &rules).map_err(plain)?;
            config.compact_models = rules;
        }
        _ => return Err(unknown(&key)),
    }

    Ok(())
}

fn take<T: DeserializeOwned>(key: &str, value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| format!("{key} does not take that value: {e}."))
}

fn unknown(key: &str) -> String {
    format!("There is no setting {key:?}. `get` lists them.")
}

/// An error's message without its kind.
fn plain(error: ApiError) -> String {
    match error {
        ApiError::BadRequest { message } | ApiError::Conflict { message } => message,
        other => other.to_string(),
    }
}

#[cfg(test)]
#[path = "tests/settings.rs"]
mod tests;
