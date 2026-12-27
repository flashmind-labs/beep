//! Project preferences kept in `sync/<name>`: separately synced ignored
//! directories and the project's sync rules.

use super::*;
use beep_proto::node::sync::IgnoredSync;

/// The longest sync rules text a project keeps.
const MAX_RULES: usize = 16 * 1024;

impl Desk {
    pub async fn project_ignored_sync(
        &self,
        project: &str,
        settings: Option<IgnoredSync>,
    ) -> Result<IgnoredSync> {
        let Some(settings) = settings else {
            // A read needs no lock: it never writes back what it read.
            return Ok(self.sync_spec(project)?.ignored);
        };
        let settings = settings.normalized().map_err(FleetError::refused)?;
        let _write = WRITES.lock().await;
        self.change_project_sync(project, |spec| spec.ignored = settings.clone())
            .await?;

        Ok(settings)
    }

    /// The project's sync rules, in `.gitignore` syntax, which every machine
    /// applies after its `.beepignore`. `rules` replaces them.
    pub async fn project_sync_rules(&self, project: &str, rules: Option<String>) -> Result<String> {
        let Some(rules) = rules else {
            return Ok(self.sync_spec(project)?.rules);
        };
        let rules = rules.replace("\r\n", "\n").trim().to_owned();
        if rules.len() > MAX_RULES {
            return Err(FleetError::refused("Keep the sync rules under 16 KB."));
        }

        let _write = WRITES.lock().await;
        self.change_project_sync(project, |spec| spec.rules.clone_from(&rules))
            .await?;

        Ok(rules)
    }

    /// Changes the project's `sync/<name>` record, making one where there is none. The caller
    /// holds `WRITES`.
    async fn change_project_sync(
        &self,
        project: &str,
        change: impl Fn(&mut SyncSpec),
    ) -> Result<()> {
        let stored = find_project(&self.mesh, project).ok_or(FleetError::NotFound)?;

        change_sync(&self.mesh, &stored.name, |held| {
            let mut spec = match held {
                HeldSync::Spec(spec) => spec,
                _ => self.sync_spec(project)?,
            };
            change(&mut spec);

            Ok(SyncChange::Write(spec))
        })
        .await?;

        Ok(())
    }

    /// The project's `sync/<name>` record, or a new one for its machines.
    fn sync_spec(&self, project: &str) -> Result<SyncSpec> {
        let stored = find_project(&self.mesh, project).ok_or(FleetError::NotFound)?;
        let key = Key::Sync(stored.name.clone());

        Ok(
            read::<SyncSpec>(&self.mesh, &key).unwrap_or_else(|| SyncSpec {
                folders: stored
                    .places
                    .iter()
                    .filter(|(id, _)| self.mesh.is_member(**id))
                    .map(|(id, place)| (*id, place.folder.clone()))
                    .collect(),
                ..SyncSpec::default()
            }),
        )
    }
}

#[cfg(test)]
#[path = "../tests/sync_ignored.rs"]
mod tests;
