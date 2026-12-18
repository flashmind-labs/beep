use crate::{
    state::{FoundFolderAgent, FoundFolderPlace, FoundFolderSummary, ProjectGroupSummary},
    transcript::system_time_ms,
};
use beep_proto::{FoundProject, ProjectGroup, groups::group_paths};

pub(crate) fn group_summary(group: &ProjectGroup) -> ProjectGroupSummary {
    ProjectGroupSummary {
        id: group.id.to_string(),
        name: group.name.clone(),
        projects: Vec::new(),
        folder_hint: group.paths.first().cloned(),
    }
}

/// Uses the most specific checkout path and breaks ties by the mesh's group order.
pub(crate) fn matching_group(
    project_name: &str,
    checkout_folders: &[String],
    groups: &[ProjectGroup],
) -> Option<usize> {
    let folders: Vec<_> = checkout_folders
        .iter()
        .filter_map(|folder| group_paths(std::slice::from_ref(folder)).ok())
        .flatten()
        .map(|folder| folder.to_ascii_lowercase())
        .collect();
    let mut best = None;

    for (index, group) in groups.iter().enumerate() {
        for path in &group.paths {
            let prefix = path.to_ascii_lowercase();
            let matches = folders.iter().any(|folder| {
                *folder == prefix
                    || folder
                        .strip_prefix(&prefix)
                        .is_some_and(|rest| rest.starts_with('/'))
            });
            if matches && best.is_none_or(|(_, length)| prefix.len() > length) {
                best = Some((index, prefix.len()));
            }
        }
    }

    best.map(|(index, _)| index).or_else(|| {
        groups.iter().position(|group| {
            group
                .paths
                .iter()
                .any(|path| path.eq_ignore_ascii_case(project_name))
        })
    })
}

pub(crate) fn found_summary(found: FoundProject) -> FoundFolderSummary {
    FoundFolderSummary {
        name: found.project,
        places: found
            .places
            .into_iter()
            .map(|place| FoundFolderPlace {
                machine_id: place.machine_id,
                machine_name: place.machine_name,
                folder: place.folder,
            })
            .collect(),
        agents: found
            .agents
            .into_iter()
            .map(|agent| FoundFolderAgent {
                agent: agent.agent,
                sessions: agent.sessions,
            })
            .collect(),
        last_activity_ms: system_time_ms(found.last_activity),
    }
}

#[cfg(test)]
#[path = "tests/project_index.rs"]
mod tests;
