//! Keeping agent sessions across a node restart: the next start resumes each noted
//! `OpenSession` by the agent's own id, with the prompts that still waited.

use super::{
    AgentKind, Begin,
    acp::Prompt,
    checkout,
    family::{ChildStart, Family, Since, Who},
    moving,
    reopen::{OpenSession, Reopen, SavedSession},
    routines::{Routine, Schedule},
    running::Starter,
    session::{CONTINUE, Command, NODE_STOPPED, Session},
    sessions::find_session,
};
use crate::{logs::found::Agent, tags};
use anyhow::{Context, Result};
use beep_proto::node::agent::{ParentLink, SessionInfo, Status};
use beep_proto::watched;
use beep_proto::{ModelId, SessionId};
use chrono::{DateTime, Local};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{select, task::spawn_blocking, time::sleep_until};

/// The first line of a resumed session's transcript.
const RESUMED: &str = "Resumed after beep-node restarted";

/// The most sessions the note keeps, for sessions taken over later.
const KEPT_SAVED: usize = 500;
/// The most members of a family one answer holds.
const FAMILY_LIMIT: usize = 100;

/// Why a session is read to start again.
#[derive(Clone, Copy, PartialEq)]
enum Keep {
    /// For the note: one that ended for good is left out, and its held
    /// prompts go along.
    Open,
    /// For a move to another machine, as it runs now.
    Moving,
}

impl OpenSession {
    /// How deep in a chain of starts the session is; 0 for a root.
    pub(super) fn depth(&self) -> u8 {
        self.parent.as_ref().map_or(0, |rosters| rosters.depth)
    }
}

impl Reopen {
    /// Finishes once no session runs a turn or waits for an answer.
    pub(crate) async fn until_idle(&self) {
        loop {
            let mut busy: Vec<_> = self
                .sessions
                .read()
                .values()
                .map(|session| session.live.clone())
                .collect();
            busy.retain_mut(|live| watched::read_and_update(live, |live| live.info.state.runs()));

            if busy.is_empty() {
                return;
            }
            // Any change to a busy session looks again.
            let changes = busy.iter_mut().map(|live| Box::pin(live.changed()));
            let _ = futures::future::select_all(changes).await;
        }
    }

    /// Whether a session of `agent` has not ended.
    pub(crate) fn has_live(&self, agent: &str) -> bool {
        self.sessions.read().values().any(|session| {
            session.agent == agent
                && watched::read(&session.live, |live| live.status() != Status::Ended)
        })
    }

    /// Waits up to `limit` for sessions to become idle, then restarts.
    #[cfg(feature = "cli")]
    pub(crate) async fn restart_when_idle<T>(
        &self,
        limit: std::time::Duration,
        restart: impl Future<Output = T>,
    ) -> T {
        if tokio::time::timeout(limit, self.until_idle())
            .await
            .is_err()
        {
            log::info!("a turn still runs after the wait; restarting anyway");
        }

        restart.await
    }

    /// The sessions to resume when the node starts again: those that run
    /// or ended with the node, once the agent gave them its own id. One
    /// the user closed or that failed stays ended. A reviewer is temporary:
    /// its review ends with the node.
    pub(crate) fn open_sessions(&self) -> Vec<OpenSession> {
        let sessions: Vec<Arc<Session>> = self
            .sessions
            .read()
            .values()
            .filter(|session| !session.reviewer)
            .cloned()
            .collect();
        sessions
            .iter()
            .filter_map(|session| {
                let mut open = Self::as_it_runs(session, Keep::Open)?;
                open.kids = self.links.kids_to_keep(&open.session);
                open.companion = self.sessions.companion_owner(&session.id);
                Some(open)
            })
            .chain(self.still_failed())
            .collect()
    }

    /// The sessions that could not be resumed and were not opened since.
    fn still_failed(&self) -> Vec<OpenSession> {
        let sessions = self.sessions.read();
        let mut failed = crate::lock(&self.failed);
        failed.retain(|open| find_session(&sessions, &open.session).is_none());

        failed.clone()
    }

    /// What sessions here were, the ones running now last, added to those
    /// kept from before. Reviewers are kept too, so one taken over after a
    /// restart is still known as one.
    pub(crate) fn saved_sessions(&self) -> Vec<SavedSession> {
        let sessions: Vec<Arc<Session>> = self.sessions.read().values().cloned().collect();
        let now: Vec<SavedSession> = sessions
            .iter()
            .filter_map(|session| Self::saved_of(session))
            .collect();
        kept_with(&mut crate::lock(&self.saved), now, |kept| &kept.info.id)
    }

    /// The sessions under the root `root` names by any of its ids, and the
    /// root itself, live or kept, newest first; true when some were cut. An
    /// assistant's family is not given: `None`.
    pub(crate) fn family_of(&self, root: &[SessionId]) -> Option<(Vec<SessionInfo>, bool)> {
        let mut saved = self.saved_sessions();
        // A page of a member may name only itself: its link names the root.
        let mut root = root.to_vec();
        let above: Vec<SessionId> = saved
            .iter()
            .filter(|kept| root.contains(&kept.info.id))
            .filter_map(|kept| Some(kept.info.parent.as_ref()?.root.clone()))
            .collect();
        root.extend(above);

        if saved
            .iter()
            .any(|kept| kept.info.assistant && root.contains(&kept.info.id))
        {
            return None;
        }

        saved.retain(|kept| {
            let info = &kept.info;
            !info.reviewer
                && (root.contains(&info.id)
                    || info
                        .parent
                        .as_ref()
                        .is_some_and(|link| root.contains(&link.root)))
        });
        saved.sort_by(|a, b| {
            let (a, b) = (&a.info, &b.info);
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| a.id.as_ref().cmp(b.id.as_ref()))
        });
        let more = saved.len() > FAMILY_LIMIT;
        saved.truncate(FAMILY_LIMIT);

        let sessions = self.sessions.read();
        let members = saved
            .into_iter()
            .map(|kept| {
                let mut info = kept.info;
                info.state.status = find_session(&sessions, &info.id)
                    .map_or(Status::Ended, |live| {
                        watched::read(&live.live, |live| live.status())
                    });
                info
            })
            .collect();

        Some((members, more))
    }

    /// Leaves the independent children of the deleted session `id` on their
    /// own: each becomes the root of what it started. Returns the sessions
    /// that moved, each with its new link, for `keep_moved`.
    pub(super) fn orphan(&self, id: &SessionId) -> Vec<(SessionId, Option<ParentLink>)> {
        let saved = self.saved_sessions();
        let by_id: HashMap<&SessionId, &SessionInfo> = saved
            .iter()
            .map(|kept| (&kept.info.id, &kept.info))
            .collect();
        let me = self.links.me();
        let moved: Vec<_> = saved
            .iter()
            .filter_map(|kept| {
                let link = kept.info.parent.as_ref()?;

                if link.root != *id || link.root_machine != me {
                    return None;
                }

                // The topmost independent session on the way up to the root.
                let (mut at, mut top) = (&kept.info, None);
                for _ in 0..link.depth {
                    let Some(above) = at.parent.as_ref() else {
                        break;
                    };
                    if above.independent {
                        top = Some((&at.id, above.depth));
                    }
                    let Some(parent) = by_id.get(&above.session) else {
                        break;
                    };
                    at = parent;
                }

                let (top, depth) = top?;
                let link = (*top != kept.info.id).then(|| ParentLink {
                    root: top.clone(),
                    depth: link.depth.saturating_sub(depth),
                    ..link.clone()
                });

                Some((kept.info.id.clone(), link))
            })
            .collect();

        moved
    }

    /// Writes the links `orphan` gave to the sessions kept for later.
    pub(super) fn keep_moved(&self, moved: &[(SessionId, Option<ParentLink>)]) {
        for kept in crate::lock(&self.saved).iter_mut() {
            if let Some((_, link)) = moved.iter().find(|(id, _)| *id == kept.info.id) {
                kept.info.parent.clone_from(link);
            }
        }
    }

    /// Takes the sessions kept in the note from before the node started.
    pub(crate) fn keep_saved(&self, saved: Vec<SavedSession>) {
        *crate::lock(&self.saved) = saved;
    }

    /// What session `id`, by the agent's own id, is: from its state when it
    /// is here, else as kept from before.
    pub(crate) fn saved(&self, id: &SessionId) -> Option<SavedSession> {
        if let Some(saved) =
            find_session(&self.sessions.read(), id).and_then(|session| Self::saved_of(&session))
        {
            return Some(saved);
        }

        crate::lock(&self.saved)
            .iter()
            .rfind(|kept| kept.info.id == *id)
            .cloned()
    }

    /// The saved session of the child `id` of `who` that a message opens
    /// again: one not here since it closed or the node restarted.
    pub(crate) fn saved_child(&self, who: &Who, id: &SessionId) -> Option<SavedSession> {
        self.saved(id).filter(|saved| is_reopened_by(saved, who))
    }

    /// Every such child of `who`, and those still here.
    pub(crate) fn saved_children(&self, who: &Who) -> Vec<SavedSession> {
        let mut saved = self.saved_sessions();
        saved.retain(|saved| is_reopened_by(saved, who));
        saved
    }

    /// Drops what was kept of session `id`, by the agent's own id, once it
    /// is deleted.
    pub(super) fn forget_saved(&self, id: &SessionId) {
        crate::lock(&self.saved).retain(|kept| kept.info.id != *id);
        self.forget_failed(id);
    }

    /// No longer resumes session `id` at the next start: it is deleted, or runs elsewhere.
    pub(in crate::agents) fn forget_failed(&self, id: &SessionId) {
        crate::lock(&self.failed).retain(|open| open.session != *id);
    }

    /// The linked worktrees session `id` created, as `saved` gives them.
    pub(crate) fn created_worktrees(&self, id: &SessionId) -> Vec<String> {
        self.saved(id)
            .map(|saved| saved.info.worktrees)
            .unwrap_or_default()
    }

    /// What `session` is now, once the agent gave it its own id: what it
    /// goes on with, and whether it is a reviewer or the assistant as
    /// listings say, and what it used. Its state and last words are left out.
    fn saved_of(session: &Session) -> Option<SavedSession> {
        watched::read(&session.live, |live| {
            live.agent_session.as_ref()?;
            let info = &live.info;
            Some(SavedSession {
                info: SessionInfo {
                    id: info.id.clone(),
                    agent: info.agent.clone(),
                    cwd: info.cwd.clone(),
                    title: info.title.clone(),
                    mode: info.mode.clone(),
                    parent: info.parent.clone(),
                    reviewer: session.reviewer,
                    model: info.model.clone(),
                    device: info.device.clone(),
                    worktrees: info.worktrees.clone(),
                    start_tree: info.start_tree.clone(),
                    assistant: session.assistant,
                    account: info.account.clone(),
                    persona: info.persona.clone(),
                    continues: info.continues.clone(),
                    issue: info.issue,
                    tokens: info.tokens,
                    turns: info.turns,
                    started_at: info.started_at,
                    last_activity: info.last_activity,
                    ..SessionInfo::default()
                },
                effort: live.effort,
                fast: live.fast,
                account: info.account.clone(),
                named: live.named,
                closed_by_user: live.closed_by_user,
                closing_done: live.closing_done,
            })
        })
    }

    /// What it takes to start `session` again, read from its state in one
    /// go. The state is never read a second time while held: the second
    /// read waits behind a write that came in between, which waits on the
    /// first, and the node stops (#329). Its children come after, from the
    /// agent's id, which is what `name_of` gives once there is one.
    fn as_it_runs(session: &Session, keep: Keep) -> Option<OpenSession> {
        watched::read(&session.live, |live| {
            let stopped = live.status() == Status::Ended
                && live.info.state.error.as_deref() == Some(NODE_STOPPED);
            if keep == Keep::Open && live.status() == Status::Ended && !stopped {
                return None;
            }
            // Keep dates even for adapters that replay their history, but cap
            // disk-backed adapters to a short tail so reopen.json stays small.
            const REOPEN_HISTORY_TAIL: usize = 40;
            let transcript = if keep == Keep::Open {
                let limit = if super::live::keeps_history(&session.agent) {
                    REOPEN_HISTORY_TAIL
                } else {
                    usize::MAX
                };
                live.transcript_before(limit, None).0
            } else {
                Vec::new()
            };
            Some(OpenSession {
                agent: session.agent.clone(),
                session: live.agent_session.clone()?,
                cwd: PathBuf::from(&live.info.cwd),
                started_at: live.info.started_at,
                last_activity: live.info.last_activity,
                held: match keep {
                    Keep::Open => {
                        let mut held = live.held.clone();
                        if matches!(live.status(), Status::Working | Status::Asking) {
                            held.insert(0, Prompt::from(crate::tags::context(CONTINUE)));
                        }
                        held
                    }
                    Keep::Moving => Vec::new(),
                },
                mode: live.info.mode.clone(),
                parent: live.info.parent.clone(),
                kids: Vec::new(),
                transcript,
                model: live.info.model.clone(),
                title: live.info.title.clone(),
                device: live.info.device.clone(),
                worktrees: live.info.worktrees.clone(),
                start_tree: live.info.start_tree.clone(),
                assistant: session.assistant,
                effort: live.effort,
                fast: live.fast,
                account: session.account.clone(),
                named: live.named,
                persona: live.info.persona.clone(),
                continues: live.info.continues.clone(),
                issue: live.info.issue,
                companion: None,
            })
        })
    }

    /// Waits until the sessions that were open before the last stop run
    /// again, so a move does not look for a session that is about to come
    /// back.
    pub(crate) async fn until_reopened(&self) {
        // An error means the node is gone, which also ends the wait.
        let _ = watched::wait_for(&mut self.reopened.subscribe(), |done| *done).await;
    }

    /// Whether the sessions open before the last stop run again, or there
    /// were none. Until then a session may be about to come back, so one
    /// that does not run is not yet one that ended.
    pub fn reopened(&self) -> bool {
        watched::read_sent(&self.reopened, |done| *done)
    }

    /// What it takes to start session `id` again, as it runs now.
    pub(crate) fn open_session(&self, id: &SessionId) -> Option<OpenSession> {
        let session = find_session(&self.sessions.read(), id)?;
        let mut open = Self::as_it_runs(&session, Keep::Moving)?;
        open.kids = self.links.kids_to_keep(&open.session);
        open.companion = self.sessions.companion_owner(&session.id);
        Some(open)
    }
}

/// Whether `saved` is a child of `who` that a message opens again.
fn is_reopened_by(saved: &SavedSession, who: &Who) -> bool {
    !saved.info.reviewer
        && saved.info.parent.as_ref().is_some_and(|link| {
            link.reopens && link.machine == who.machine && link.session == who.session
        })
}

/// Leaves out of `sessions` each child that closes once done and had nothing
/// left to do: a message from its parent opens it again.
fn drop_done_children(sessions: &mut Vec<OpenSession>) {
    let parents: HashSet<SessionId> = sessions
        .iter()
        .filter_map(|open| Some(open.parent.as_ref()?.session.clone()))
        .collect();
    sessions.retain(|open| {
        let closes = open
            .parent
            .as_ref()
            .is_some_and(|link| link.reopens && !link.background);

        !closes || !open.held.is_empty() || !open.kids.is_empty() || parents.contains(&open.session)
    });
}

impl Starter {
    /// Resumes `sessions`, once the user's settings for the agents came or
    /// after `SETTINGS_WAIT`.
    pub(crate) async fn reopen(&self, mut sessions: Vec<OpenSession>) {
        drop_done_children(&mut sessions);

        if sessions.is_empty() {
            self.reopen.reopened.send_replace(true);
            return;
        }

        if !self.catalog.settings_came().await {
            log::info!("resuming sessions without the agent settings: the mesh gave none");
        }

        // A parent starts before its children: one depth after another, the
        // sessions of a depth together.
        let mut depths: BTreeMap<u8, Vec<OpenSession>> = BTreeMap::new();

        for open in sessions {
            depths.entry(open.depth()).or_default().push(open);
        }

        for group in depths.into_values() {
            futures::future::join_all(group.into_iter().map(|open| async move {
                if let Err(e) = self.reopen_one(open.clone()).await {
                    log::warn!(
                        "could not resume session {} after the restart: {e:#}",
                        open.session
                    );
                    crate::lock(&self.reopen.failed).push(open);
                }
            }))
            .await;
        }

        self.reopen.reopened.send_replace(true);
    }

    pub(crate) async fn reopen_one(&self, open: OpenSession) -> Result<()> {
        let kind = self
            .catalog
            .named(&open.agent)
            .with_context(|| format!("this node no longer runs {}", open.agent))?;
        self.catalog.prepare(&kind).await?;
        let cwd = ready_to_resume(&kind, &open.session, &open.cwd).await;
        let cwd = cwd.to_string_lossy();
        let follows = open
            .parent
            .as_ref()
            .and_then(|rosters| self.family.parent_live_of(rosters));
        let companion_owner = open.companion;
        let session = self
            .start(
                &kind,
                Some(&cwd),
                Begin {
                    resume: Some(open.session),
                    timestamps: Some((open.started_at, open.last_activity)),
                    earlier: open.transcript,
                    model: open.model,
                    title: open.title,
                    named: open.named,
                    mode: open.mode,
                    parent: open.parent,
                    follows,
                    note: Some(RESUMED.to_owned()),
                    worktrees: open.worktrees,
                    start_tree: open.start_tree,
                    assistant: open.assistant,
                    effort: open.effort,
                    fast: open.fast,
                    account: open.account,
                    persona: open.persona,
                    continues: open.continues,
                    issue: open.issue,
                    ..Begin::default()
                },
            )
            .await?;
        if let Some(peer) = companion_owner {
            self.sessions.mark_companion(&session.id, peer);
        }
        self.family.watch_parent(&session, Since::Start);

        if open.device.is_some() {
            session
                .order(Command::SetDevice(open.device))
                .await
                .map_err(anyhow::Error::msg)?;
        }

        for kid in open.kids {
            self.links.adopt_remote(&session, kid);
        }

        for mut prompt in open.held {
            if prompt.text == CONTINUE {
                prompt.text = crate::tags::context(CONTINUE);
            }

            session
                .order(Command::Prompt(prompt))
                .await
                .map_err(anyhow::Error::msg)?;
        }

        Ok(())
    }
}

/// The folder resumed session `id` of `kind`, kept for `cwd`, starts in, so
/// that a session can always go on: `cwd`, which `Starter::start` turns into
/// the project folder when it is a worktree, even a removed one, or the home
/// folder when `cwd` is gone and was no worktree. Claude Code's transcript
/// goes along; a failure there only costs the history.
pub(super) async fn ready_to_resume(kind: &AgentKind, id: &SessionId, cwd: &Path) -> PathBuf {
    let claude = kind.name.parse::<Agent>() == Ok(Agent::Claude);
    let (id, kept) = (id.to_owned(), cwd.to_owned());
    let ready = spawn_blocking(move || {
        let project = checkout::project_of(&kept);
        let home = (project.is_none() && !kept.is_dir())
            .then(dirs::home_dir)
            .flatten();

        if claude
            && let Some(to) = project.as_ref().or(home.as_ref())
            && let Err(e) = moving::rehome_claude(&id, &kept, to)
        {
            log::warn!(
                "could not carry a Claude transcript to {}: {e:#}",
                to.display()
            );
        }

        home.unwrap_or(kept)
    })
    .await;

    ready.unwrap_or_else(|_| cwd.to_owned())
}

#[cfg(all(test, unix))]
#[path = "../tests/agents_restart.rs"]
mod tests;

/// `kept` with `now` in place of the entries of the same sessions, the
/// newest `KEPT_SAVED`; a copy of the result.
fn kept_with<T: Clone>(
    kept: &mut Vec<T>,
    now: Vec<T>,
    session: impl Fn(&T) -> &SessionId,
) -> Vec<T> {
    kept.retain(|old| !now.iter().any(|new| session(new) == session(old)));
    kept.extend(now);
    let over = kept.len().saturating_sub(KEPT_SAVED);
    kept.drain(..over);
    kept.clone()
}

/// The longest the routine runner sleeps at once: a suspended machine's
/// clock does not advance, so it looks at the wall clock again this often.
const MAX_WAIT: Duration = Duration::from_secs(15 * 60);

/// What a routine tells the session that runs it. The tag is in the text: a
/// prompt with only user parts would answer an open question of the session.
fn routine_text(routine: &Routine) -> String {
    format!(
        "{}\n{}",
        tags::context(&format!(
            "Routine {} ({}) runs now. It is already scheduled: do not create it again.",
            routine.id, routine.schedule
        )),
        routine.prompt
    )
}

/// Closes `child`, a routine's child, once a turn past its first `turns`
/// ended and it is at rest; one asking its user stays open until answered,
/// and one that took more work first stays open. Its end note still reaches
/// the parent (`family::notes`), and the next run opens it again.
fn close_after_run(child: &Arc<Session>, turns: u32) {
    let mut live = child.live.clone();
    let session = Arc::downgrade(child);

    child.keep(tokio::spawn(async move {
        let ran = watched::wait_for(&mut live, |live| {
            live.status() == Status::Ended || (live.info.turns > turns && live.at_rest())
        })
        .await
        .is_ok_and(|()| watched::read(&live, |live| live.status() != Status::Ended));

        if let (true, Some(session)) = (ran, session.upgrade()) {
            let _ = session.order(Command::CloseAtRest).await;
        }
    }));
}

impl Starter {
    /// Sends each routine its prompt when it is due, until aborted.
    pub(crate) async fn run_routines(&self, leaving: impl Fn(&SessionId) -> bool) {
        // The restart's own resumes come first.
        self.reopen.until_reopened().await;

        loop {
            let now = Local::now();

            for routine in self.routines.due(now) {
                self.fire(routine, now, &leaving).await;
            }

            match self.routines.next_due() {
                None => self.routines.changed.notified().await,
                Some(due) => {
                    let ahead = due.saturating_sub(u64::try_from(now.timestamp()).unwrap_or(due));
                    let wait = Duration::from_secs(ahead).min(MAX_WAIT);

                    select! {
                        () = sleep_until(tokio::time::Instant::now() + wait) => {}
                        () = self.routines.changed.notified() => {}
                    }
                }
            }
        }
    }

    /// Sends `routine`'s session its prompt, opening the session again when
    /// it ended. A routine that fails waits for its next time; one that runs
    /// once tries again after `BUSY_WAIT`.
    pub(crate) async fn fire(
        &self,
        routine: Routine,
        now: DateTime<Local>,
        leaving: &impl Fn(&SessionId) -> bool,
    ) {
        let live = self.sessions.get(&routine.session);

        if live.is_none() && self.reopen.saved(&routine.session).is_none() {
            log::info!("routine {} dropped: its session is gone", routine.id);
            self.routines.forget(&routine.session);

            return;
        }

        // A chat moving to another machine must not run here too; one in a turn
        // or on a question hears it when it is free, in its own slot.
        // A subagent routine does not wait for its chat, but for its own child.
        let busy = |session: &SessionId| {
            self.sessions
                .get(session)
                .is_some_and(|session| watched::read(&session.live, |live| live.info.state.runs()))
        };
        let waits = if routine.subagent {
            routine.child.as_ref().is_some_and(busy)
        } else {
            live.is_some_and(|session| watched::read(&session.live, |live| live.info.state.runs()))
        };

        if leaving(&routine.session) || waits {
            self.routines.postpone(&routine.id, now);

            return;
        }

        // Moved first, so a failing run never loops; gone when cancelled meanwhile.
        // One that runs once is held back instead and dropped when it ran.
        let once = matches!(routine.schedule, Schedule::At(_));
        let kept = if once {
            self.routines.postpone(&routine.id, now)
        } else {
            self.routines.fired(&routine.id, now)
        };

        if !kept {
            return;
        }

        let sent = if routine.subagent {
            self.send_routine_to_child(&routine).await
        } else {
            self.send_routine(&routine).await
        };

        match sent {
            Ok(()) if once => {
                self.routines.fired(&routine.id, now);
            }
            Ok(()) => {}
            // A subagent that could not start tries again soon, once; a
            // second failure waits for the next period `fired` set.
            Err(e) if routine.subagent => {
                log::warn!("routine {} did not run: {e}", routine.id);

                if once {
                    self.routines.postpone(&routine.id, now);
                } else if !routine.retrying {
                    self.routines.retry(&routine.id, now);
                }
            }
            Err(e) => log::warn!("routine {} did not run: {e}", routine.id),
        }
    }

    async fn send_routine(&self, routine: &Routine) -> Result<(), String> {
        let session = self
            .open_for_message(&routine.agent, &routine.session, None)
            .await?;
        self.family
            .order_by_user(
                &session,
                Command::Prompt(Prompt::from(routine_text(routine))),
            )
            .await?;

        Ok(())
    }

    /// Runs `routine` in its child of the chat, which the child's end note
    /// reports to. The chat opens first: a child under an ended parent
    /// closes at once.
    async fn send_routine_to_child(&self, routine: &Routine) -> Result<(), String> {
        let parent = self
            .open_for_message(&routine.agent, &routine.session, None)
            .await?;
        let who = self.family.who_of(&parent);
        let text = routine_text(routine);
        let harness = routine.child_harness();

        // New input to the chat: an earlier stop must not drop the report.
        parent.clear_stop().await;

        if let Some(id) = &routine.child {
            // No prompt on resume: it would mark a user turn. A child that
            // cannot come back is replaced.
            match self
                .open_for_message(harness, id, routine.model.clone())
                .await
            {
                Ok(child) => {
                    let linked = child
                        .info()
                        .parent
                        .is_some_and(|link| link.session == parent.link_name());

                    if linked {
                        close_after_run(&child, child.info().turns);
                        return Family::tell_child(&child, text).await;
                    }

                    // Resumed as a top-level chat: it goes again.
                    log::info!(
                        "routine {} child {id} is not linked, starting anew",
                        routine.id
                    );
                    let _ = child.order(Command::Close { by_user: false }).await;
                }
                Err(e) => log::info!("routine {} child {id} did not reopen: {e}", routine.id),
            }
        }

        // Not a background child: those are deleted when closed.
        let link = ParentLink {
            background: false,
            ..self.family.link_for(&parent, &who)?
        };
        let title = format!("Routine {}", routine.id);
        let cwd = parent.info().cwd;
        let same_harness = harness == parent.agent;
        let model = routine
            .model
            .clone()
            .or_else(|| same_harness.then(|| parent.info().model).flatten());
        let account = same_harness.then(|| parent.account.clone()).flatten();
        let start = ChildStart {
            harness: harness.to_owned(),
            prompt: text,
            cwd: Some(cwd),
            model,
            review: None,
            account,
            title: Some(title),
            persona: None,
            checkout: None,
        };
        let child = self.start_child(link, start).await?;
        // Its first turn may be over by now.
        close_after_run(&child, 0);
        self.routines.set_child(&routine.id, child.link_name());

        Ok(())
    }

    /// Hands `text` to the child `id` of `who` here, opening it again first
    /// when it closed. `None` when `who` has no such child here.
    pub(crate) async fn send_to_child(
        &self,
        who: &Who,
        id: &SessionId,
        text: &str,
    ) -> Option<Result<(), String>> {
        let refused = || {
            Some(Err(format!(
                "The user closed {id}: only they can open it again."
            )))
        };
        let (agent, id) = match self.sessions.child_of(who, id) {
            Ok(child) => {
                let reopens = child.info().parent.is_some_and(|link| link.reopens);
                let (ended, by_user) = watched::read(&child.live, |live| {
                    (live.status() == Status::Ended, live.closed_by_user)
                });

                if !reopens || !ended {
                    let sent = Family::tell_child(&child, text.to_owned()).await;

                    // One that just accepted to close refuses: it opens again.
                    if sent.is_ok()
                        || !reopens
                        || !watched::read(&child.live, |live| live.closing_done)
                    {
                        return Some(sent);
                    }
                } else if by_user {
                    return refused();
                }

                (child.agent.clone(), child.link_name())
            }
            Err(_) => {
                // One about to come back after a restart is not yet closed.
                if self.sessions.get(id).is_none() {
                    self.reopen.until_reopened().await;
                }
                let saved = self.reopen.saved_child(who, id)?;

                if saved.closed_by_user {
                    return refused();
                }

                (saved.info.agent, saved.info.id)
            }
        };

        Some(match self.open_for_message(&agent, &id, None).await {
            Ok(child) => Family::tell_child(&child, text.to_owned()).await,
            Err(e) => Err(e),
        })
    }

    /// Opens the child `id` here again when it closed by itself, so that a
    /// message from a sibling or a teammate reaches it.
    pub(crate) async fn reopen_closed(&self, id: &SessionId) -> Result<(), String> {
        match self.sessions.get(id) {
            Some(session) => {
                if !watched::read(&session.live, |live| live.closing_done) {
                    return Ok(());
                }
            }
            None => self.reopen.until_reopened().await,
        }

        let closed = self.reopen.saved(id).filter(|saved| {
            let info = &saved.info;

            saved.closing_done
                && !saved.closed_by_user
                && !info.reviewer
                && info.parent.as_ref().is_some_and(|link| link.reopens)
        });

        match closed {
            Some(saved) => self
                .open_for_message(&saved.info.agent, &saved.info.id, None)
                .await
                .map(drop),
            None => Ok(()),
        }
    }

    /// Session `id` of `agent`, opened again first when it ended or is not
    /// here.
    pub(super) async fn open_for_message(
        &self,
        agent: &str,
        id: &SessionId,
        model: Option<ModelId>,
    ) -> Result<Arc<Session>, String> {
        let found = self
            .sessions
            .get(id)
            .filter(|session| session.agent == agent);

        if let Some(session) = found {
            let (ended, closing) = watched::read(&session.live, |live| {
                (live.status() == Status::Ended, live.closing_done)
            });

            if !ended && !closing {
                return Ok(session);
            }

            // One that accepted to close ends before it opens again. An
            // error means its task is gone, which also ends the wait.
            if closing {
                let mut live = session.live.clone();
                let _ = watched::wait_for(&mut live, |live| live.status() == Status::Ended).await;
            }
        }

        let kind = self.catalog.kind_or_refusal(agent)?;

        self.resume(&kind, id, None, model)
            .await
            .map_err(|e| format!("{e:#}"))
    }
}
