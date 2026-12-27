//! The one owner of a container: a password, on a public address an authenticator code, and
//! the sessions of the browsers that passed them.

mod code;
mod limit;
mod store;

pub use code::{Enrollment, at as code_at};
pub use store::{
    Attempt, DEVICE_LIFE, Granted, MIN_PASSWORD, Refusal, SESSION_LIFE, SessionId, SessionRow,
    SetupStep, Store,
};

use anyhow::{Context, Result};
use std::{
    path::Path,
    sync::{Arc, mpsc},
    thread,
    time::Instant,
};
use tokio::sync::oneshot;

type Job = Box<dyn FnOnce(&mut Store) + Send>;
type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// The thread that owns the `Store`, cheap to clone. Its work runs one job at a time, off the
/// async workers: a password is hashed there.
#[derive(Clone)]
pub struct Login(mpsc::Sender<Job>);

impl Login {
    pub fn start(path: &Path, public: bool, clock: Clock) -> Result<Self> {
        let mut store = Store::open(path, public)?;
        store.count_time_by(clock);
        let (jobs, queued) = mpsc::channel::<Job>();
        thread::Builder::new()
            .name("login".into())
            .spawn(move || {
                for job in queued {
                    job(&mut store);
                }
            })
            .context("starting the login thread")?;

        Ok(Self(jobs))
    }

    /// Runs `job` on the thread that owns the store.
    pub async fn with<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Store) -> T + Send + 'static,
    ) -> Result<T> {
        let (answer, answered) = oneshot::channel();
        self.0
            .send(Box::new(move |store| {
                // A caller that gave up hears nothing.
                let _ = answer.send(job(store));
            }))
            .map_err(|_| anyhow::anyhow!("the login thread stopped"))?;

        answered.await.context("the login thread stopped")
    }
}
