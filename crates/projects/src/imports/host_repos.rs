//! The user's repositories on their git hosts, read from every saved GitHub account (or `gh` when
//! none are saved) and `teacli` on their machines, for cloning from the Add a project sheet.

use super::hosts::{GITHUB_API, Hosts, forgejo_of};
use crate::{
    Shell,
    credentials::Opened,
    git_items::{github::HOST as GITHUB, host::Page},
    issues::{read_first, run_rendered},
    model::ForgejoUrl,
    quote,
};
use anyhow::{Result, anyhow};
use beep_proto::{GitHostKind, HostRepo, HostRepos, Service};
use chrono::DateTime;
use futures::future::join_all;
use reqwest::{Client, Url};
use secrecy::ExposeSecret;
use serde::Deserialize;
use serde_json::Value;
use std::{cmp::Reverse, collections::HashSet, sync::Arc, time::SystemTime};

/// The GitHub API path for the authenticated user's repositories and their organizations', newest
/// first.
const GH_REPOS_QUERY: &str =
    "user/repos?affiliation=owner,collaborator,organization_member&sort=updated&per_page=100";
/// The user's GitHub repositories and their organizations', one `name<TAB>updated` line each,
/// archived ones left out. Single quotes only: on Windows it runs in Git's sh all the same.
const GH_REPOS: &str = "gh api --paginate \
     'user/repos?affiliation=owner,collaborator,organization_member&sort=updated&per_page=100' \
     --jq '.[] | select(.archived | not) | [.full_name, .updated_at] | @tsv'";
/// The most GitHub repositories listed per account, newest first.
const GH_MOST: usize = 200;
/// The most GitHub pages read per account when archived entries sit ahead of active ones.
const GH_MAX_PAGES: usize = 20;

/// Where [`read_hosts`] reads repositories: saved tokens via HTTP, and machine CLIs.
pub struct HostSources<'a> {
    pub hosts: &'a dyn Hosts,
    pub credentials: &'a [Opened],
    /// Overrides `https://api.github.com` in tests.
    pub github_api: Option<&'a str>,
    pub gh: &'a [Arc<dyn Shell>],
    pub tea: &'a [Arc<dyn Shell>],
}

/// Whether `credentials` holds any usable GitHub token.
pub fn has_github_tokens(credentials: &[Opened]) -> bool {
    credentials.iter().any(is_usable_github)
}

fn is_usable_github(opened: &Opened) -> bool {
    matches!(opened.service, Service::GitHub) && !opened.secret.expose_secret().is_empty()
}

/// Reads GitHub (every saved GitHub account via HTTP, or `gh` on machines when none are saved) and
/// every Forgejo server in `sources.credentials`, all at once.
pub async fn read_hosts(sources: HostSources<'_>) -> Vec<HostRepos> {
    let mut github_accounts: Vec<&Opened> = sources
        .credentials
        .iter()
        .filter(|opened| is_usable_github(opened))
        .collect();
    github_accounts
        .sort_by_key(|opened| !opened.github.as_ref().is_some_and(|login| login.default));
    let servers = forgejo_of(sources.credentials);

    let github = async {
        let read = if !github_accounts.is_empty() {
            read_github_accounts(sources.hosts, &github_accounts, sources.github_api).await
        } else if !sources.gh.is_empty() {
            let runs: Vec<Run> = sources
                .gh
                .iter()
                .map(|shell| Run {
                    shell: shell.clone(),
                    command: GH_REPOS.to_owned(),
                })
                .collect();
            read_any(&runs, parse_gh).await
        } else {
            return None;
        };

        Some(listed(
            GITHUB.to_owned(),
            GitHostKind::GitHub {},
            "https://github.com",
            read,
        ))
    };
    let forgejo = async {
        if servers.is_empty() {
            return Vec::new();
        }

        // teacli takes a server by the name its config gives it, so each machine's config is
        // read once, for every server.
        let configs = join_all(sources.tea.iter().map(|shell| tea_servers(shell.as_ref()))).await;
        let machines: Vec<TeaMachine> = sources
            .tea
            .iter()
            .zip(configs)
            .map(|(shell, servers)| TeaMachine {
                shell: shell.clone(),
                servers,
            })
            .collect();
        join_all(servers.iter().map(|server| {
            let machines = &machines;
            async move {
                let read = read_forgejo(machines, server).await;
                listed(
                    server.host(),
                    GitHostKind::Forgejo {},
                    server.as_ref(),
                    read,
                )
            }
        }))
        .await
    };
    let (github, forgejo) = tokio::join!(github, forgejo);
    github.into_iter().chain(forgejo).collect()
}

#[derive(Debug, Deserialize)]
struct GitHubRepo {
    full_name: String,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    updated_at: Option<String>,
}

/// Reads every saved GitHub account in parallel, merging and deduplicating newest first. A failing
/// account is logged and ignored while another answers; when none do, their errors are joined.
async fn read_github_accounts(
    hosts: &dyn Hosts,
    accounts: &[&Opened],
    github_api: Option<&str>,
) -> Result<Vec<Listed>> {
    let client = hosts.client()?;
    let base = github_api.unwrap_or(GITHUB_API).trim_end_matches('/');
    let answers = join_all(
        accounts
            .iter()
            .map(|opened| read_github_account(hosts, &client, base, opened)),
    )
    .await;
    let mut repos = Vec::new();
    let mut errors = Vec::new();

    for answer in answers {
        match answer {
            Ok(found) => repos.extend(found),
            Err(e) => {
                log::info!("projects: GitHub repositories not read for one account: {e:#}");
                let message = format!("{e:#}");
                if !errors.contains(&message) {
                    errors.push(message);
                }
            }
        }
    }

    if repos.is_empty() && !errors.is_empty() {
        return Err(anyhow!("{}", errors.join("; ")));
    }

    Ok(repos)
}

/// Reads up to [`GH_MOST`] non-archived repositories for one GitHub token.
async fn read_github_account(
    hosts: &dyn Hosts,
    client: &Client,
    base: &str,
    opened: &Opened,
) -> Result<Vec<Listed>> {
    let caller = hosts.caller(client, GITHUB, &opened.secret);
    let first = format!("{base}/{GH_REPOS_QUERY}");
    let origin = Url::parse(&first).ok().map(|url| url.origin());
    let mut repos = Vec::new();
    let mut url = Some(first);

    for _ in 0..GH_MAX_PAGES {
        let Some(at) = url.take() else {
            break;
        };
        let page: Page<Vec<GitHubRepo>> = caller.get_page(&at).await?;

        for repo in page.items {
            if repo.archived
                || repo.full_name.is_empty()
                || opened
                    .github
                    .as_ref()
                    .is_some_and(|login| !login.allows_repo(&repo.full_name))
            {
                continue;
            }
            let Some(updated_at) = repo
                .updated_at
                .as_deref()
                .and_then(|at| DateTime::parse_from_rfc3339(at.trim()).ok())
                .map(SystemTime::from)
            else {
                continue;
            };
            repos.push(Listed {
                name: repo.full_name,
                updated_at,
            });
            if repos.len() >= GH_MOST {
                return Ok(repos);
            }
        }

        url = page.next.filter(|next| {
            let next = Url::parse(next).ok().map(|url| url.origin());
            next.is_some() && next == origin
        });
    }

    Ok(repos)
}

/// Prints the servers teacli is set up for, as `[{"name", "url", ...}]`.
const TEA_SERVERS: &str = "teacli auth config list --format json";

/// A machine with teacli and the servers its config names.
struct TeaMachine {
    shell: Arc<dyn Shell>,
    servers: Vec<TeaServer>,
}

/// One server in a teacli config.
#[derive(Debug, Deserialize)]
struct TeaServer {
    name: String,
    url: String,
}

impl TeaServer {
    /// Whether this is `server`, by URL, with case and a trailing slash ignored.
    fn is(&self, server: &ForgejoUrl) -> bool {
        match self.url.parse::<ForgejoUrl>() {
            Ok(url) => url.as_ref() == server.as_ref(),
            Err(_) => self.url.trim().trim_end_matches('/') == server.as_ref(),
        }
    }
}

/// The servers `shell`'s teacli is set up for; none when it cannot say, which leaves the
/// machine out of every Forgejo list.
async fn tea_servers(shell: &dyn Shell) -> Vec<TeaServer> {
    let read = async {
        let out = run_rendered(shell, TEA_SERVERS).await?;
        Ok::<_, anyhow::Error>(serde_json::from_str(&out)?)
    };
    read.await.unwrap_or_else(|e| {
        log::info!("projects: teacli's servers not read on one machine: {e:#}");
        Vec::new()
    })
}

/// `server`'s repositories, read on the machines whose teacli has it, in turn.
async fn read_forgejo(machines: &[TeaMachine], server: &ForgejoUrl) -> Result<Vec<Listed>> {
    if machines.is_empty() {
        return Err(anyhow!("No online machine has teacli."));
    }

    let runs: Vec<Run> = machines
        .iter()
        .filter_map(|machine| {
            let named = machine.servers.iter().find(|known| known.is(server))?;
            Some(Run {
                shell: machine.shell.clone(),
                command: tea_list(&named.name),
            })
        })
        .collect();
    if runs.is_empty() {
        return Err(anyhow!(
            "No machine's teacli is signed in to {}.",
            server.host()
        ));
    }

    read_any(&runs, parse_teacli).await
}

/// Lists the repositories of the server teacli calls `name`. Whole repositories are long: it
/// keeps each one's top-level name, update and archived flag, so a long list fits the shell's
/// output.
fn tea_list(name: &str) -> String {
    format!(
        "out=$(teacli repo list --host {} --format json --all 2>&1) || {{ printf '%s\\n' \"$out\"; exit 1; }}; \
         printf '%s\\n' \"$out\" | grep -E {} || true",
        quote(name),
        quote(r#"^    "(full_name|updated_at|archived)":"#),
    )
}

/// A command and the machine to run it on.
struct Run {
    shell: Arc<dyn Shell>,
    command: String,
}

/// Runs each command in turn until one answers, so one broken CLI does not hide the list; when
/// none does, every error, in order.
async fn read_any(runs: &[Run], parse: fn(&str) -> Result<Vec<Listed>>) -> Result<Vec<Listed>> {
    match read_first(
        runs,
        |run| run_rendered(run.shell.as_ref(), &run.command),
        parse,
    )
    .await
    {
        Ok((_, repos)) => Ok(repos),
        Err(mut errors) => Err(match errors.len() {
            0 => anyhow!("no machine to read it on"),
            1 => errors.remove(0),
            _ => anyhow!(
                "{}",
                errors
                    .iter()
                    .map(|error| format!("{error:#}"))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        }),
    }
}

/// One host's answer, newest first and deduplicated, with web pages under `base`.
fn listed(host: String, kind: GitHostKind, base: &str, read: Result<Vec<Listed>>) -> HostRepos {
    match read {
        Ok(mut repos) => {
            repos.sort_by(|a, b| {
                b.updated_at.cmp(&a.updated_at).then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
            });
            let mut seen = HashSet::new();
            repos.retain(|repo| seen.insert(repo.name.to_ascii_lowercase()));
            HostRepos {
                host,
                kind,
                repos: repos
                    .into_iter()
                    .map(|repo| HostRepo {
                        url: format!("{base}/{}", repo.name),
                        name: repo.name,
                        updated_at: repo.updated_at,
                    })
                    .collect(),
                error: None,
            }
        }
        Err(e) => HostRepos {
            host,
            kind,
            repos: Vec::new(),
            error: Some(format!("{e:#}")),
        },
    }
}

/// A repository as a CLI listed it, archived ones already left out.
#[derive(Debug, PartialEq)]
struct Listed {
    name: String,
    updated_at: SystemTime,
}

/// What [`GH_REPOS`] prints, the newest [`GH_MOST`].
fn parse_gh(out: &str) -> Result<Vec<Listed>> {
    let mut repos = out
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let (name, at) = line
                .split_once('\t')
                .ok_or_else(|| anyhow!("gh printed {line:?}"))?;
            Ok(Listed {
                name: name.to_owned(),
                updated_at: DateTime::parse_from_rfc3339(at.trim())?.into(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    repos.sort_by_key(|repo| Reverse(repo.updated_at));
    repos.truncate(GH_MOST);
    Ok(repos)
}

/// The `"full_name"`, `"archived"` and `"updated_at"` lines `teacli repo list --format json` printed
/// for each repository, in that order; a repository missing one is left out.
fn parse_teacli(out: &str) -> Result<Vec<Listed>> {
    struct Partial {
        name: String,
        archived: bool,
        updated_at: Option<SystemTime>,
    }
    let mut all: Vec<Partial> = Vec::new();

    for line in out.lines() {
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        let value: Value = serde_json::from_str(value.trim().trim_end_matches(','))?;

        match (key.trim_matches('"'), all.last_mut()) {
            ("full_name", _) => all.push(Partial {
                name: value.as_str().unwrap_or_default().to_owned(),
                archived: false,
                updated_at: None,
            }),
            ("archived", Some(repo)) => repo.archived = value.as_bool().unwrap_or_default(),
            ("updated_at", Some(repo)) => {
                repo.updated_at = value
                    .as_str()
                    .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                    .map(SystemTime::from);
            }
            _ => {}
        }
    }

    Ok(all
        .into_iter()
        .filter(|repo| !repo.archived && !repo.name.is_empty())
        .filter_map(|repo| {
            Some(Listed {
                updated_at: repo.updated_at?,
                name: repo.name,
            })
        })
        .collect())
}
