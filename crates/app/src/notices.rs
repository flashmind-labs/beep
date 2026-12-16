//! Conversions for forge notices (PRs, Issues, and `NeedsYou` agent approvals),
//! timeline entries, and sidebar project group resolution.

use crate::{
    approvals::PendingQuestion,
    state::{
        ForgeNotice, ForgeNoticeKind, ProjectSummary, SessionRow, TimelineEntry,
        deterministic_color_index,
    },
    status::RowStatus,
    transcript::{format_relative_ms, system_time_ms},
};
use beep_proto::{GitItem, GitItemKind, GitReview};
use std::collections::{HashMap, HashSet};

/// Decoded mesh project group (`group/<id>`) ordered by creation timestamp.
#[derive(Debug, Clone)]
pub(crate) struct DecodedGroup {
    pub(crate) name: String,
    pub(crate) paths: Vec<String>,
    pub(crate) created_ms: u64,
}

/// Resolves a project's sidebar group from replicated `group/<id>` records, matching home-relative
/// checkout folders (such as `~/Projects/work/repo` or `/home/user/work/repo` -> `work`) and falling
/// back to direct project name matches or the org prefix when no custom group applies.
pub(crate) fn resolve_project_group(
    project_name: &str,
    checkout_folders: &[String],
    groups: &[DecodedGroup],
) -> Option<String> {
    let mut best: Option<(&str, usize)> = None;

    for folder in checkout_folders {
        let Some(rel) = normalized_group_path(folder) else {
            continue;
        };
        let rel_lower = rel.to_ascii_lowercase();

        for group in groups {
            for raw_prefix in &group.paths {
                let prefix = raw_prefix.trim().trim_matches('/').to_ascii_lowercase();
                if prefix.is_empty() {
                    continue;
                }
                let hit = rel_lower == prefix
                    || rel_lower
                        .strip_prefix(&prefix)
                        .is_some_and(|rest| rest.starts_with('/'));
                if hit && best.is_none_or(|(_, best_len)| prefix.len() > best_len) {
                    best = Some((group.name.as_str(), prefix.len()));
                }
            }
        }
    }

    if let Some((matched, _)) = best {
        return Some(matched.to_owned());
    }

    let project_lower = project_name.trim().to_ascii_lowercase();
    for group in groups {
        if group
            .paths
            .iter()
            .any(|path| path.trim().eq_ignore_ascii_case(&project_lower))
        {
            return Some(group.name.clone());
        }
    }

    project_name
        .split_once('/')
        .map(|(org, _)| org.trim())
        .filter(|org| !org.is_empty())
        .map(str::to_owned)
}

fn normalized_group_path(path: &str) -> Option<String> {
    let normalized = path.trim().replace('\\', "/");
    let rest = if normalized == "~" {
        ""
    } else if let Some(after) = normalized.strip_prefix("~/") {
        after
    } else {
        let unrooted = if normalized.len() >= 3
            && normalized.as_bytes()[0].is_ascii_alphabetic()
            && &normalized.as_bytes()[1..3] == b":/"
        {
            &normalized[2..]
        } else {
            &normalized
        };
        let after_root = unrooted
            .strip_prefix("/home/")
            .or_else(|| unrooted.strip_prefix("/Users/"))?;
        let (_, tail) = after_root.split_once('/')?;
        tail
    };

    let trimmed = rest.trim_matches('/');
    let stripped = match trimmed.split_once('/') {
        Some((first, after)) if first.eq_ignore_ascii_case("projects") => after,
        None if trimmed.eq_ignore_ascii_case("projects") => "",
        _ => trimmed,
    };
    let clean = stripped.trim_matches('/');
    (!clean.is_empty()).then(|| clean.to_owned())
}

pub(crate) fn color_index_for_project(project_name: &str, projects: &[ProjectSummary]) -> u8 {
    projects
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(project_name))
        .map_or_else(
            || deterministic_color_index(project_name),
            |p| p.color_index,
        )
}

/// Converts open `GitItem` pull requests and issues from `beep_fleet` into `ForgeNotice` items.
pub(crate) fn git_items_to_notices(
    items: &[GitItem],
    projects: &[ProjectSummary],
) -> Vec<ForgeNotice> {
    items
        .iter()
        .map(|item| {
            let is_pr = matches!(item.kind, GitItemKind::PullRequest {});
            let kind = if is_pr {
                ForgeNoticeKind::PullRequest
            } else {
                ForgeNoticeKind::Issue
            };
            let needs_you = item.review_requested
                || item.checks_failing
                || matches!(item.review, GitReview::ChangesRequested {});

            let mut tags = vec![format!("#{}", item.number)];
            if item.draft {
                tags.push("Draft".to_owned());
            }
            if item.review_requested {
                tags.push("Review requested".to_owned());
            } else if matches!(item.review, GitReview::ChangesRequested {}) {
                tags.push("Changes requested".to_owned());
            } else if matches!(item.review, GitReview::Approved {}) {
                tags.push("Approved".to_owned());
            }
            if item.checks_failing {
                tags.push("Checks failing".to_owned());
            }
            if tags.len() == 1 {
                if item.assigned {
                    tags.push("Assigned".to_owned());
                } else if item.authored {
                    tags.push("Authored".to_owned());
                } else {
                    tags.push("Open".to_owned());
                }
            }
            if item.comments > 0 {
                tags.push(format!("{} comments", item.comments));
            }

            let action_label = if item.review_requested {
                "Review PR".to_owned()
            } else if item.checks_failing {
                "Fix checks".to_owned()
            } else if is_pr {
                "Open PR".to_owned()
            } else {
                "Open issue".to_owned()
            };

            let secondary_action = (item.review_requested || item.checks_failing)
                .then(|| "Open in browser".to_owned());

            ForgeNotice {
                id: format!("git:{}:{}#{}", item.host, item.repo, item.number),
                kind,
                title: item.title.clone(),
                project_name: item.repo.clone(),
                project_color_index: color_index_for_project(&item.repo, projects),
                subtitle: tags.join(" · "),
                action_label,
                secondary_action,
                url: (!item.url.trim().is_empty()).then(|| item.url.clone()),
                needs_you,
                machine_id: None,
                session_id: None,
                updated_ms: system_time_ms(item.updated_at),
            }
        })
        .collect()
}

/// Combines forge PR/Issue notices with live `NeedsYou` agent session approvals, ordering
/// `needs_you` items first and then newest activity first.
pub(crate) fn merge_forge_notices(
    git_notices: &[ForgeNotice],
    sessions: &[SessionRow],
    pending_questions: &HashMap<(String, String), PendingQuestion>,
    projects: &[ProjectSummary],
) -> Vec<ForgeNotice> {
    let mut seen_ids = HashSet::new();
    let mut out = Vec::with_capacity(git_notices.len() + 4);

    for row in sessions {
        if row.status != RowStatus::NeedsYou {
            continue;
        }
        let id = format!("approval:{}:{}", row.machine_id, row.id);
        if !seen_ids.insert(id.clone()) {
            continue;
        }

        let question = pending_questions.get(&(row.machine_id.clone(), row.id.clone()));
        let prompt = question
            .map(|q| q.text.as_str())
            .or(row.doing.as_deref())
            .or(row.last_message_preview.as_deref())
            .unwrap_or("Waiting for your input");

        let action_label = question
            .and_then(|q| q.options.first())
            .map(|opt| opt.label.clone())
            .unwrap_or_else(|| "Reply".to_owned());

        let secondary_action = question.and_then(|q| {
            (q.options.len() >= 2)
                .then(|| q.options.last().map(|opt| opt.label.clone()))
                .flatten()
        });

        let project_name = row
            .project_name
            .clone()
            .unwrap_or_else(|| row.machine_name.clone());
        let project_color_index = row.project_name.as_deref().map_or_else(
            || deterministic_color_index(&row.machine_name),
            |name| color_index_for_project(name, projects),
        );

        out.push(ForgeNotice {
            id,
            kind: ForgeNoticeKind::Approval,
            title: row.title.clone(),
            project_name,
            project_color_index,
            subtitle: format!("{} on {} · {prompt}", row.agent, row.machine_name),
            action_label,
            secondary_action,
            url: None,
            needs_you: true,
            machine_id: Some(row.machine_id.clone()),
            session_id: Some(row.id.clone()),
            updated_ms: row.updated_ms,
        });
    }

    for notice in git_notices {
        if seen_ids.insert(notice.id.clone()) {
            out.push(notice.clone());
        }
    }

    out.sort_by(|a, b| {
        b.needs_you
            .cmp(&a.needs_you)
            .then_with(|| b.updated_ms.cmp(&a.updated_ms))
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

/// Builds a chronological activity feed across sessions and forge PRs/Issues.
pub(crate) fn build_timeline(
    sessions: &[SessionRow],
    git_notices: &[ForgeNotice],
    projects: &[ProjectSummary],
    now_ms: i64,
) -> Vec<TimelineEntry> {
    let mut entries = Vec::with_capacity(sessions.len() + git_notices.len());

    for row in sessions {
        let subtitle = if row.status == RowStatus::NeedsYou {
            row.doing
                .clone()
                .or_else(|| row.last_message_preview.clone())
                .unwrap_or_else(|| "Waiting for your input".to_owned())
        } else if row.is_running {
            row.last_command
                .clone()
                .or_else(|| row.doing.clone())
                .unwrap_or_else(|| "Working".to_owned())
        } else {
            row.last_message_preview
                .clone()
                .or_else(|| row.doing.clone())
                .or_else(|| row.branch.as_ref().map(|b| format!("Branch {b}")))
                .unwrap_or_else(|| "Idle".to_owned())
        };

        let project_color_index = row.project_name.as_deref().map_or_else(
            || deterministic_color_index(&row.machine_name),
            |name| color_index_for_project(name, projects),
        );

        entries.push(TimelineEntry {
            id: format!("session:{}:{}", row.machine_id, row.id),
            title: row.title.clone(),
            subtitle,
            project_name: row.project_name.clone(),
            project_color_index,
            agent: Some(row.agent.clone()),
            machine_name: row.machine_name.clone(),
            updated_ms: row.updated_ms,
            updated_label: row.updated_label.clone(),
            machine_id: Some(row.machine_id.clone()),
            session_id: Some(row.id.clone()),
        });
    }

    for notice in git_notices {
        if notice.kind == ForgeNoticeKind::Approval || notice.updated_ms <= 0 {
            continue;
        }
        let source_label = match notice.kind {
            ForgeNoticeKind::PullRequest => "Pull Request",
            ForgeNoticeKind::Issue => "Issue",
            ForgeNoticeKind::Approval => "Review",
        };
        entries.push(TimelineEntry {
            id: format!("forge:{}", notice.id),
            title: notice.title.clone(),
            subtitle: notice.subtitle.clone(),
            project_name: Some(notice.project_name.clone()),
            project_color_index: notice.project_color_index,
            agent: None,
            machine_name: source_label.to_owned(),
            updated_ms: notice.updated_ms,
            updated_label: format_relative_ms(notice.updated_ms, now_ms),
            machine_id: notice.machine_id.clone(),
            session_id: notice.session_id.clone(),
        });
    }

    entries.sort_by(|a, b| {
        b.updated_ms
            .cmp(&a.updated_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    entries
}

#[cfg(test)]
#[path = "tests/notices.rs"]
mod tests;
