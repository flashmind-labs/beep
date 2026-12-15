//! Routines: prompts a session sends itself on a schedule. They belong to
//! one session, live on the node that runs it, and are kept in
//! `routines.json` in the node's folder. `Starter::run_routines`
//! (`restart.rs`) wakes each one when it is due.

use crate::{fs::note, lock};
use beep_proto::node::agent::RoutineView;
use beep_proto::node::events::Topic;
use beep_proto::{ModelId, RoutineId, SessionId};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use croner::{
    Cron,
    parser::{CronParser, Seconds, Year},
};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tokio::sync::Notify;

/// The longest prompt a routine sends, in characters.
pub(crate) const MAX_PROMPT: usize = 4000;

/// The shortest interval of an `every` schedule.
const MIN_EVERY: Duration = Duration::from_secs(60);

/// When a routine runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Schedule {
    /// Every interval, counted from the last run.
    Every(Duration),
    /// At the times a 5-field cron expression names, in local time.
    Cron(String),
    /// Once, at these Unix seconds; the routine is dropped when it runs.
    At(u64),
}

/// The longest interval of an `every` schedule.
const MAX_EVERY: Duration = Duration::from_secs(366 * 24 * 60 * 60);

/// How long a routine waits when its chat is busy.
pub(super) const BUSY_WAIT: u64 = 5 * 60;

/// A 5-field cron expression: no seconds and no year.
fn parser(text: &str) -> Result<Cron, croner::errors::CronError> {
    CronParser::builder()
        .seconds(Seconds::Disallowed)
        .year(Year::Disallowed)
        .build()
        .parse(text)
}

impl Schedule {
    /// The schedule `every`, `cron` or `at` asks for; exactly one is given.
    /// `once` keeps only the next time of `every` or `cron`.
    pub(crate) fn parse(
        every: Option<&str>,
        cron: Option<&str>,
        at: Option<&str>,
        once: bool,
        now: DateTime<Local>,
    ) -> Result<Self, String> {
        let schedule = match (every, cron, at) {
            (Some(every), None, None) => {
                let every = humantime::parse_duration(every.trim())
                    .map_err(|e| format!("every does not fit: {e}"))?;

                if every < MIN_EVERY || every > MAX_EVERY {
                    return Err("every is between 1m and 366d.".to_owned());
                }

                Self::Every(Duration::from_secs(every.as_secs()))
            }
            (None, Some(cron), None) => {
                let cron = cron.trim();
                let parsed = parser(cron).map_err(|e| format!("cron does not fit: {e}"))?;

                if parsed.find_next_occurrence(&now, false).is_err() {
                    return Err("cron never runs.".to_owned());
                }

                Self::Cron(cron.to_owned())
            }
            (None, None, Some(at)) => return Self::at(at.trim(), now),
            _ => return Err("Give exactly one of every, cron and at.".to_owned()),
        };

        Ok(if once {
            Self::At(schedule.next_after(now))
        } else {
            schedule
        })
    }

    /// A local time such as `2026-12-05 14:30`, or RFC 3339, within `MAX_EVERY`.
    fn at(text: &str, now: DateTime<Local>) -> Result<Self, String> {
        let at = DateTime::parse_from_rfc3339(text)
            .map(|at| at.timestamp())
            .or_else(|_| {
                [
                    "%Y-%m-%d %H:%M",
                    "%Y-%m-%dT%H:%M",
                    "%Y-%m-%d %H:%M:%S",
                    "%Y-%m-%dT%H:%M:%S",
                ]
                .iter()
                .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())
                .and_then(|at| Local.from_local_datetime(&at).earliest())
                .map(|at| at.timestamp())
                .ok_or("at is a local time such as 2026-12-05 14:30.")
            })?;
        let ahead = at.saturating_sub(now.timestamp());

        if ahead <= 0 {
            return Err("at is in the past.".to_owned());
        }
        if ahead.unsigned_abs() > MAX_EVERY.as_secs() {
            return Err("at is within 366d.".to_owned());
        }

        u64::try_from(at)
            .map(Self::At)
            .map_err(|_| "at is in the past.".to_owned())
    }

    /// Unix seconds of the next run after `now`.
    pub(crate) fn next_after(&self, now: DateTime<Local>) -> u64 {
        let at = u64::try_from(now.timestamp()).unwrap_or_default();

        match self {
            Self::Every(every) => at.saturating_add(every.as_secs()),
            Self::Cron(cron) => parser(cron)
                .ok()
                .and_then(|cron| cron.find_next_occurrence(&now, false).ok())
                .and_then(|next| u64::try_from(next.timestamp()).ok())
                // A stored expression that no longer works runs daily.
                .unwrap_or_else(|| at.saturating_add(24 * 60 * 60)),
            Self::At(once) => *once,
        }
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Every(every) => write!(f, "every {}", humantime::format_duration(*every)),
            Self::Cron(cron) => write!(f, "cron {cron}"),
            Self::At(at) => match i64::try_from(*at)
                .ok()
                .and_then(|at| Local.timestamp_opt(at, 0).single())
            {
                Some(at) => write!(f, "once at {}", at.format("%Y-%m-%d %H:%M")),
                None => write!(f, "once"),
            },
        }
    }
}

/// Where a routine runs: in the chat itself or in a child session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    InChat,
    Subagent {
        harness: Option<String>,
        model: Option<ModelId>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Routine {
    pub id: RoutineId,
    /// The agent's own id for the session, which outlives a restart.
    pub session: SessionId,
    pub agent: String,
    pub prompt: String,
    pub schedule: Schedule,
    /// Unix seconds of the next run.
    pub due_at: u64,
    pub created_at: u64,
    /// The folder the session worked in when it made the routine.
    #[serde(default)]
    pub cwd: String,
    /// Whether a run happens in a child of the session instead of the session.
    #[serde(default)]
    pub subagent: bool,
    /// The child a subagent routine reuses, by its link name.
    #[serde(default)]
    pub child: Option<SessionId>,
    /// Whether the last subagent run failed and one retry is scheduled.
    #[serde(default)]
    pub retrying: bool,
    /// The harness a subagent routine runs on, when different from `agent`.
    #[serde(default)]
    pub harness: Option<String>,
    /// The model a subagent routine runs on, when set.
    #[serde(default)]
    pub model: Option<ModelId>,
}

impl Routine {
    /// A routine of `session` that first runs at its schedule's next time.
    pub(crate) fn new(
        session: SessionId,
        agent: String,
        cwd: String,
        prompt: String,
        schedule: Schedule,
        target: Target,
        now: DateTime<Local>,
    ) -> Self {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let (subagent, harness, model) = match target {
            Target::InChat => (false, None, None),
            Target::Subagent { harness, model } => (true, harness, model),
        };

        Self {
            id: RoutineId::new(&id[..6]),
            session,
            agent,
            cwd,
            prompt,
            due_at: schedule.next_after(now),
            schedule,
            created_at: u64::try_from(now.timestamp()).unwrap_or_default(),
            subagent,
            child: None,
            retrying: false,
            harness,
            model,
        }
    }

    /// The harness a subagent routine runs on: its own when set, else its chat's.
    pub(crate) fn child_harness(&self) -> &str {
        self.harness.as_deref().unwrap_or(&self.agent)
    }

    /// The next run as the local day and time, such as `Mon 09:00`.
    pub(crate) fn next_local(&self) -> String {
        i64::try_from(self.due_at)
            .ok()
            .and_then(|at| Local.timestamp_opt(at, 0).single())
            .map_or_else(String::new, |at| at.format("%a %H:%M").to_string())
    }
}

impl From<Routine> for RoutineView {
    fn from(routine: Routine) -> Self {
        Self {
            id: routine.id,
            session: routine.session,
            prompt: routine.prompt,
            schedule: routine.schedule.to_string(),
            next: routine.due_at,
            created_at: routine.created_at,
            agent: routine.agent,
            cwd: routine.cwd,
            subagent: routine.subagent,
            model: routine.model,
            harness: routine.harness,
        }
    }
}

/// The routines of this node's sessions, and the only writer of them.
pub(crate) struct Routines {
    kept: Mutex<Vec<Routine>>,
    /// `routines.json` in the node's folder; none keeps them in memory only.
    file: Option<PathBuf>,
    events: crate::events::Hub,
    /// Woken when the list changes, so the runner looks again.
    pub(super) changed: Notify,
}

impl Routines {
    pub(crate) fn open(dir: Option<&Path>, events: crate::events::Hub) -> Self {
        let file = dir.map(|dir| dir.join("routines.json"));

        Self {
            kept: Mutex::new(file.as_deref().map(note::read).unwrap_or_default()),
            file,
            events,
            changed: Notify::new(),
        }
    }

    /// Keeps `routine`, unless the prompt is too long.
    pub(crate) fn create(&self, routine: Routine) -> Result<(), String> {
        if routine.prompt.chars().count() > MAX_PROMPT {
            return Err(format!("The prompt is at most {MAX_PROMPT} characters."));
        }

        self.change(|kept| {
            let session = routine.session.clone();
            kept.push(routine);

            Some(session)
        });

        Ok(())
    }

    /// Drops routine `id` of `session`; whether it was there.
    pub(crate) fn cancel(&self, session: &SessionId, id: &RoutineId) -> bool {
        self.change(|kept| {
            let before = kept.len();
            kept.retain(|routine| !(routine.session == *session && routine.id == *id));

            (kept.len() < before).then(|| session.clone())
        })
    }

    /// Drops every routine of `session`, which was deleted or moved away.
    pub(crate) fn forget(&self, session: &SessionId) {
        self.change(|kept| {
            let before = kept.len();
            kept.retain(|routine| routine.session != *session);

            (kept.len() < before).then(|| session.clone())
        });
    }

    /// Moves routine `id` to its next run after `now`, or drops it when it
    /// runs once; whether it was still kept.
    pub(crate) fn fired(&self, id: &RoutineId, now: DateTime<Local>) -> bool {
        self.change(|kept| {
            let at = kept.iter().position(|routine| routine.id == *id)?;

            if let Schedule::At(_) = kept[at].schedule {
                return Some(kept.remove(at).session);
            }
            let routine = &mut kept[at];
            routine.due_at = routine.schedule.next_after(now);
            routine.retrying = false;

            Some(routine.session.clone())
        })
    }

    /// Holds routine `id` back until `BUSY_WAIT` after `now`, keeping its next
    /// slot; whether it was still kept.
    pub(crate) fn postpone(&self, id: &RoutineId, now: DateTime<Local>) -> bool {
        let later = u64::try_from(now.timestamp()).unwrap_or_default() + BUSY_WAIT;

        self.change(|kept| {
            let routine = kept.iter_mut().find(|routine| routine.id == *id)?;
            routine.due_at = later;

            Some(routine.session.clone())
        })
    }

    /// Schedules the one retry of routine `id` at `BUSY_WAIT` after `now`;
    /// `fired` ends it. Whether it was still kept.
    pub(crate) fn retry(&self, id: &RoutineId, now: DateTime<Local>) -> bool {
        let later = u64::try_from(now.timestamp()).unwrap_or_default() + BUSY_WAIT;

        self.change(|kept| {
            let routine = kept.iter_mut().find(|routine| routine.id == *id)?;
            routine.due_at = later;
            routine.retrying = true;

            Some(routine.session.clone())
        })
    }

    /// Keeps `child` as the session routine `id` runs in from now on.
    pub(crate) fn set_child(&self, id: &RoutineId, child: SessionId) {
        self.change(|kept| {
            let routine = kept.iter_mut().find(|routine| routine.id == *id)?;
            routine.child = Some(child);

            Some(routine.session.clone())
        });
    }

    pub(crate) fn of(&self, session: &SessionId) -> Vec<Routine> {
        lock(&self.kept)
            .iter()
            .filter(|routine| routine.session == *session)
            .cloned()
            .collect()
    }

    /// Every routine, the soonest first.
    pub(crate) fn all(&self) -> Vec<Routine> {
        let mut all = lock(&self.kept).clone();
        all.sort_by_key(|routine| routine.due_at);

        all
    }

    /// The routines whose time came by `now`.
    pub(crate) fn due(&self, now: DateTime<Local>) -> Vec<Routine> {
        let now = u64::try_from(now.timestamp()).unwrap_or_default();

        lock(&self.kept)
            .iter()
            .filter(|routine| routine.due_at <= now)
            .cloned()
            .collect()
    }

    pub(super) fn next_due(&self) -> Option<u64> {
        lock(&self.kept).iter().map(|routine| routine.due_at).min()
    }

    /// Applies `edit`, which gives the session it changed routines of, then
    /// writes the file and tells the followers and the runner.
    fn change(&self, edit: impl FnOnce(&mut Vec<Routine>) -> Option<SessionId>) -> bool {
        let mut kept = lock(&self.kept);
        let Some(session) = edit(&mut kept) else {
            return false;
        };

        if let Some(file) = &self.file
            && let Err(e) = note::write_json(file, &*kept)
        {
            log::warn!("could not write {}: {e:#}", file.display());
        }
        drop(kept);

        self.events
            .changed(Topic::keyed("routines", session.to_string()));
        self.changed.notify_one();

        true
    }
}

#[cfg(test)]
#[path = "../tests/agents_routines.rs"]
mod tests;
