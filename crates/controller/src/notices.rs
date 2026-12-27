//! Conversions for forge notices (PRs, Issues, and `NeedsYou` agent approvals),
//! timeline entries, and sidebar project group resolution.

use crate::{
    approvals::PendingQuestion,
    state::{
        ForgeItemState, ForgeNotice, ForgeNoticeKind, ForgeReview, ProjectSummary, SessionRow,
        TimelineEntry, deterministic_color_index,
    },
    status::RowStatus,
    transcript::{format_relative_ms, system_time_ms},
};
use beep_proto::{GitItemKind, GitReview, LabeledGitItems};
use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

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
    items: &LabeledGitItems,
    opened_at: &[Option<SystemTime>],
    projects: &[ProjectSummary],
) -> Vec<ForgeNotice> {
    items
        .found
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let is_pr = matches!(item.kind, GitItemKind::PullRequest {});
            let kind = if is_pr {
                ForgeNoticeKind::PullRequest
            } else {
                ForgeNoticeKind::Issue
            };
            let review = match item.review {
                GitReview::Approved {} => ForgeReview::Approved,
                GitReview::ChangesRequested {} => ForgeReview::ChangesRequested,
                GitReview::None {} => ForgeReview::None,
            };
            // As the desktop's `waitsOnYou`: an assigned issue, a pull request
            // asking for review, or one of yours that needs work.
            let needs_you = if is_pr {
                item.review_requested
                    || (item.authored
                        && (review == ForgeReview::ChangesRequested || item.checks_failing))
            } else {
                item.assigned
            };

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
                item_number: Some(item.number),
                labels: items.labels.get(index).cloned().unwrap_or_default(),
                item: ForgeItemState {
                    opened_ms: opened_at
                        .get(index)
                        .copied()
                        .flatten()
                        .map_or(0, system_time_ms),
                    authored: item.authored,
                    assigned: item.assigned,
                    review_requested: item.review_requested,
                    draft: item.draft,
                    review,
                    checks_failing: item.checks_failing,
                },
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
            item_number: None,
            labels: Vec::new(),
            item: ForgeItemState::default(),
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
