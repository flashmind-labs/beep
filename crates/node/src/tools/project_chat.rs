//! Native CLI clients have no managed-session token. A separate owner-only
//! capability exposes just discovery and delivery, never the general MCP server.
use super::Node;
use crate::agents::{Agents, machine_list, native_thread};
use crate::logs::found::folder_place::of_folder;
use crate::tags::ProjectMessage;
use anyhow::{Context, Result, bail, ensure};
use beep_proto::{
    SessionId,
    node::{
        agent::SessionsReply,
        tools::{Reply, Request, Tool},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hello {
    project_chat: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    cwd: String,
    ancestors: Vec<u32>,
    in_reply_to: Option<uuid::Uuid>,
    thread: Option<String>,
    to: Option<String>,
    text: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Task {
    // Optional additions to the JSON payload. Older peers send legacy tags.
    message: Option<ProjectMessage>,
    project: String,
    from: String,
    to: Option<String>,
    text: Option<String>,
}

#[derive(Deserialize)]
struct Link {
    source: String,
    machine: String,
    project: String,
}

struct Peer {
    id: SessionId,
    agent: String,
    pid: Option<u32>,
    managed: bool,
    title: Option<String>,
    state: String,
}

fn root(cwd: &str) -> String {
    of_folder(Path::new(cwd))
        .map(|p| p.main)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cwd.to_owned())
}

async fn peers(agents: &Agents, project: &str) -> Result<Vec<Peer>> {
    let mut rows = Vec::new();
    for session in agents.sessions.peers(None) {
        let info = session.info();
        if root(&info.cwd) == project {
            rows.push(Peer {
                id: session.link_name(),
                agent: info.agent,
                pid: session.root_pid(),
                managed: true,
                title: info.title,
                state: format!("{:?}", info.state.status),
            });
        }
    }
    let lists = futures::future::join_all(
        ["claude", "codex", "agy"].map(|kind| agents.listings.raw_external_of(kind, 256, None)),
    )
    .await;
    for row in lists.into_iter().flatten().flatten() {
        if !row.presence.is_live()
            || row.taken_over.is_some()
            || row.assistant
            || row.id.as_ref().starts_with("subagent:")
        {
            continue;
        }
        let dir = row
            .place
            .map(|p| p.main)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| root(&row.cwd));
        if dir == project && !rows.iter().any(|p| p.id == row.id) {
            rows.push(Peer {
                id: row.id,
                agent: row.agent,
                pid: row.pid,
                managed: false,
                title: row.title,
                state: row.presence.to_string(),
            });
        }
    }
    Ok(rows)
}

async fn handle(agents: &Agents, task: &Task, rows: &[Peer]) -> Result<Value> {
    if let Some(dest) = &task.to {
        let Some(peer) = rows.iter().find(|p| p.id == dest.as_str()) else {
            // The same machine may host multiple linked projects. A missing
            // destination is the only response that permits another lookup.
            return Ok(Value::Null);
        };
        let text = task.text.as_deref().context("Message required")?;
        ensure!(
            !text.trim().is_empty() && text.len() <= 16384,
            "Enter a message up to 16 KiB"
        );
        let prompt = match &task.message {
            Some(message) => message.render(&task.from, text),
            None => crate::tags::from_session(&task.from, "Project agent", text),
        };
        if peer.managed {
            agents
                .family
                .message(&SessionId::from(task.from.as_str()), &peer.id, prompt)
                .await
                .map_err(anyhow::Error::msg)?;
            return Ok(json!({"accepted":true,"route":"Beep"}));
        }
        let owner =
            native_thread::request(&agents.occupancy, &peer.agent, &peer.id, None, None).await?;
        let (route, reply) = match owner {
            SessionsReply::NativeHerdr { terminal, pid } => (
                "Herdr",
                native_thread::terminal_turn(
                    &agents.occupancy,
                    &peer.agent,
                    &peer.id,
                    terminal,
                    pid,
                    &prompt,
                )
                .await?,
            ),
            SessionsReply::NativeThread { available: true } if peer.agent == "codex" => (
                "Codex",
                native_thread::request(&agents.occupancy, "codex", &peer.id, Some(&prompt), None)
                    .await?,
            ),
            _ => {
                bail!("No verified writable owner. Keep the original agent open under hc or Beep.")
            }
        };
        ensure!(
            matches!(reply, SessionsReply::NativeThread { available: true }),
            "Delivery unconfirmed. Check the original chat before retrying."
        );
        return Ok(json!({"accepted":true,"route":route}));
    }
    Ok(Value::Array(rows.iter().map(|p| json!({"id":p.id,"agent":p.agent,"title":p.title,"status":p.state,"managed":p.managed})).collect()))
}

pub(super) async fn answer(agents: &Agents, args: &str) -> Reply {
    let result: Result<Value> = async {
        let task: Task = serde_json::from_str(args)?;
        let rows = peers(agents, &task.project).await?;
        handle(agents, &task, &rows).await
    }
    .await;
    match result {
        Ok(value) => Reply::Done {
            text: value.to_string(),
            failed: false,
        },
        Err(e) => Reply::Done {
            text: e.to_string(),
            failed: true,
        },
    }
}

async fn dispatch(node: &Node, dir: &Path, input: Input) -> Result<Value> {
    let mesh = node.mesh.get().context("Machine is not paired")?;
    let here = machine_list::machine_name(Some(&mesh));
    ensure!(
        Path::new(&input.cwd).is_absolute() && !here.is_empty(),
        "Missing project or machine"
    );
    let project = root(&input.cwd);
    let rows = peers(&node.agents, &project).await?;
    // Choose the nearest unambiguous ancestor, not the first catalog entry.
    // Nested CLIs can still inherit the parent Codex thread environment.
    let sender = input
        .ancestors
        .iter()
        .find_map(|pid| {
            let mut matches = rows.iter().filter(|p| p.pid == Some(*pid));
            let first = matches.next()?;
            Some(if matches.next().is_none() {
                Some(first)
            } else {
                None
            })
        })
        .unwrap_or_else(|| {
            rows.iter()
                .find(|p| p.agent == "codex" && input.thread.as_deref() == Some(p.id.as_ref()))
        });
    let from = format!("{}@{here}", sender.map_or("operator", |p| p.id.as_ref()));
    let project_name = Path::new(&project)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("/");
    let message_id = uuid::Uuid::new_v4();
    let links: Vec<Link> = match tokio::fs::read(dir.join("project-links.json")).await {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => return Err(e.into()),
    };
    let mut targets = vec![(here.clone(), project.clone())];
    for link in links {
        if link.source == project
            && !targets.contains(&(link.machine.clone(), link.project.clone()))
        {
            targets.push((link.machine, link.project));
        }
    }
    let mut contacts = Vec::new();
    let mut errors = Vec::new();
    for (machine, folder) in targets {
        let to = if let Some(dest) = &input.to {
            ensure!(dest != &from, "Cannot message yourself");
            let Some((id, host)) = dest.rsplit_once('@') else {
                bail!("Use the full id returned by list")
            };
            if host != machine {
                continue;
            }
            Some(id.to_owned())
        } else {
            None
        };
        let task = Task {
            message: to.as_ref().map(|_| ProjectMessage {
                message_id,
                in_reply_to: input.in_reply_to,
                project: project_name.to_owned(),
                provider: sender.map(|p| {
                    if p.agent == "agy" {
                        "antigravity".to_owned()
                    } else {
                        p.agent.clone()
                    }
                }),
            }),
            project: folder.clone(),
            from: from.clone(),
            to,
            text: input.text.clone(),
        };
        let result: Result<Value> = async {
            if machine == here {
                if folder == project {
                    return handle(&node.agents, &task, &rows).await;
                }
                return handle(&node.agents, &task, &peers(&node.agents, &folder).await?).await;
            }
            let host = machine_list::find_named(&mesh, &machine).map_err(anyhow::Error::msg)?;
            let request = Request {
                session: SessionId::from(from.as_str()),
                tool: Tool::ProjectChat,
                args: serde_json::to_string(&task)?,
                approved: Default::default(),
            };
            let reply = crate::peer_stream::over_the_mesh(&mesh, host.id, &request).await?;
            match reply {
                Reply::Done {
                    text,
                    failed: false,
                } => Ok(serde_json::from_str(&text)?),
                Reply::Done { text, failed: true } => bail!("{text}"),
                _ => bail!("Machine refused the project request"),
            }
        }
        .await;
        match result {
            Ok(Value::Array(mut list)) => {
                for row in &mut list {
                    let id = format!(
                        "{}@{machine}",
                        row["id"].as_str().context("Missing agent id")?
                    );
                    if id == from {
                        continue;
                    }
                    row["id"] = json!(id);
                    row["project"] = json!(folder);
                    contacts.push(row.take());
                }
            }
            Ok(Value::Null) => continue,
            Ok(mut receipt) => {
                receipt["message_id"] = json!(ProjectMessage::compact_id(message_id));
                receipt["from"] = json!(from);
                receipt["to"] = json!(input.to);
                receipt["in_reply_to"] = json!(input.in_reply_to.map(ProjectMessage::compact_id));
                return Ok(receipt);
            }
            Err(e) if input.to.is_some() => return Err(e),
            Err(e) => errors.push(format!("{machine}: {e}")),
        }
    }
    ensure!(
        input.to.is_none(),
        "Destination is outside the linked projects"
    );
    Ok(json!({"machine":here,"project":project,"from":from,"agents":contacts,"errors":errors}))
}

pub(super) async fn serve(
    node: &Node,
    dir: &Path,
    line: &str,
    reader: impl AsyncBufRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
) -> Result<()> {
    let hello: Hello = serde_json::from_str(line)?;
    let path = dir.join("project-chat.key");
    ensure!(
        tokio::fs::symlink_metadata(&path).await?.is_file(),
        "Invalid project chat key file"
    );
    let file = tokio::fs::File::open(path).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata().await?;
        ensure!(
            meta.uid() == rustix::process::getuid().as_raw() && meta.mode() & 0o077 == 0,
            "Project chat key must be private to the node owner"
        );
    }
    let mut key = String::new();
    file.take(128).read_to_string(&mut key).await?;
    ensure!(
        key.trim().len() >= 32 && key.trim() == hello.project_chat,
        "Invalid project chat capability"
    );
    let mut data = String::new();
    timeout(
        Duration::from_secs(5),
        reader.take(32768).read_line(&mut data),
    )
    .await??;
    ensure!(data.ends_with('\n'), "Incomplete project chat request");
    let input: Input = serde_json::from_str(&data)?;
    let response = match dispatch(node, dir, input).await {
        Ok(value) => value,
        Err(error) => json!({"error":error.to_string()}),
    };
    writer.write_all(format!("{response}\n").as_bytes()).await?;
    Ok(())
}
