//! Reaching the other machine of a move over `beep-sessions/1`: the target
//! reads the transcript, the source asks the target how the move stands.

use super::{
    Env,
    progress::Target,
    read::{ALPN, Reply, Request},
};
use anyhow::{Context, Result, bail};
use beep_proto::SessionId;
use beep_proto::node::{LinkRx, LinkTx, link, mesh_state::SessionMove};
use iroh::{EndpointAddr, EndpointId, endpoint::Connection};
use std::time::Duration;
use tokio::{
    sync::watch,
    time::{sleep, timeout},
};

/// How long to wait for a connection.
const CONNECT_WITHIN: Duration = Duration::from_secs(15);
/// How soon a source follows a target it lost again.
const RECONNECT: Duration = Duration::from_secs(5);

/// A connection to `peer` for `beep-sessions/1`.
pub(super) async fn dial(env: &Env, peer: EndpointId) -> Result<Connection> {
    let addr = env
        .mesh
        .devices()
        .into_iter()
        .find(|status| status.device.id == peer)
        .and_then(|status| status.addr)
        .unwrap_or_else(|| EndpointAddr::new(peer));
    Ok(timeout(
        crate::pause(CONNECT_WITHIN),
        env.endpoint.connect(addr, ALPN),
    )
    .await
    .context("could not reach the other machine in time")??)
}

/// Runs `call` on a single `beep-sessions/1` stream to `peer`, then closes the connection.
pub(super) async fn with_stream<T, F: Future<Output = Result<T>>>(
    env: &Env,
    peer: EndpointId,
    call: impl FnOnce(LinkTx, LinkRx) -> F,
) -> Result<T> {
    let connection = dial(env, peer).await?;
    let (send, recv) = connection.open_bi().await?;
    let (tx, rx) = link(send, recv);
    let out = call(tx, rx).await;
    connection.close(0u32.into(), b"done");
    out
}

fn target_of(state: &Reply) -> Target {
    match state {
        Reply::State {
            failed: Some(reason),
            ..
        } => Target::Failed(reason.clone()),
        Reply::State { landed: true, .. } => Target::Landed,
        Reply::State { starting: true, .. } => Target::Starting,
        Reply::State { taken: true, .. } => Target::Taken,
        _ => Target::Unknown,
    }
}

/// How a followed stream ended.
enum Followed {
    /// The target landed the session or gave the move up.
    Over,
    /// The target closed the stream with the move still going, such as
    /// before it took the move up.
    Closed,
}

/// Hears each state of the move the target `to` pushes, until it landed or
/// gave the move up.
///
/// A connection that stays open before the target has reached this machine
/// stops the target from reaching it after a restart, so with `standing`
/// unset the first state is all it waits for.
async fn follow(
    env: &Env,
    to: EndpointId,
    id: &SessionId,
    at: u64,
    standing: bool,
    mut told: impl FnMut(Target),
) -> Result<Followed> {
    let connection = dial(env, to).await?;
    let followed = async {
        let (send, recv) = connection.open_bi().await?;
        let (mut tx, mut rx) = link(send, recv);
        tx.send(&Request::Follow {
            id: id.to_owned(),
            at,
        })
        .await?;

        loop {
            match rx.recv::<Reply>().await {
                Ok(Some(reply @ Reply::State { .. })) => {
                    let now = target_of(&reply);
                    let over = matches!(now, Target::Landed | Target::Failed(_));
                    told(now);

                    if over {
                        return Ok(Followed::Over);
                    }

                    if !standing {
                        return Ok(Followed::Closed);
                    }
                }
                Ok(Some(Reply::Refused { message })) => bail!("the target refused: {message}"),
                Ok(Some(_)) => bail!("the target answered something else"),
                Ok(None) => return Ok(Followed::Closed),
                Err(e) => return Err(e),
            }
        }
    }
    .await;
    connection.close(0u32.into(), b"done");
    followed
}

/// Keeps `said` at what the target of `record` says, for as long as it runs.
/// A target out of reach says nothing new. Each change, reaching it or not,
/// is logged once.
pub(super) async fn watch_target(env: &Env, record: &SessionMove, said: watch::Sender<Target>) {
    let mut reached = None;
    let moves = &env.moves;
    let mut contact = moves.reached();

    loop {
        // Once the target read from this machine, it stays followed.
        let standing = moves.contacted(&record.id);
        let followed = follow(env, record.to, &record.id, record.at, standing, |now| {
            tell(&said, record, now);
        })
        .await;

        match followed {
            Ok(Followed::Over) => {
                // The source ends on what it was told.
                std::future::pending::<()>().await;
            }
            Ok(Followed::Closed) => note_reached(record, &mut reached, true, None),
            Err(e) => note_reached(record, &mut reached, false, Some(&e)),
        }

        // Until the target reached this machine, it is looked at again
        // as it does.
        tokio::select! {
            () = sleep(RECONNECT) => {}
            _ = contact.changed() => {}
        }
    }
}

/// What was told stays told, unless the target says more.
fn tell(said: &watch::Sender<Target>, record: &SessionMove, now: Target) {
    said.send_if_modified(|before| {
        let more = now != Target::Unknown && *before != now;

        if more {
            log::info!("session {}: the target says {now:?}", record.id);
            *before = now;
        }

        more
    });
}

/// Logs once each time reaching the target changes.
fn note_reached(
    record: &SessionMove,
    reached: &mut Option<bool>,
    now: bool,
    error: Option<&anyhow::Error>,
) {
    if *reached == Some(now) {
        if let Some(e) = error {
            log::debug!("session {} target not asked: {e:#}", record.id);
        }

        return;
    }

    *reached = Some(now);

    match error {
        None => log::info!(
            "session {}: asked the target how the move stands",
            record.id
        ),
        Some(e) => log::warn!("session {}: cannot ask the target: {e:#}", record.id),
    }
}

/// How the move made at `at` ended on the target `to`, once it did.
pub(super) async fn outcome(env: &Env, to: EndpointId, id: &SessionId, at: u64) -> Result<Target> {
    let mut ended = None;
    follow(env, to, id, at, true, |now| {
        if matches!(now, Target::Landed | Target::Failed(_)) {
            ended = Some(now);
        }
    })
    .await?;

    match ended {
        Some(ended) => Ok(ended),
        None => bail!("the target has not ended the move"),
    }
}
