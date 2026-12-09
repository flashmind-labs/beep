//! Subagents in a live session (`Subagent`, `Activity`, `Run`): the tool
//! call that started one, and what its entry says of it (written in
//! `super::live`).

use crate::text::valid_id;
use anyhow::{Context, Result, bail};
use beep_proto::SessionId;
use beep_proto::node::agent::{Entry, EntryKind};
use serde_json::Value;
use std::path::PathBuf;

/// A native conversation, addressed separately from the process that owns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Conversation<'a> {
    Codex(&'a str),
    Agy(&'a str),
    Claude { parent: &'a str, agent: &'a str },
    Pi { parent: &'a str, child: &'a str },
    Flsh { parent: &'a str, agent: &'a str },
}

impl<'a> TryFrom<&'a str> for Conversation<'a> {
    type Error = anyhow::Error;

    fn try_from(id: &'a str) -> Result<Self> {
        let mut parts = id
            .strip_prefix("subagent:")
            .context("missing subagent prefix")?
            .split(':');
        let harness = parts.next().context("missing subagent harness")?;
        let first = parts
            .next()
            .filter(|part| valid_id(part))
            .context("invalid subagent id")?;
        let found = match harness {
            "codex" => Self::Codex(first),
            "agy" => Self::Agy(first),
            "claude" | "pi" | "flsh" => {
                let second = parts
                    .next()
                    .filter(|part| valid_id(part))
                    .context("invalid subagent child id")?;
                match harness {
                    "claude" => Self::Claude {
                        parent: first,
                        agent: second,
                    },
                    "pi" => Self::Pi {
                        parent: first,
                        child: second,
                    },
                    _ => Self::Flsh {
                        parent: first,
                        agent: second,
                    },
                }
            }
            _ => bail!("unknown subagent harness"),
        };

        if parts.next().is_some() {
            bail!("too many subagent id parts");
        }

        Ok(found)
    }
}

impl std::fmt::Display for Conversation<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Codex(thread) => write!(f, "subagent:codex:{thread}"),
            Self::Agy(child) => write!(f, "subagent:agy:{child}"),
            Self::Claude { parent, agent } => write!(f, "subagent:claude:{parent}:{agent}"),
            Self::Pi { parent, child } => write!(f, "subagent:pi:{parent}:{child}"),
            Self::Flsh { parent, agent } => write!(f, "subagent:flsh:{parent}:{agent}"),
        }
    }
}

/// The conversation of the flsh agent `uuid` (as its parent's tools name
/// it) run by the flsh session `parent`.
pub(crate) fn flsh_conversation((parent, uuid): (&str, &str)) -> Option<String> {
    let agent = flsh_agent_key(uuid)?;
    valid_id(parent).then(|| {
        Conversation::Flsh {
            parent,
            agent: &agent,
        }
        .to_string()
    })
}

/// The 32 lowercase hex digits of a flsh agent `uuid`.
pub(crate) fn flsh_hex_id(uuid: &str) -> Option<String> {
    let simple = uuid.replace('-', "").to_ascii_lowercase();
    (simple.len() == 32 && simple.bytes().all(|b| b.is_ascii_hexdigit())).then_some(simple)
}

/// The key flsh saves the agent `uuid` under: `agent_<id>` with the dashes
/// left out.
pub(crate) fn flsh_agent_key(uuid: &str) -> Option<String> {
    flsh_hex_id(uuid).map(|simple| format!("agent_{simple}"))
}

/// Parses flsh's `delegate` result (`Agent spawned: <name> (<short id>)` or
/// `Agent spawned: <short id>`), returning any agent name, the 8-hex-digit
/// short id and any lines after the spawn line.
pub(crate) fn flsh_spawned(output: &str) -> Option<(Option<&str>, &str, &str)> {
    let rest = output.strip_prefix("Agent spawned: ")?;
    let (line, tail) = rest
        .split_once('\n')
        .map_or((rest, ""), |(line, tail)| (line, tail.trim()));
    let line = line.trim();
    let (name, short) = match line.strip_suffix(')') {
        Some(before) => {
            let (name, short) = before.rsplit_once(" (")?;
            (Some(name.trim()).filter(|name| !name.is_empty()), short)
        }
        None => (None, line),
    };
    (short.len() == 8 && short.bytes().all(|b| b.is_ascii_hexdigit()))
        .then_some((name, short, tail))
}

/// The agent, by the name or id it was given, that flsh's `communicate`
/// result (`Agent <agent> resumed with your message.`) says it woke from
/// finished. A message queued for a running agent wakes nothing.
pub(crate) fn flsh_resumed(output: &str) -> Option<&str> {
    output
        .trim()
        .strip_prefix("Agent ")?
        .strip_suffix(" resumed with your message.")
}

/// The title codex-acp gives the call that starts subagents.
const CODEX_SPAWN: &str = "spawnAgent";
/// The tool pi's subagent packages add, which also manages their runs.
const PI_SPAWN: &str = "subagent";
/// Claude Code's tools that start a subagent, the older name last.
pub(crate) const CLAUDE_SPAWNS: [&str; 2] = ["Agent", "Task"];
/// The longest name or title taken from a call.
const MAX_NAME: usize = 120;

/// What a tool call that started a subagent says of it.
#[derive(Debug, Default, Clone)]
pub(crate) struct Subagent {
    /// Its type or custom agent's name, such as `Explore` (Claude Code's
    /// `subagent_type`).
    pub(crate) name: Option<String>,
    /// The model requested for this subagent.
    pub(crate) model: Option<String>,
    /// The Codex threads it runs in.
    pub(crate) threads: Vec<String>,
    /// Codex said it ended.
    pub(crate) ended: bool,
    /// Started by Codex, which sends none of its calls.
    pub(crate) codex: bool,
    /// Sent asynchronously by flsh on a spawned agent's first event, after
    /// the `delegate` call that started it.
    pub(crate) flsh_agent: bool,
    /// Started by flsh's `delegate` tool, waiting for its `flsh_agent` card.
    pub(crate) flsh_delegate: bool,
    /// The 8-hex-digit short id `delegate` reported, or the full hex id
    /// `flsh_agent` carries without dashes.
    pub(crate) flsh_id: Option<String>,
    /// The name `delegate` reported, which `communicate` takes; a persona
    /// shown as `name` is not one.
    pub(crate) flsh_name: Option<String>,
    /// The conversation a flsh agent saves, `subagent:flsh:<parent>:<agent>`.
    /// flsh 0.4.6 and older save none: it is shown once its file exists.
    pub(crate) session: Option<String>,
    /// The title its entry shows in place of the call's: a Codex
    /// subagent's task, else the first line of what it was asked.
    pub(crate) title: Option<String>,
    /// The session file of a running pi subagent's child, from the
    /// progress its `subagent` call reports (the call's result names it only
    /// when the run ends).
    pub(crate) pi_file: Option<PathBuf>,
}

impl Subagent {
    /// Takes the child's session file from a pi call's output: the first
    /// progress entry's, else the first result's. Returns how many tools
    /// that child has run, as its progress counts them.
    pub(crate) fn note_output(&mut self, output: &Value) -> Option<usize> {
        let first = |list: &Value| {
            list.as_array()
                .into_iter()
                .flatten()
                .find_map(|entry| entry["sessionFile"].as_str())
                .map(PathBuf::from)
        };
        let details = &output["details"];

        if let Some(file) = first(&details["progress"]).or_else(|| first(&details["results"])) {
            self.pi_file = Some(file);
        }

        details["progress"][0]["toolCount"]
            .as_u64()
            .and_then(|count| usize::try_from(count).ok())
    }

    /// The subagent the call `title` of tool `tool` with `input` starts, if
    /// it starts one. `parent` is the flsh session that makes the call.
    pub(crate) fn of_call(
        tool: Option<&str>,
        title: &str,
        input: Option<&Value>,
        parent: Option<&str>,
    ) -> Option<Self> {
        let Some(input) = input else {
            return (tool.is_none() || tool == Some("delegate"))
                .then(|| flsh_delegate_title(title))
                .flatten();
        };

        if tool == Some("flsh_agent") && input["flshAgent"] == true {
            let id = text(input, "name");
            let flsh_id = id.as_deref().and_then(flsh_hex_id);
            let session = parent.zip(id.as_deref()).and_then(flsh_conversation);
            // Newer flsh puts the agent's UUID in `name` (its human name came
            // on `delegate`); older flsh put the human name there.
            let name = id.filter(|_| flsh_id.is_none());
            return Some(Self {
                session,
                name,
                model: text(input, "model"),
                flsh_agent: true,
                flsh_id,
                ..Self::default()
            });
        }

        if tool == Some("delegate") || (tool.is_none() && title == "delegate") {
            return Some(Self {
                name: text(input, "name").or_else(|| text(input, "persona")),
                model: text(input, "model"),
                title: text(input, "task"),
                flsh_delegate: true,
                ..Self::default()
            });
        }

        if tool.unwrap_or(title) == PI_SPAWN {
            return pi_spawn(input);
        }

        if title == CODEX_SPAWN {
            let asked = input["prompt"]
                .as_str()
                .and_then(|prompt| prompt.lines().next());
            return Some(Self {
                threads: threads(input),
                model: text(input, "model"),
                codex: true,
                title: Some(asked.map_or_else(
                    || "Subagent".to_owned(),
                    |line| crate::text::cut(line.trim(), MAX_NAME),
                )),
                ..Self::default()
            });
        }

        if let Ok(activity) = Activity::try_from(input) {
            return Some(Self {
                threads: vec![activity.thread],
                ended: activity.ended,
                codex: true,
                title: Some(activity.task),
                ..Self::default()
            });
        }

        // Claude Code leaves out `subagent_type` for its default agent.
        let name = text(input, "subagent_type");
        if name.is_none() && !tool.is_some_and(|tool| CLAUDE_SPAWNS.contains(&tool)) {
            return None;
        }

        Some(Self {
            name,
            model: text(input, "model"),
            ..Self::default()
        })
    }

    /// Whether this subagent runs outside the parent turn and reports its own
    /// end when the parent turn is cancelled.
    pub(crate) fn survives_turn_cancel(&self) -> bool {
        self.codex || self.flsh_agent || (self.flsh_delegate && self.flsh_id.is_some())
    }

    /// Takes the threads a later update of a Codex spawn names.
    pub(crate) fn update(&mut self, input: Option<&Value>) {
        for thread in input.map(threads).unwrap_or_default() {
            if !self.threads.contains(&thread) {
                self.threads.push(thread);
            }
        }
    }

    /// Whether this flsh subagent is the one `agent` names: the name or
    /// short id `delegate` reported, or its UUID.
    pub(crate) fn flsh_named(&self, agent: &str) -> bool {
        if !self.flsh_agent && !self.flsh_delegate {
            return false;
        }

        let hex = agent.replace('-', "").to_ascii_lowercase();
        let is_id = hex.len() >= 8 && hex.bytes().all(|b| b.is_ascii_hexdigit());
        let id_matches = self
            .flsh_id
            .as_deref()
            .is_some_and(|id| is_id && (id.starts_with(&hex) || hex.starts_with(id)));

        id_matches || self.flsh_name.as_deref() == Some(agent)
    }
}

/// A pi `subagent` call that runs one agent (`agent`, `task`), several in
/// parallel (`tasks`) or a chain (`chain`). A call with an `action` manages
/// runs and starts none.
fn pi_spawn(input: &Value) -> Option<Subagent> {
    if input.get("action").is_some() {
        return None;
    }

    let first = ["tasks", "chain"]
        .iter()
        .find_map(|key| input[*key].as_array()?.first())
        .unwrap_or(input);
    let name = text(first, "agent")?;
    let title = first["task"]
        .as_str()
        .and_then(|task| task.lines().map(str::trim).find(|line| !line.is_empty()))
        .map(|line| crate::text::cut(line, MAX_NAME));

    Some(Subagent {
        name: Some(name),
        model: text(first, "model").or_else(|| text(input, "model")),
        title,
        ..Subagent::default()
    })
}

/// codex-acp's report that a subagent started, ended or was talked to
/// (`agentThreadId`, `agentPath`). codex-acp sends none of a subagent's own
/// calls, only `spawnAgent` with the threads it started
/// (`receiverThreadIds`), so its steps are read from the thread's rollout
/// (`crate::logs::found::Stores::codex_run`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Activity {
    pub(crate) thread: String,
    /// Its task's name, from the last part of its path: `sleep_test`.
    pub(crate) task: String,
    pub(crate) ended: bool,
}

impl TryFrom<&Value> for Activity {
    type Error = anyhow::Error;

    /// The activity `input` reports; rejects any other call, and
    /// the root agent's own.
    fn try_from(input: &Value) -> Result<Self> {
        let thread = text(input, "agentThreadId").context("missing agent thread id")?;
        let path = input["agentPath"].as_str().context("missing agent path")?;
        let task = path
            .trim()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .map(str::trim)
            .filter(|task| !task.is_empty() && *task != "root")
            .map(|task| crate::text::cut(task, MAX_NAME))
            .context("not a subagent path")?;
        let ended = matches!(
            input["activityKind"].as_str(),
            Some("completed" | "interrupted")
        );
        Ok(Self {
            thread,
            task,
            ended,
        })
    }
}

/// What a subagent's own log says, read from disk.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Run {
    /// The independently readable conversation, when its file exists.
    pub(crate) session: Option<SessionId>,
    /// Its last steps, oldest first.
    pub(crate) steps: Vec<RunStep>,
    /// How many steps it ran in all.
    pub(crate) count: usize,
    /// What it said last.
    pub(crate) result: Option<String>,
    /// It has not finished its work.
    pub(crate) working: bool,
    /// Its role or name.
    pub(crate) name: Option<String>,
    /// The model recorded in its own transcript.
    pub(crate) model: Option<String>,
    /// Its task's name.
    pub(crate) task: Option<String>,
}

impl Run {
    /// A recovered child uses the same card format as an ACP spawn.
    pub(crate) fn entry(&self) -> Entry {
        let status = if self.working {
            "in_progress"
        } else {
            "completed"
        };
        self.entry_with_status(status)
    }

    pub(crate) fn entry_with_status(&self, status: &str) -> Entry {
        let title = self
            .task
            .as_deref()
            .or(self.name.as_deref())
            .unwrap_or("Subagent");
        let mut text = format!("{title} [{status}]");
        let steps = self.steps.iter().map(|step| {
            let status = if step.done || !self.working {
                "completed"
            } else {
                "in_progress"
            };
            (status, step.title.as_str())
        });
        push_steps(
            &mut text,
            self.count,
            steps,
            self.name.as_deref(),
            self.session.as_ref().map(AsRef::as_ref),
            self.model.as_deref(),
        );
        if let Some(result) = &self.result {
            text.push('\n');
            text.push_str(result);
        }
        Entry::new(EntryKind::Tool, crate::text::cut(&text, 16 * 1024))
    }
}

/// Appends the `[steps]`, `[step <status>]`, `[agent]`, `[session]` and
/// `[model]` lines of a subagent card to `text`.
pub(crate) fn push_steps<S: AsRef<str>, T: AsRef<str>>(
    text: &mut String,
    count: usize,
    steps: impl IntoIterator<Item = (S, T)>,
    name: Option<&str>,
    session: Option<&str>,
    model: Option<&str>,
) {
    text.push_str(&format!("\n[steps] {count}"));
    for (status, title) in steps {
        let status = status.as_ref();
        let title = title.as_ref().lines().next().unwrap_or_default();
        text.push_str(&format!(
            "\n[step {status}] {}",
            crate::text::cut(title, MAX_NAME)
        ));
    }
    if let Some(name) = name {
        text.push_str(&format!("\n[agent] {}", crate::text::cut(name, MAX_NAME)));
    }
    if let Some(session) = session {
        text.push_str(&format!("\n[session] {session}"));
    }
    if let Some(model) = model {
        text.push_str(&format!("\n[model] {}", crate::text::cut(model, MAX_NAME)));
    }
}

/// One call a subagent made.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RunStep {
    pub(crate) title: String,
    pub(crate) done: bool,
}

/// The threads in a Codex spawn's `receiverThreadIds`.
fn threads(input: &Value) -> Vec<String> {
    let Value::Array(ids) = &input["receiverThreadIds"] else {
        return Vec::new();
    };
    ids.iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A live flsh `delegate` call, which carries its summary in `title` without
/// `rawInput`: `delegate: Delegating: <task>` plus optional `Name:`,
/// `Persona:` and `Model:` lines.
fn flsh_delegate_title(title: &str) -> Option<Subagent> {
    if title == "delegate" {
        return Some(Subagent {
            flsh_delegate: true,
            ..Subagent::default()
        });
    }

    let rest = title.strip_prefix("delegate: Delegating: ")?;
    let mut lines = rest.lines();
    let task = lines.next().and_then(trimmed);
    let mut name = None;
    let mut persona = None;
    let mut model = None;

    for line in lines {
        if let Some(value) = line.strip_prefix("Name: ") {
            name = trimmed(value);
        } else if let Some(value) = line.strip_prefix("Persona: ") {
            persona = trimmed(value);
        } else if let Some(value) = line.strip_prefix("Model: ") {
            model = trimmed(value);
        }
    }

    Some(Subagent {
        name: name.or(persona),
        model,
        title: task,
        flsh_delegate: true,
        ..Subagent::default()
    })
}

fn trimmed(value: &str) -> Option<String> {
    let text = value.trim();
    (!text.is_empty()).then(|| crate::text::cut(text, MAX_NAME))
}

fn text(input: &Value, key: &str) -> Option<String> {
    input[key].as_str().and_then(trimmed)
}

#[cfg(test)]
#[path = "../tests/logs_subagent.rs"]
mod tests;
