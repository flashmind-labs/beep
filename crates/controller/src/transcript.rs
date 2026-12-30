//! Conversions from Beep wire/mesh session types into UI-ready `SessionRow`,
//! `ChatEntry`, `ToolStep`, and `TodoItem` values.

use crate::{
    state::{ChatEntry, ChatEntryKind, ProjectSummary, SessionRow, TodoItem, TodoStatus, ToolStep},
    status::{RowStatus, RowStatusFacts},
};
use beep_proto::{
    AgentEntry, AgentEntryKind, AgentPlanStatus, AgentPlanStep, AgentStatus, MachineSession,
    node::agent::ParentLink,
};
use chrono::{DateTime, Local, Utc};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

/// Maps a mesh `MachineSession` into a UI `SessionRow`, resolving its single status slot
/// via `RowStatus::from_facts`.
pub(crate) fn session_row(
    session: &MachineSession,
    parent: Option<&ParentLink>,
    projects: &[ProjectSummary],
    project_places: &[(String, String, String)],
    failed: bool,
    now_ms: i64,
) -> SessionRow {
    let is_running = matches!(
        session.status,
        AgentStatus::Starting {} | AgentStatus::Working {} | AgentStatus::Running {}
    ) || session.subagents > 0;
    let facts = RowStatusFacts {
        needs_you: session.question.is_some() || matches!(session.status, AgentStatus::Asking {}),
        working: is_running,
        failed,
        unread: matches!(session.status, AgentStatus::Waiting {}),
    };
    let status = RowStatus::from_facts(facts);

    let (project_id, project_name) =
        match_project(&session.machine_id, &session.cwd, projects, project_places);
    let updated_ms = system_time_ms(session.last_activity);
    let updated_label = format_relative_ms(updated_ms, now_ms);
    let cwd = (!session.cwd.trim().is_empty()).then(|| PathBuf::from(&session.cwd));
    let branch = session
        .place
        .as_ref()
        .and_then(|place| place.branch.clone());
    let title = session
        .title
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| fallback_title(session));

    let last_message_preview = session
        .reply
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| first_preview_line(text, 140))
        .or_else(|| {
            session
                .question
                .as_ref()
                .map(|q| first_preview_line(q.text.trim(), 140))
                .filter(|s| !s.is_empty())
        });

    let last_command = session
        .doing
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            session
                .question
                .as_ref()
                .and_then(|q| q.detail.as_deref().or(Some(q.text.as_str())))
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        });

    SessionRow {
        manager: session.assistant
            && !session.cwd.is_empty()
            && project_places.iter().any(|(_, machine, path)| {
                machine == &session.machine_id
                    && normalize_folder(path) == normalize_folder(&session.cwd)
            }),
        id: session.id.to_string(),
        machine_id: session.machine_id.clone(),
        machine_name: session.machine_name.clone(),
        project_id,
        project_name,
        parent_id: parent.map(|link| link.session.to_string()),
        title,
        agent: session.agent.clone(),
        model: session.model.as_ref().map(ToString::to_string),
        status,
        doing: session
            .doing
            .clone()
            .or_else(|| session.question.as_ref().map(|q| q.text.clone())),
        updated_label,
        updated_ms,
        changed_files: 0,
        cwd,
        branch,
        last_message_preview,
        last_command,
        is_running,
        is_idle: !is_running && matches!(session.status, AgentStatus::Idle {}),
    }
}

fn fallback_title(session: &MachineSession) -> String {
    if let Some(reply) = session
        .reply
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        return truncate_chars(reply, 72);
    }

    if !session.cwd.trim().is_empty()
        && let Some(leaf) = std::path::Path::new(&session.cwd)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
    {
        return format!("{} in {leaf}", session.agent);
    }

    format!("{} session", session.agent)
}

/// Finds the longest-matching project checkout for `(machine_id, cwd)`.
/// `project_places` holds `(project_id, machine_id, folder)` entries.
pub(crate) fn match_project(
    machine_id: &str,
    cwd: &str,
    projects: &[ProjectSummary],
    project_places: &[(String, String, String)],
) -> (Option<String>, Option<String>) {
    let cwd_norm = normalize_folder(cwd);
    if cwd_norm.is_empty() {
        return (None, None);
    }

    let mut best: Option<(usize, &str)> = None;
    for (proj_id, place_machine, folder) in project_places {
        if place_machine != machine_id {
            continue;
        }
        let folder_norm = normalize_folder(folder);
        if folder_norm.is_empty() {
            continue;
        }
        if path_is_within(&cwd_norm, &folder_norm)
            && best.is_none_or(|(len, _)| folder_norm.len() > len)
        {
            best = Some((folder_norm.len(), proj_id.as_str()));
        }
    }

    if let Some((_, proj_id)) = best {
        let name = projects
            .iter()
            .find(|project| project.id == proj_id)
            .map(|project| project.name.clone());
        return (Some(proj_id.to_owned()), name);
    }

    // Fallback: match against local_path if place list did not contain this machine.
    let mut best_local: Option<(usize, &ProjectSummary)> = None;
    for project in projects {
        let Some(local_path) = &project.local_path else {
            continue;
        };
        let folder_norm = normalize_folder(&local_path.to_string_lossy());
        if !folder_norm.is_empty()
            && path_is_within(&cwd_norm, &folder_norm)
            && best_local.is_none_or(|(len, _)| folder_norm.len() > len)
        {
            best_local = Some((folder_norm.len(), project));
        }
    }

    best_local
        .map(|(_, project)| (Some(project.id.clone()), Some(project.name.clone())))
        .unwrap_or((None, None))
}

fn normalize_folder(path: &str) -> String {
    let trimmed = path.trim().replace('\\', "/");
    trimmed.trim_end_matches('/').to_owned()
}

fn path_is_within(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Converts raw `AgentEntry` transcript items into UI `ChatEntry` items, folding tool calls
/// into their owning assistant turn so tool steps render quietly inside assistant entries.
/// `first` is the place of the first entry in the whole transcript, so a row keeps its id when
/// older messages load before it.
/// `running_from` is the first entry index whose unfinished tool calls still belong to an active
/// turn; `None` means the session is not actively running a turn.
pub(crate) fn chat_entries(
    entries: Vec<AgentEntry>,
    agent: &str,
    model: Option<&str>,
    first: u64,
    running_from: Option<u64>,
) -> Vec<ChatEntry> {
    let mut out: Vec<ChatEntry> = Vec::with_capacity(entries.len());
    let mut pending_tools: Vec<ToolStep> = Vec::new();

    for (idx, entry) in (first..).zip(entries) {
        let id = format!("{ENTRY_ID}{idx}");
        let timestamp_label = entry.sent_at.map(format_timestamp_secs);

        match entry.kind {
            AgentEntryKind::User {} => {
                flush_pending_tools(&mut out, &mut pending_tools, agent, model);
                let text = beep_node::tags::own_words(&entry.text);
                let markdown = if text.trim().is_empty() {
                    entry.text
                } else {
                    text
                };
                out.push(ChatEntry {
                    id,
                    kind: ChatEntryKind::User,
                    markdown,
                    timestamp_label,
                });
            }
            AgentEntryKind::Agent {} => {
                let tools = std::mem::take(&mut pending_tools);
                out.push(ChatEntry {
                    id,
                    kind: ChatEntryKind::Assistant {
                        agent: agent.to_owned(),
                        model: model.map(str::to_owned),
                        tools,
                    },
                    markdown: entry.text,
                    timestamp_label,
                });
            }
            AgentEntryKind::Tool {} => {
                let step = parse_tool_step(id, idx, &entry, running_from);
                if let Some(ChatEntry {
                    kind: ChatEntryKind::Assistant { tools, .. },
                    ..
                }) = out.last_mut()
                {
                    tools.push(step);
                } else {
                    pending_tools.push(step);
                }
            }
            AgentEntryKind::Thought { .. } | AgentEntryKind::Folded {} => {
                // Thoughts and folded summaries are omitted when requesting full entries.
            }
            AgentEntryKind::Question {} | AgentEntryKind::Other {} => {
                flush_pending_tools(&mut out, &mut pending_tools, agent, model);
                let trimmed = entry.text.trim();
                if !trimmed.is_empty() {
                    out.push(ChatEntry {
                        id,
                        kind: ChatEntryKind::SystemNote,
                        markdown: trimmed.to_owned(),
                        timestamp_label,
                    });
                }
            }
        }
    }

    flush_pending_tools(&mut out, &mut pending_tools, agent, model);
    out
}

const ENTRY_ID: &str = "entry-";

/// The place in the whole transcript of the row with this id.
pub(crate) fn entry_index(id: &str) -> Option<u64> {
    id.strip_prefix(ENTRY_ID)?.parse().ok()
}

fn flush_pending_tools(
    out: &mut Vec<ChatEntry>,
    pending_tools: &mut Vec<ToolStep>,
    agent: &str,
    model: Option<&str>,
) {
    // The first step names the row, so it stays the same row while more steps join it.
    let Some(id) = pending_tools
        .first()
        .map(|step| format!("tools-{}", step.id))
    else {
        return;
    };
    let tools = std::mem::take(pending_tools);
    out.push(ChatEntry {
        id,
        kind: ChatEntryKind::Assistant {
            agent: agent.to_owned(),
            model: model.map(str::to_owned),
            tools,
        },
        markdown: String::new(),
        timestamp_label: None,
    });
}

fn parse_tool_step(
    id: String,
    idx: u64,
    entry: &AgentEntry,
    running_from: Option<u64>,
) -> ToolStep {
    let mut lines = entry.text.lines();
    let first_line = lines.next().unwrap_or("").trim();
    let rest: String = lines.collect::<Vec<_>>().join("\n");

    let (title, unfinished, failed) = if let Some(base) = first_line.strip_suffix(" [pending]") {
        (base, true, false)
    } else if let Some(base) = first_line.strip_suffix(" [in_progress]") {
        (base, true, false)
    } else if let Some(base) = first_line.strip_suffix(" [failed]") {
        (base, false, true)
    } else if let Some(base) = first_line.strip_suffix(" [completed]") {
        (base, false, false)
    } else {
        (first_line, false, false)
    };
    let running = unfinished && running_from.is_some_and(|from| idx >= from);

    let label = if !title.is_empty() {
        title.to_owned()
    } else if let Some(name) = entry.tool.as_ref().and_then(|tool| tool.name.as_deref()) {
        name.to_owned()
    } else {
        "Tool call".to_owned()
    };

    let detail = entry
        .tool
        .as_ref()
        .and_then(|tool| {
            tool.input
                .as_deref()
                .or(tool.result.as_deref())
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(|text| truncate_chars(text, 240))
        })
        .or_else(|| {
            let trimmed = rest.trim();
            (!trimmed.is_empty()).then(|| truncate_chars(trimmed, 240))
        });

    ToolStep {
        id,
        label,
        detail,
        running,
        failed,
        started_at_secs: entry.sent_at,
    }
}

/// Converts a session plan into collapsible todo dock items.
pub(crate) fn todo_items(plan: Vec<AgentPlanStep>) -> Vec<TodoItem> {
    plan.into_iter()
        .map(|step| TodoItem {
            text: step.content,
            status: match step.status {
                AgentPlanStatus::Pending {} => TodoStatus::Pending,
                AgentPlanStatus::InProgress {} => TodoStatus::InProgress,
                AgentPlanStatus::Completed {} => TodoStatus::Completed,
            },
        })
        .collect()
}

pub(crate) fn now_epoch_ms() -> i64 {
    system_time_ms(SystemTime::now())
}

pub(crate) fn system_time_ms(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

pub(crate) fn format_relative_ms(at_ms: i64, now_ms: i64) -> String {
    if at_ms <= 0 {
        return "now".to_owned();
    }

    let delta_secs = now_ms.saturating_sub(at_ms) / 1_000;
    if delta_secs < 45 {
        "just now".to_owned()
    } else if delta_secs < 3_600 {
        format!("{}m ago", (delta_secs / 60).max(1))
    } else if delta_secs < 86_400 {
        format!("{}h ago", delta_secs / 3_600)
    } else {
        format!("{}d ago", delta_secs / 86_400)
    }
}

pub(crate) fn format_timestamp_secs(secs: u64) -> String {
    i64::try_from(secs)
        .ok()
        .and_then(|s| DateTime::<Utc>::from_timestamp(s, 0))
        .map(|dt| dt.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

pub(crate) fn first_preview_line(input: &str, max_chars: usize) -> String {
    let line = input
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    truncate_chars(line, max_chars)
}

/// Enriches a `SessionRow` with the latest assistant reply preview and tool command when its
/// transcript has been loaded.
pub(crate) fn enrich_row_from_entries(row: &mut SessionRow, entries: &[ChatEntry]) {
    if row.last_message_preview.is_none() {
        row.last_message_preview = entries.iter().rev().find_map(|entry| match &entry.kind {
            ChatEntryKind::Assistant { .. } => {
                let preview = first_preview_line(&entry.markdown, 140);
                (!preview.is_empty()).then_some(preview)
            }
            _ => None,
        });
    }

    if row.last_command.is_none() {
        row.last_command = entries.iter().rev().find_map(|entry| match &entry.kind {
            ChatEntryKind::Assistant { tools, .. } => tools.last().map(|step| step.label.clone()),
            _ => None,
        });
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let mut chars = input.chars();
    let mut out = String::new();
    for _ in 0..max_chars {
        let Some(ch) = chars.next() else {
            return out;
        };
        out.push(ch);
    }
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}
