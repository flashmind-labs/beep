//! The `agents/1` requests: one answer each, or a stream the caller follows.

use super::{
    Agents, AlertHub,
    limits::{MAX_IMAGE, PLAN_EVERY, PLAN_REFRESH_GAP},
    media_file, reach,
    transcripts::Transcripts,
    transcripts::ending_at,
    uploads, work_folder, worktrees,
};
use super::{follow::sources::EventBridge, search::Opener, usage::Usage};
use crate::{custom_agents, files::transfer::Transfers};
use anyhow::{Context, Result};
use beep_mesh::machine::thumb::{Picture, thumb_of};
use beep_proto::SessionId;
use beep_proto::media_mime;
use beep_proto::node::usage::SpendCursor;
use beep_proto::node::{
    LinkRx, LinkTx,
    agent::{self, Detail, DiffAsk, SessionInfo, SessionsReply, SessionsRequest, TimelineTurn},
};
use beep_proto::watched;
use iroh::{EndpointAddr, EndpointId};
use iroh_blobs::Hash;
use std::{fmt::Display, fs, io::ErrorKind, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    task::spawn_blocking,
    time::{Instant, sleep, timeout},
};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

/// How long a worktree list may take, the path check and git together.
const WORKTREES_WAIT: Duration = Duration::from_secs(8);

/// Read-only session pages for coding agents on other mesh machines.
pub(crate) const TRANSCRIPT_PROTOCOL: &str = "agent-transcripts/1";

/// This endpoint deliberately accepts only transcript reads, never agent controls.
pub(crate) async fn serve_transcripts(
    mut tx: LinkTx,
    mut rx: LinkRx,
    agents: Arc<Agents>,
) -> Result<()> {
    let reply = match rx.recv::<SessionsRequest>().await? {
        Some(SessionsRequest::Transcript {
            session,
            last,
            before,
            ..
        }) if !session.as_ref().trim().is_empty()
            && session.as_ref().len() <= 512
            && (1..=50).contains(&last) =>
        {
            let detail = Detail::Full;
            // No search for a call here: these reads stay bounded.
            transcript_reply(
                &agents.transcripts,
                &session,
                last,
                false,
                before,
                detail,
                0,
            )
            .await
        }
        _ => SessionsReply::Error {
            message: "Only bounded transcript reads are accepted.".into(),
        },
    };
    tx.send(&reply).await
}

/// Reads folders, files and changes for a companion: never a write or an agent control.
pub(crate) async fn serve_work(mut tx: LinkTx, mut rx: LinkRx, agents: Arc<Agents>) -> Result<()> {
    let reply = match rx.recv::<SessionsRequest>().await? {
        Some(SessionsRequest::Folder {
            root,
            path,
            ignored,
            depth,
        }) => folder_reply(&agents, &root, path, ignored, depth).await,
        Some(SessionsRequest::ReadFile {
            root,
            path,
            offset,
            len,
        }) => read_reply(&agents, &root, path, offset, len).await,
        Some(SessionsRequest::Diff { ask }) => diff_reply(&agents, ask).await,
        _ => failed("Only folder, file and diff reads are accepted."),
    };
    tx.send(&reply).await
}

/// The answer to a transcript read: the last `last` entries of a session
/// this node runs, or else of a Claude Code session started outside Beep,
/// read from its file.
pub(crate) async fn transcript_reply(
    transcripts: &Transcripts,
    session: &SessionId,
    last: u32,
    thoughts: bool,
    before: Option<u64>,
    detail: Detail,
    call: u32,
) -> SessionsReply {
    let mut read = transcripts.read_transcript(session, last, before).await;
    // A page found by its call is numbered to end where it was asked to.
    let mut moved = false;

    // Only a call read whole is looked for: a reader of less checks what it
    // got, and reads its page anew when rows moved.
    if call != 0
        && detail == Detail::Full
        && let Ok(Some(page)) = &read
        && let Some(found) = transcripts.page_of_call(session, page, call, before).await
    {
        read = Ok(Some(found));
        moved = true;
    }

    match read {
        Ok(Some(page)) => {
            let earlier = match moved {
                true => ending_at(before, page.earlier, page.entries.len()),
                false => page.earlier,
            };

            SessionsReply::Transcript {
                // Below `Full` every position is answered for, thoughts too.
                entries: if detail == Detail::Full {
                    shown_entries(page.entries, thoughts)
                } else {
                    transcripts
                        .projected(session, page.entries, page.earlier, detail)
                        .await
                },
                earlier: u32::try_from(earlier).unwrap_or(u32::MAX),
                at_start: page.at_start,
            }
        }
        Ok(None) => SessionsReply::Error {
            message: format!("there is no session {session}"),
        },
        Err(e) => SessionsReply::Error {
            message: format!("could not read session {session}: {e:#}"),
        },
    }
}

/// The entries a transcript read answers with: the agent's thoughts only
/// when the caller asked for them, as one that did not would show them as
/// unknown entries.
fn shown_entries(mut entries: Vec<agent::Entry>, thoughts: bool) -> Vec<agent::Entry> {
    if !thoughts {
        entries.retain(|entry| entry.kind != agent::EntryKind::Thought);
    }
    entries
}

/// How long an `agents/1` answer may take before the node logs it as slow.
const SLOW_ANSWER: Duration = Duration::from_secs(20);

/// Logs it when the answer to `request` from `caller` takes over
/// `SLOW_ANSWER`, unless dropped first. A request that streams is not
/// watched (#428).
fn watch_slow(request: &SessionsRequest, caller: EndpointId) -> Option<AbortOnDropHandle<()>> {
    let limit = match request {
        SessionsRequest::List {}
        | SessionsRequest::ListAll {}
        | SessionsRequest::Transcript { .. } => Duration::from_secs(2),
        _ => SLOW_ANSWER,
    };
    let what = match request {
        SessionsRequest::Watch { .. }
        | SessionsRequest::FollowPresence {}
        | SessionsRequest::FollowAlerts {}
        | SessionsRequest::FollowRuns {}
        | SessionsRequest::FollowIndex { .. }
        | SessionsRequest::FollowUsage { .. } => return None,
        // Neither carries its images or bytes into the log.
        SessionsRequest::Steer { session, .. } => format!("Steer for session {session}"),
        SessionsRequest::WriteFile { path, .. } | SessionsRequest::UploadFile { path, .. } => {
            format!("WriteFile {path}")
        }
        // The file takes as long as its device's link does.
        SessionsRequest::FetchUpload { .. } => return None,
        // It waits on the machine of the session.
        SessionsRequest::AdoptSession { .. } => return None,
        SessionsRequest::LspDefinition {
            path, line, column, ..
        } => format!("LspDefinition {path}:{line}:{column}"),
        other => format!("{other:?}").chars().take(300).collect(),
    };
    Some(warn_if_slow_after(
        format!("agents/1 {what} from {}", caller.fmt_short()),
        limit,
    ))
}

/// Logs `what` as unanswered once `SLOW_ANSWER` passes, unless dropped first.
pub(super) fn warn_if_slow(what: String) -> AbortOnDropHandle<()> {
    warn_if_slow_after(what, SLOW_ANSWER)
}

fn warn_if_slow_after(what: String, limit: Duration) -> AbortOnDropHandle<()> {
    AbortOnDropHandle::new(tokio::spawn(async move {
        tokio::time::sleep(limit).await;
        log::warn!("no answer after {} s to {what}", limit.as_secs());
    }))
}

/// Serves one `agents/1` request.
/// `caller` is the key of whoever opened the stream. `Share` needs the
/// node's `transfers`.
pub async fn serve_sessions(
    mut tx: LinkTx,
    mut rx: LinkRx,
    agents: Arc<Agents>,
    caller: EndpointId,
    transfers: Option<Transfers>,
) -> Result<()> {
    let Some(request) = rx.recv::<SessionsRequest>().await? else {
        return Ok(());
    };
    let mut trace = beep_proto::logging::RequestTrace::new(<&'static str>::from(&request));
    trace.phase("handling");
    let operation = match &request {
        SessionsRequest::List {} | SessionsRequest::ListAll {} => Some("list"),
        SessionsRequest::Transcript { .. } => Some("transcript"),
        _ => None,
    };
    let started = std::time::Instant::now();
    let _slow = watch_slow(&request, caller);
    let mut reply = match request {
        SessionsRequest::List {} => SessionsReply::Sessions {
            sessions: agents.listings.listed_with_places(false).await,
        },
        SessionsRequest::ListAll {} => SessionsReply::Sessions {
            sessions: agents.listings.listed_with_places(true).await,
        },
        SessionsRequest::Transcript {
            session,
            last,
            thoughts,
            before,
            detail,
            call,
        } => {
            transcript_reply(
                &agents.transcripts,
                &session,
                last,
                thoughts,
                before,
                detail,
                call,
            )
            .await
        }
        SessionsRequest::External {
            agent,
            limit,
            session,
        } => agents
            .listings
            .external_of(&agent, limit, session)
            .await
            .map_or_else(failed, |sessions| SessionsReply::External { sessions }),
        SessionsRequest::ExternalNamed { sessions } => SessionsReply::External {
            sessions: agents.listings.external_named(sessions).await,
        },
        SessionsRequest::Folders { limit } => agents
            .listings
            .found_folders(limit)
            .await
            .map_or_else(failed, |folders| SessionsReply::Folders { folders }),
        SessionsRequest::InFolders { folders, limit } => agents
            .listings
            .sessions_in(folders, limit)
            .await
            .map_or_else(failed, |sessions| SessionsReply::External { sessions }),
        SessionsRequest::NativeHistory { before } => agents
            .listings
            .sessions_page(None, 128, before)
            .await
            .map_or_else(failed, |page| SessionsReply::SessionPage { page }),
        SessionsRequest::InFoldersPage {
            folders,
            limit,
            before,
        } => agents
            .listings
            .sessions_page(Some(folders), limit, before)
            .await
            .map_or_else(failed, |page| SessionsReply::SessionPage { page }),
        SessionsRequest::Live { session } => live_reply(&agents, &session, None).await,
        SessionsRequest::Steer { session, steer } => {
            live_reply(&agents, &session, Some(steer)).await
        }
        SessionsRequest::Watch { .. } => failed("session watch is no longer served"),
        SessionsRequest::FollowImages {} => failed("this node does not send pictures"),
        SessionsRequest::FollowPresence {} => {
            return trace
                .stream(super::presence_stream::follow(tx, rx, &agents))
                .await;
        }
        SessionsRequest::FollowAlerts {} => {
            return trace
                .stream(send_alerts(tx, rx, &agents.alerts, caller, |alert| {
                    SessionsReply::Alert { alert }
                }))
                .await;
        }
        SessionsRequest::FollowRuns {} => {
            return trace
                .stream(send_alerts(tx, rx, &agents.ci.runs, caller, |news| {
                    SessionsReply::Run { news }
                }))
                .await;
        }
        SessionsRequest::FollowUsage { history, after } => {
            return trace
                .stream(send_usage(
                    tx,
                    rx,
                    &agents.usage,
                    &agents.bridge,
                    history,
                    after,
                    caller,
                ))
                .await;
        }
        SessionsRequest::FollowIndex { epoch, after } => {
            return trace
                .stream(send_index(tx, rx, &agents.search, &epoch, after))
                .await;
        }
        SessionsRequest::Search {
            query,
            sessions,
            folders,
        } => match agents.search.get() {
            Some(index) => index
                .find_in(query, sessions, folders)
                .await
                .map_or_else(failed, |hits| SessionsReply::SearchHits { hits }),
            None => failed("this node's search index is not open yet"),
        },
        SessionsRequest::Image { session, key } => image_reply(&agents, &session, &key).await,
        SessionsRequest::Thumb { session, key } => match image_reply(&agents, &session, &key).await
        {
            SessionsReply::Image { mime, data } => {
                let small = thumb_of(Picture { mime, data }).await;
                SessionsReply::Image {
                    mime: small.mime,
                    data: small.data,
                }
            }
            other => other,
        },
        SessionsRequest::File { path, offset } => {
            match agents.reach.reachable(&path, reach::Access::Read).await {
                Ok(real) => {
                    let read = spawn_blocking(move || {
                        let real = real.to_str().context("the file's path is not UTF-8")?;
                        media_file::read_chunk(real, offset, None)
                    })
                    .await;

                    match read {
                        Ok(Ok(Some(chunk))) => file_reply(chunk),
                        Ok(Ok(None)) => SessionsReply::NoFile {},
                        Ok(Err(e)) => failed(e),
                        Err(e) => SessionsReply::Error {
                            message: format!("the file read stopped: {e}"),
                        },
                    }
                }
                Err(e) => failed(e),
            }
        }
        SessionsRequest::Share { path } => share_reply(&agents, transfers, caller, &path).await,
        SessionsRequest::Folder {
            root,
            path,
            ignored,
            depth,
        } => folder_reply(&agents, &root, path, ignored, depth).await,
        SessionsRequest::ReadFile {
            root,
            path,
            offset,
            len,
        } => read_reply(&agents, &root, path, offset, len).await,
        SessionsRequest::WriteFile {
            root,
            path,
            offset,
            size,
            data,
        } => {
            work_request(&agents, &root, reach::Access::Write, move |real| {
                let root = work_folder::WorkRoot::at(&real)?;
                let path = work_folder::write(&root, &path, offset, size, &data)?;
                Ok(SessionsReply::Written { path })
            })
            .await
        }
        SessionsRequest::UploadFile {
            root,
            agent,
            session,
            path,
            offset,
            size,
            data,
        } => {
            let running = agents.sessions.get(&session);
            let draft = root.is_empty() && super::uploads::is_draft(&agent, &session);
            let write = move || {
                let path = super::uploads::write(
                    &agent,
                    &session,
                    &path,
                    offset,
                    size,
                    &data,
                    running.as_ref().map(|session| &session.live),
                )?;
                Ok(SessionsReply::Written { path })
            };

            if draft {
                file_job(write).await
            } else {
                work_request(&agents, &root, reach::Access::Write, move |_| write()).await
            }
        }
        SessionsRequest::FetchUpload {
            from,
            hash,
            size,
            root,
            path,
            agent,
            session,
        } => {
            let ask = UploadAsk {
                from,
                hash: Hash::from_bytes(hash),
                size,
                root,
                path,
                agent,
                session,
            };

            match fetch_upload(&agents, transfers, caller, &mut rx, ask).await {
                Some(reply) => reply,
                // The device closed the stream: it no longer waits.
                None => return Ok(()),
            }
        }
        SessionsRequest::DiscardDraftAttachment { draft, path } => {
            file_job(move || {
                super::uploads::discard_draft(&draft, &path)?;
                Ok(SessionsReply::FilesEdited {})
            })
            .await
        }
        SessionsRequest::EditFiles { root, action } => {
            work_request(&agents, &root, reach::Access::Write, move |real| {
                let root = work_folder::WorkRoot::at(&real)?;
                work_folder::edit(&root, &action)?;
                Ok(SessionsReply::FilesEdited {})
            })
            .await
        }
        SessionsRequest::Csv { root, path, op } => {
            work_request(&agents, &root, reach::Access::Work, move |real| {
                let root = work_folder::WorkRoot::at(&real)?;
                let reply = work_folder::csv(&root, &path, &op)?;
                Ok(SessionsReply::Csv { reply })
            })
            .await
        }
        SessionsRequest::LspDefinition {
            root,
            path,
            line,
            column,
            text,
        } => {
            let lookup = async {
                let real = agents.reach.reachable(&root, reach::Access::Work).await?;
                agents
                    .lsp
                    .definition(&real, &path, line, column, text)
                    .await
            };

            match lookup.await {
                Ok(result) => SessionsReply::LspLocations { result },
                Err(e) => failed(e),
            }
        }
        SessionsRequest::CustomAgents { folder, omp, grok } => {
            let home = dirs::home_dir();
            work_request(&agents, &folder, reach::Access::Work, move |real| {
                let mut agents = custom_agents::list(&real, home.as_deref())?;
                use beep_proto::CustomAgentHarness::{Grok, Omp};

                agents.retain(|agent| match agent.harness {
                    Omp {} => omp,
                    Grok {} => grok,
                    _ => true,
                });
                Ok(SessionsReply::CustomAgents { agents })
            })
            .await
        }
        SessionsRequest::Diff { ask } => diff_reply(&agents, ask).await,
        SessionsRequest::Worktrees { folder, session } => {
            let created = session
                .as_ref()
                .map(|id| agents.reopen.created_worktrees(id))
                .unwrap_or_default();
            // Asked for no session, the list says which sessions created each worktree.
            let makers: Vec<_> = match session {
                Some(_) => Vec::new(),
                None => agents
                    .reopen
                    .saved_sessions()
                    .into_iter()
                    .map(|saved| (saved.info.id, saved.info.worktrees))
                    .filter(|(_, made)| !made.is_empty())
                    .collect(),
            };
            let list = work_request(&agents, &folder, reach::Access::Work, move |real| {
                let worktrees = worktrees::list(&real, &created, &makers)?;
                Ok(SessionsReply::Worktrees { worktrees })
            });
            timeout(WORKTREES_WAIT, list)
                .await
                .unwrap_or_else(|_| SessionsReply::Error {
                    message: "git took too long to list the worktrees".into(),
                })
        }
        // A session that is not running offers nothing.
        SessionsRequest::Commands { session } => SessionsReply::Commands {
            commands: agents
                .sessions
                .get(&session)
                .map(|found| found.commands())
                .unwrap_or_default(),
        },
        SessionsRequest::Processes { session } => match agents.sessions.get(&session) {
            Some(found) if found.info().state.status != agent::Status::Ended => {
                found.processes.list().await.map_or_else(failed, |running| {
                    SessionsReply::Processes {
                        processes: running.processes,
                        containers: running.containers,
                    }
                })
            }
            _ => SessionsReply::Processes {
                processes: Vec::new(),
                containers: Vec::new(),
            },
        },
        SessionsRequest::StopContainer { session, id } => match agents.sessions.get(&session) {
            Some(found) if found.info().state.status != agent::Status::Ended => found
                .processes
                .stop_container(&id)
                .await
                .map_or_else(failed, |()| SessionsReply::ProcessStopped {}),
            _ => failed("the session has ended"),
        },
        SessionsRequest::StopProcess { session, pid } => match agents.sessions.get(&session) {
            Some(found) if found.info().state.status != agent::Status::Ended => found
                .processes
                .stop(pid)
                .await
                .map_or_else(failed, |()| SessionsReply::ProcessStopped {}),
            _ => failed("the session has ended"),
        },
        #[cfg(unix)]
        SessionsRequest::NativeThread {
            agent,
            session,
            prompt,
        } => super::native_thread::request(
            &agents.occupancy,
            &agent,
            &session,
            prompt.as_deref(),
            None,
        )
        .await
        .unwrap_or_else(failed),
        #[cfg(unix)]
        SessionsRequest::NativeTerminalTurn {
            agent,
            session,
            terminal,
            pid,
            prompt,
        } => super::native_thread::terminal_turn(
            &agents.occupancy,
            &agent,
            &session,
            terminal,
            pid,
            &prompt,
        )
        .await
        .unwrap_or_else(failed),
        #[cfg(unix)]
        SessionsRequest::NativeControls { agent, session } => {
            super::native_thread::controls(&agents.occupancy, &agent, &session)
                .await
                .unwrap_or_else(failed)
        }
        #[cfg(unix)]
        SessionsRequest::NativeTurn {
            session,
            prompt,
            choice,
        } => super::native_thread::request(
            &agents.occupancy,
            "codex",
            &session,
            Some(&prompt),
            Some(&choice),
        )
        .await
        .unwrap_or_else(failed),
        SessionsRequest::CloseExternal { agent, session } => agents
            .listings
            .close_external(&agent, &session)
            .await
            .map_or_else(failed, |()| SessionsReply::ProcessStopped {}),
        SessionsRequest::AdoptSession {
            manager,
            session,
            machine,
        } => agents
            .family
            .adopt(&manager, &session, machine)
            .await
            .map_or_else(failed, |()| SessionsReply::Adopted {}),
        SessionsRequest::RelocateSession {
            agent,
            session,
            folder,
        } => agents
            .delete
            .relocate_session(&agent, &session, &folder)
            .await
            .map_or_else(failed, |()| SessionsReply::Deleted {}),
        SessionsRequest::DeleteSession { agent, session } => agents
            .delete
            .delete_session(&agent, &session)
            .await
            .map_or_else(failed, |()| SessionsReply::Deleted {}),
        SessionsRequest::Models { agent } => match agents.catalog.models(&agent).await {
            Some(models) => SessionsReply::Models { models },
            None => SessionsReply::Error {
                message: format!("this node has no agent {agent}"),
            },
        },
        SessionsRequest::MoveProgress { session } => SessionsReply::Moving {
            progress: agents.moves.progress(&session),
        },
        // Asked by apps from before worktree moves were removed, before they
        // send one: this node takes it as a move to the project folder.
        SessionsRequest::MoveCheck { .. } => SessionsReply::MoveChecked { ignored: false },
        // Asked by apps from before background copies were removed: this
        // node keeps no copies.
        SessionsRequest::Copies {} => SessionsReply::Copies { copies: Vec::new() },
        SessionsRequest::ContinueCopy { .. } => SessionsReply::Error {
            message: "this machine no longer keeps copies of other machines' sessions".into(),
        },
        SessionsRequest::DiscardCopy { .. } => SessionsReply::CopyDone {},
        SessionsRequest::Harnesses { refresh } => SessionsReply::Harnesses {
            report: agents.catalog.harnesses(refresh).await,
        },
        SessionsRequest::UpdateHarness { agent } => {
            match agents.catalog.update_harness(&agent, None).await {
                Ok(()) => SessionsReply::Harnesses {
                    report: agents.catalog.harnesses(false).await,
                },
                Err(e) => failed(e),
            }
        }
        SessionsRequest::Present { mut paths } => {
            paths.truncate(agent::MAX_PRESENT_PATHS);

            spawn_blocking(move || media_file::present(&paths, dirs::home_dir().as_deref()))
                .await
                .map_or_else(failed, |present| SessionsReply::Present { present })
        }
        SessionsRequest::HashFiles { root, mut paths } => {
            paths.truncate(agent::MAX_HASH_PATHS);

            work_request(&agents, &root, reach::Access::Read, move |real| {
                let root = work_folder::WorkRoot::at(&real)?;
                let hashes = work_folder::hashes(&root, &paths);
                Ok(SessionsReply::Hashes {
                    hashes: hashes
                        .into_iter()
                        .map(|hash| hash.map(serde_bytes::ByteArray::new))
                        .collect(),
                })
            })
            .await
        }
        SessionsRequest::StartReview { order } => match agents.starter.start_review(order).await {
            Ok(run) => SessionsReply::Review { run },
            Err(message) => SessionsReply::Error { message },
        },
        SessionsRequest::Review { id } => match agents.reviews.review(&id) {
            Some(run) => SessionsReply::Review { run },
            None => SessionsReply::Error {
                message: format!("there is no review {id}"),
            },
        },
        SessionsRequest::Reviews { session } => SessionsReply::Reviews {
            runs: agents.reviews.reviews_of(&session),
        },
        SessionsRequest::InstallAdapters {} => {
            agents.catalog.install_adapters_now();
            SessionsReply::AdaptersInstalling {}
        }
        SessionsRequest::Timeline {
            before,
            since,
            limit,
        } => {
            if agents.timeline.is_fresh() {
                let sessions: Vec<_> = agents.sessions.read().values().cloned().collect();
                for session in sessions {
                    if !session.reviewer {
                        watched::read(&session.live, |live| live.seed_timeline(&agents.timeline));
                    }
                }
            }
            let (turns, more) = agents.timeline.query(before, since, limit);
            SessionsReply::Timeline { turns, more }
        }
        SessionsRequest::Family { session } => {
            let mut root = vec![session];
            // A live root goes by the agent's id and by this node's.
            if let Some(live) = agents.sessions.get(&root[0]) {
                root.extend([live.id.clone(), live.link_name()]);
            }

            match agents.reopen.family_of(&root) {
                Some((mut members, more)) => {
                    // A member's own id names its root only through its link.
                    root.extend(
                        members
                            .iter()
                            .filter_map(|member| Some(member.parent.as_ref()?.root.clone())),
                    );
                    let (turns, cut) = agents.timeline.family(&root);
                    date_members(&mut members, &turns);

                    SessionsReply::Family {
                        agents: members,
                        more: more || cut,
                        turns,
                    }
                }
                None => SessionsReply::Family {
                    agents: Vec::new(),
                    more: false,
                    turns: Vec::new(),
                },
            }
        }
        SessionsRequest::Routines { session } => SessionsReply::Routines {
            routines: agents
                .routines
                .of(&session)
                .into_iter()
                .map(Into::into)
                .collect(),
        },
        SessionsRequest::AllRoutines {} => SessionsReply::Routines {
            routines: agents.routines.all().into_iter().map(Into::into).collect(),
        },
        SessionsRequest::CancelRoutine { session, id } => {
            if agents.routines.cancel(&session, &id) {
                SessionsReply::RoutineCancelled {}
            } else {
                SessionsReply::Error {
                    message: "no such routine".to_owned(),
                }
            }
        }
        other => SessionsReply::Error {
            message: format!("this node does not serve {other:?}"),
        },
    };

    let metadata = match &mut reply {
        SessionsReply::External { sessions } => Some(sessions),
        SessionsReply::SessionPage { page } => Some(&mut page.sessions),
        _ => None,
    };
    if let Some(sessions) = metadata {
        agents.occupancy.settle_closed(sessions);
        agents.bridge.observe_external(sessions);
    }

    let computed = started.elapsed();
    trace.phase("sending");
    let result = tx.send(&reply).await;
    let outcome = end_trace(&mut trace, &result, &reply);

    if let Some(operation) = operation {
        let elapsed = started.elapsed();
        metrics::counter!("beep_agent_requests_total", "operation" => operation, "outcome" => outcome).increment(1);
        metrics::histogram!("beep_agent_request_seconds", "operation" => operation)
            .record(elapsed.as_secs_f64());
        if elapsed >= Duration::from_secs(1) {
            log::warn!(
                "slow agents/1 {operation} from {}: total={}ms handling={}ms send={}ms outcome={outcome}",
                caller.fmt_short(),
                elapsed.as_millis(),
                computed.as_millis(),
                elapsed.saturating_sub(computed).as_millis()
            );
        }
    }

    result
}

/// Records how the request ended and returns its metric label: `error` when
/// the answer could not be sent, `refused` when the handler answered an error.
fn end_trace(
    trace: &mut beep_proto::logging::RequestTrace,
    sent: &Result<()>,
    reply: &SessionsReply,
) -> &'static str {
    match (sent, reply) {
        (Err(e), _) => {
            trace.fail(format!("{e:#}"));
            "error"
        }
        (Ok(()), SessionsReply::Error { message }) => {
            trace.refuse(message);
            "refused"
        }
        (Ok(()), _) => {
            trace.finish(true);
            "ok"
        }
    }
}

/// Gives a member kept without its times those of its turns.
fn date_members(members: &mut [SessionInfo], turns: &[TimelineTurn]) {
    for member in members {
        let own = || turns.iter().filter(|turn| turn.session == member.id);

        if member.started_at == 0 {
            member.started_at = own().map(|turn| turn.at).min().unwrap_or_default();
        }
        if member.last_activity == 0 {
            member.last_activity = own()
                .filter_map(|turn| turn.ended_at)
                .max()
                .unwrap_or_default();
        }
    }
}

async fn live_reply(
    agents: &Agents,
    session: &SessionId,
    steer: Option<agent::Steer>,
) -> SessionsReply {
    agents
        .occupancy
        .live(session, steer, agents.sessions.owned())
        .await
        .map_or_else(failed, |status| SessionsReply::Live {
            status: Box::new(status),
        })
}

/// The reply saying `e`, with its causes.
fn failed(e: impl Display) -> SessionsReply {
    SessionsReply::Error {
        message: format!("{e:#}"),
    }
}

/// Lets `caller` fetch the media file `path` from the node's blob store.
async fn share_reply(
    agents: &Agents,
    transfers: Option<Transfers>,
    caller: EndpointId,
    path: &str,
) -> SessionsReply {
    let Some(transfers) = transfers else {
        return failed("this machine's file transfers did not start");
    };

    if media_mime(path).is_none() {
        return failed(format!(
            "{path} is not a picture, video, audio file, 3D model or PDF"
        ));
    }

    let real = match agents.reach.reachable(path, reach::Access::Read).await {
        Ok(real) => real,
        Err(e) => return failed(e),
    };

    match tokio::fs::metadata(&real).await {
        Err(e) if e.kind() == ErrorKind::NotFound => return SessionsReply::NoFile {},
        Err(e) => return failed(format!("could not read {path}: {e}")),
        Ok(meta) if !meta.is_file() => return failed(format!("{path} is not a file")),
        Ok(_) => {}
    }

    match transfers.share(&real, caller).await {
        Ok(shared) => SessionsReply::Shared {
            hash: shared.hash,
            size: shared.size,
        },
        Err(e) => failed(e),
    }
}

/// What `FetchUpload` asks.
struct UploadAsk {
    from: EndpointAddr,
    hash: Hash,
    size: u64,
    root: String,
    path: String,
    agent: String,
    session: SessionId,
}

/// Where a fetched upload goes: a session's attachments, or a folder.
enum Landing {
    Attachment(uploads::Bucket),
    Folder {
        root: PathBuf,
        part: work_folder::Part,
    },
}

impl Landing {
    /// The hidden file the upload is exported to first.
    fn part(&self) -> PathBuf {
        match self {
            Self::Attachment(bucket) => bucket.part(),
            Self::Folder { part, .. } => part.part.clone(),
        }
    }

    /// Creates the hidden file, failing when anything is already there, a
    /// link included.
    async fn create(&self) -> Result<tokio::fs::File> {
        let part = self.part();
        tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
            .await
            .with_context(|| format!("could not write {}", part.display()))
    }

    /// Gives the exported file its name; where it landed.
    fn finish(&self) -> Result<String> {
        match self {
            Self::Attachment(bucket) => uploads::finish(bucket),
            Self::Folder { root, part } => {
                work_folder::finish(&work_folder::WorkRoot::at(root)?, part)
            }
        }
    }

    /// Removes what a failed upload left.
    fn abandon(&self) {
        match self {
            Self::Attachment(bucket) => uploads::abandon(bucket),
            Self::Folder { part, .. } => {
                fs::remove_file(&part.part).ok();
            }
        }
    }
}

/// Has this node fetch the file `ask` names from the device and write it as
/// an attachment or into a folder, as `UploadFile` or `WriteFile` do. `None`
/// when the device closed the stream first, which stops the fetch.
async fn fetch_upload(
    agents: &Agents,
    transfers: Option<Transfers>,
    caller: EndpointId,
    rx: &mut LinkRx,
    ask: UploadAsk,
) -> Option<SessionsReply> {
    let Some(transfers) = transfers else {
        return Some(failed("this machine's file transfers did not start"));
    };
    let UploadAsk {
        from,
        hash,
        size,
        root,
        path,
        agent,
        session,
    } = ask;
    // Authorized before any byte moves.
    let draft = !agent.is_empty() && root.is_empty() && uploads::is_draft(&agent, &session);
    let real = if draft {
        None
    } else {
        match agents.reach.reachable(&root, reach::Access::Write).await {
            Ok(real) => Some(real),
            Err(e) => return Some(failed(e)),
        }
    };
    let cancel = CancellationToken::new();
    let pulled = transfers.pull_upload(caller, from, hash, size, &cancel);
    let mut pulled = std::pin::pin!(pulled);
    // The fetch stops at its next check and keeps what it has for a retry;
    // it is never dropped halfway through.
    let pulled = loop {
        tokio::select! {
            pulled = &mut pulled => break pulled,
            _ = rx.recv::<SessionsRequest>(), if !cancel.is_cancelled() => cancel.cancel(),
        }
    };

    if cancel.is_cancelled() {
        return None;
    }

    let pulled = match pulled {
        Ok(pulled) => pulled,
        Err(e) => return Some(failed(e)),
    };
    let running = agents.sessions.get(&session);
    let landing = spawn_blocking(move || match real {
        Some(root) if agent.is_empty() => {
            let part = work_folder::begin(&work_folder::WorkRoot::at(&root)?, &path)?;
            Ok(Landing::Folder { root, part })
        }
        _ => uploads::begin(
            &agent,
            &session,
            &path,
            size,
            running.as_ref().map(|session| &session.live),
        )
        .map(Landing::Attachment),
    })
    .await;
    let landing = match landing {
        Ok(Ok(landing)) => landing,
        Ok(Err(e)) => return Some(failed(e)),
        Err(e) => return Some(failed(format!("the folder work stopped: {e}"))),
    };
    // Outside any lock: the copy may take a while.
    let file = match landing.create().await {
        Ok(file) => file,
        Err(e) => {
            // A folder's part file may be another upload's, so it stays.
            if let Landing::Attachment(bucket) = &landing {
                uploads::abandon(bucket);
            }

            return Some(failed(e));
        }
    };
    let exported = pulled.export(file).await;
    let written = match exported {
        Ok(()) => spawn_blocking(move || {
            let written = landing.finish();

            if written.is_err() {
                landing.abandon();
            }

            written
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|written| written),
        Err(e) => {
            landing.abandon();
            Err(e)
        }
    };

    Some(match written {
        Ok(path) => SessionsReply::Written { path },
        Err(e) => failed(e),
    })
}

/// The folder `path` in `root` as a `Folder` request asks for it. Its git
/// marks come from the checkout's kept status when the checkout has one.
async fn folder_reply(
    agents: &Agents,
    root: &str,
    path: String,
    ignored: bool,
    depth: u32,
) -> SessionsReply {
    let real = match agents.reach.reachable(root, reach::Access::Read).await {
        Ok(real) => real,
        Err(e) => return failed(e),
    };
    let checkouts = agents.checkouts.clone();
    let runtime = tokio::runtime::Handle::current();

    file_job(move || {
        let root = work_folder::WorkRoot::at(&real)?;
        // A path that is no folder is refused before any status is asked.
        work_folder::open_folder(&root, &path)?;
        let kept = runtime.block_on(checkouts.status(real));
        let kept = kept.as_deref();

        Ok(if depth == 0 {
            let folder = work_folder::list(&root, &path, ignored, kept)?;
            SessionsReply::Folder { folder }
        } else {
            let tree = work_folder::tree(&root, &path, ignored, depth, kept)?;
            SessionsReply::Tree {
                tree,
                changed: Vec::new(),
                ignored: Vec::new(),
            }
        })
    })
    .await
}

async fn read_reply(
    agents: &Agents,
    root: &str,
    path: String,
    offset: u64,
    len: u32,
) -> SessionsReply {
    work_request(agents, root, reach::Access::Read, move |real| {
        let root = work_folder::WorkRoot::at(&real)?;
        Ok(match work_folder::read(&root, &path, offset, len)? {
            Some(chunk) => file_reply(chunk),
            None => SessionsReply::NoFile {},
        })
    })
    .await
}

async fn diff_reply(agents: &Agents, ask: DiffAsk) -> SessionsReply {
    let read = async {
        let real = agents
            .reach
            .reachable(&ask.root, reach::Access::Diff)
            .await?;
        agents.checkouts.diff(real, ask).await
    };

    match read.await {
        Ok(diff) => SessionsReply::Diff {
            diff: Arc::unwrap_or_clone(diff),
        },
        Err(e) => failed(e),
    }
}

/// The reply carrying a chunk of a file.
fn file_reply(chunk: media_file::Chunk) -> SessionsReply {
    SessionsReply::File {
        size: chunk.size,
        mime: chunk.mime.to_owned(),
        data: chunk.data,
    }
}

/// Runs `job` on the real folder `path` names, once `access` reaches it,
/// off the async workers; its error becomes the `Error` reply.
async fn work_request(
    agents: &Agents,
    path: &str,
    access: reach::Access,
    job: impl FnOnce(PathBuf) -> Result<SessionsReply> + Send + 'static,
) -> SessionsReply {
    let real = match agents.reach.reachable(path, access).await {
        Ok(real) => real,
        Err(e) => return failed(e),
    };

    file_job(move || job(real)).await
}

async fn file_job(job: impl FnOnce() -> Result<SessionsReply> + Send + 'static) -> SessionsReply {
    match spawn_blocking(job).await {
        Ok(Ok(reply)) => reply,
        Ok(Err(e)) => failed(e),
        Err(e) => SessionsReply::Error {
            message: format!("the folder work stopped: {e}"),
        },
    }
}

/// Sends each alert as it comes, until the caller closes the stream.
async fn send_alerts<T: Clone>(
    mut tx: LinkTx,
    mut rx: LinkRx,
    alerts: &AlertHub<T>,
    caller: EndpointId,
    reply: impl Fn(T) -> SessionsReply,
) -> Result<()> {
    let follow = alerts.follow(caller);

    loop {
        tokio::select! {
            alert = follow.next() => {
                tx.send(&reply(alert)).await?;
                follow.sent();
            }
            // The caller sends nothing more; anything is its goodbye.
            _ = rx.recv::<SessionsRequest>() => return Ok(()),
        }
    }
}

/// Sends the caller what finished turns spent and each agent's plan
/// usage, reading the plans every `PLAN_EVERY` for all such streams, after
/// each finished turn and when the caller asks, until the caller closes the
/// stream. With `history`, also what sessions
/// spent as the agents' logs tell it, read for all such streams together:
/// the sessions that changed after `after`, or without it those of the last
/// weeks, then each one again as it changes.
async fn send_usage(
    mut tx: LinkTx,
    mut rx: LinkRx,
    usage: &Arc<Usage>,
    bridge: &Arc<EventBridge>,
    history: bool,
    after: Option<SpendCursor>,
    caller: EndpointId,
) -> Result<()> {
    let turns = usage.hub.turns.follow(caller);
    let mut plans = usage.hub.plans();
    // What earlier reads left goes out at once: a desktop opens a stream per
    // look and listens only briefly, so it would miss a CLI that starts slowly.
    let mut sent = watched::read_and_update(&mut plans, Clone::clone);

    for plan in sent.values() {
        tx.send(&SessionsReply::PlanUsage {
            usage: plan.clone(),
        })
        .await?;
    }

    // One timer for the node's streams: reads plans every `PLAN_EVERY`, and wakes early
    // on tool, turn or log-spend activity (respecting `PLAN_REFRESH_GAP`).
    let _timer = usage.hub.timer(|| {
        let mut wakes = usage.hub.plan_wakes();
        watched::read_and_update(&mut wakes, |_| ());
        let usage = Arc::downgrade(usage);

        AbortOnDropHandle::new(tokio::spawn(async move {
            let mut gap = PLAN_EVERY;

            loop {
                let Some(usage) = usage.upgrade() else {
                    return;
                };
                let wait = match usage.read_plans_if_due(gap) {
                    None => {
                        gap = PLAN_EVERY;
                        PLAN_EVERY
                    }
                    Some(remaining) => remaining,
                };
                drop(usage);

                tokio::select! {
                    () = sleep(wait) => {}
                    changed = wakes.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        watched::read_and_update(&mut wakes, |_| ());
                        gap = PLAN_REFRESH_GAP;
                    }
                }
            }
        }))
    });
    // When this stream last asked for a read, which runs beside it.
    let mut last_read: Option<Instant> = None;
    // The node's one scan of the logs runs while this stream holds it. What
    // the record has goes out at once, the rest as the scan changes it.
    let (_scan, mut spend) = match history {
        true => {
            let (scan, mut spend) = usage.spend.follow(bridge.log_changes().await?);
            spend.mark_changed();
            (Some(scan), Some(spend))
        }
        false => (None, None),
    };
    // A caller that keeps nothing hears of the last weeks only.
    let recent = after.is_none();
    let mut reported = after;
    let mut spend_primed = false;

    loop {
        tokio::select! {
            turn = turns.next() => {
                tx.send(&SessionsReply::TurnUsage { usage: turn }).await?;
                turns.sent();
            }
            Ok(()) = plans.changed() => {
                let now = watched::read_and_update(&mut plans, Clone::clone);

                for (_, plan) in now.iter().filter(|(of, plan)| sent.get(*of) != Some(*plan)) {
                    tx.send(&SessionsReply::PlanUsage { usage: plan.clone() }).await?;
                }
                sent = now;
            }
            Some(()) = async {
                match spend.as_mut() {
                    Some(spend) => {
                        spend.changed().await.ok()?;
                        Some(())
                    }
                    None => std::future::pending().await,
                }
            } => {
                let mut changed = false;

                loop {
                    let spend = usage.spend.clone();
                    let from = reported.clone();
                    let batch = spawn_blocking(move || spend.reports(from.as_ref(), recent)).await?;
                    let batch = batch.unwrap_or_else(|e| {
                        log::warn!("agent usage not read; error={e:#}");
                        Vec::new()
                    });

                    if batch.is_empty() {
                        break;
                    }

                    for (at, report) in batch {
                        reported = Some(at.clone());
                        tx.send(&SessionsReply::SessionSpend { usage: report, at: Some(at) }).await?;
                        changed = true;
                    }
                }

                if spend_primed && changed {
                    usage.hub.note_activity();
                }
                spend_primed = true;
            }
            message = rx.recv::<SessionsRequest>() => match message {
                Ok(Some(SessionsRequest::RefreshPlanUsage {})) => {
                    let recent = last_read.is_some_and(|at| at.elapsed() < PLAN_REFRESH_GAP);

                    if !recent {
                        usage.read_plans_soon();
                        last_read = Some(Instant::now());
                    }
                }
                // Anything else is the caller's goodbye.
                _ => return Ok(()),
            },
        }
    }
}

/// The most rows one `IndexRows` batch carries.
const INDEX_BATCH: u32 = 500;

/// Sends the search index's rows after `after` (all of them when `epoch`
/// is not this index's), then each new row as it is added.
async fn send_index(
    mut tx: LinkTx,
    mut rx: LinkRx,
    search: &Opener,
    epoch: &str,
    mut after: u64,
) -> Result<()> {
    let Some(index) = search.get() else {
        return tx
            .send(&failed("this node's search index is not open yet"))
            .await;
    };

    if epoch != index.epoch() {
        after = 0;
    }

    let mut newest = index.newest();

    loop {
        // Marked seen before reading, so a row added meanwhile wakes the
        // next round.
        let top = beep_proto::watched::read_and_update(&mut newest, |seq| *seq);

        loop {
            let rows = index.rows_after(after, INDEX_BATCH).await?;
            after = rows.last().map_or(after, |row| row.seq);
            let current = rows.is_empty() || after >= top;
            tx.send(&SessionsReply::IndexRows {
                epoch: index.epoch().to_owned(),
                rows,
                current,
            })
            .await?;

            if current {
                break;
            }
        }

        tokio::select! {
            changed = newest.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
            }
            // Anything from the caller is its goodbye.
            _ = rx.recv::<SessionsRequest>() => return Ok(()),
        }
    }
}

/// The picture `key` of `session` as `Image` answers it.
async fn image_reply(agents: &Agents, session: &SessionId, key: &str) -> SessionsReply {
    match agents.listings.image(session, key).await {
        Ok(Some(picture)) if picture.data.len() <= MAX_IMAGE => SessionsReply::Image {
            mime: picture.mime.clone(),
            data: picture.data.clone(),
        },
        Ok(Some(_)) => SessionsReply::Error {
            message: format!("image {key} is too large to send"),
        },
        Ok(None) => SessionsReply::Error {
            message: format!("session {session} has no image {key}"),
        },
        Err(e) => SessionsReply::Error {
            message: format!("could not read session {session}: {e:#}"),
        },
    }
}
