//! The tools of each machine that have a newer release: what its node pushed, and its coding
//! agents behind their newest npm release.

use super::Fleet;
use crate::disk::lock;
use beep_proto::{
    Machine, ToolUpdate,
    node::harness::{harness, is_newer, parse_version},
};
use futures::{StreamExt, stream};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// How long the newest coding agent releases found are kept.
const RELEASES_FOR: Duration = Duration::from_secs(55 * 60);
/// How long one npm registry lookup may take.
const NPM_TIMEOUT: Duration = Duration::from_secs(15);

/// The newest npm release of each package, `None` for one the lookup missed.
type Releases = HashMap<&'static str, Option<String>>;

/// The newest npm release of each coding agent package, `None` for one the lookup missed, and
/// when they were looked up.
static AGENT_RELEASES: Mutex<Option<(Instant, Releases)>> = Mutex::new(None);

/// The updates found by each connected node, and its coding agents behind
/// their newest release.
pub async fn all(fleet: &Arc<Fleet>) -> Vec<ToolUpdate> {
    let machines: Vec<Machine> = fleet
        .status()
        .machines()
        .into_iter()
        .filter(|machine| machine.online)
        .collect();
    let (tools, coders) = tokio::join!(
        node_updates(fleet, machines.clone()),
        agent_updates(&machines)
    );

    let mut updates: Vec<_> = tools.into_iter().chain(coders).collect();
    updates.sort_by(|a, b| (&a.machine_id, &a.tool).cmp(&(&b.machine_id, &b.tool)));
    updates
}

/// The `gh`, `teacli` and `flsh` updates each node found.
async fn node_updates(fleet: &Arc<Fleet>, machines: Vec<Machine>) -> Vec<ToolUpdate> {
    stream::iter(machines)
        .map(|machine| async move {
            let id = fleet.member(&machine.id)?;

            // A node with no list yet has its first on its way.
            let found = fleet.projections().tool_pushes.get(id)?;

            Some::<Vec<ToolUpdate>>(
                found
                    .into_iter()
                    .map(|update| ToolUpdate {
                        machine_id: machine.id.clone(),
                        tool: update.tool.to_string(),
                        version: update.version,
                        latest: update.latest,
                    })
                    .collect(),
            )
        })
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .flatten()
        .flatten()
        .collect()
}

/// A coding agent a machine reported, with its npm package.
struct Coder<'a> {
    machine: &'a Machine,
    agent: &'a str,
    package: &'static str,
    version: String,
}

/// The coding agents on `machines` behind their newest npm release, from
/// the versions each machine reported.
async fn agent_updates(machines: &[Machine]) -> Vec<ToolUpdate> {
    let coders: Vec<Coder<'_>> = machines
        .iter()
        .flat_map(|machine| {
            let tools = machine.env.iter().flat_map(|env| &env.tools);
            tools.filter_map(move |tool| {
                Some(Coder {
                    machine,
                    agent: &tool.name,
                    package: harness(&tool.name)?.npm?,
                    version: parse_version(tool.version.as_deref()?)?,
                })
            })
        })
        .collect();
    let packages: BTreeSet<&'static str> = coders.iter().map(|coder| coder.package).collect();
    let releases = agent_releases(&packages).await;

    coders
        .into_iter()
        .filter_map(|coder| {
            let latest = releases.get(coder.package)?.as_ref()?;
            is_newer(latest, &coder.version).then(|| ToolUpdate {
                machine_id: coder.machine.id.clone(),
                tool: coder.agent.to_owned(),
                version: coder.version,
                latest: latest.clone(),
            })
        })
        .collect()
}

/// The newest release of each of `packages`, looked up again when the last look is old. A
/// package the look missed stays missed until then.
async fn agent_releases(packages: &BTreeSet<&'static str>) -> Releases {
    {
        let found = lock(&AGENT_RELEASES);

        if let Some((at, releases)) = found.as_ref()
            && at.elapsed() < RELEASES_FOR
            && packages
                .iter()
                .all(|package| releases.contains_key(package))
        {
            return releases.clone();
        }
    }

    let Ok(http) = beep_proto::https::client().timeout(NPM_TIMEOUT).build() else {
        return HashMap::new();
    };
    let looked = futures::future::join_all(packages.iter().map(|&package| {
        let http = http.clone();
        async move {
            let url = format!(
                "https://registry.npmjs.org/{}/latest",
                package.replace('/', "%2F")
            );
            let latest = async {
                let response = http.get(url).send().await.ok()?.error_for_status().ok()?;
                let metadata: serde_json::Value =
                    serde_json::from_str(&response.text().await.ok()?).ok()?;
                parse_version(metadata.get("version")?.as_str()?)
            };
            (package, latest.await)
        }
    }))
    .await;

    let mut found = lock(&AGENT_RELEASES);
    let (at, releases) = found.get_or_insert_with(|| (Instant::now(), HashMap::new()));
    *at = Instant::now();

    for (package, latest) in looked {
        // A miss does not replace a release found before.
        match latest {
            Some(latest) => {
                releases.insert(package, Some(latest));
            }
            None => {
                releases.entry(package).or_insert(None);
            }
        }
    }

    releases.clone()
}

#[cfg(test)]
#[path = "../tests/fleet_tool_updates.rs"]
mod tests;
