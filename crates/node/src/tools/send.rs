//! The sending half of `send_files`, run by the machine that holds the
//! files: for its own agent, or for another machine's that names it in `from`.

use crate::agents::machine_list::Machine;
use crate::agents::reply::done;
use crate::agents::sessions::Sessions;
use crate::peer_stream::over_the_mesh;
use crate::{
    agents::live::Sent,
    files::transfer::{Incoming, Offer, Transfers},
};
use beep_mesh::Mesh;
use beep_proto::SessionId;
use beep_proto::node::{
    tools::{Reply, Request, Tool},
    transfer::Reply as TransferReply,
};
use beep_proto::watched;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::sync::watch;

/// How often a session is shown how far its files have gone.
const SHOW_SENT_EVERY: Duration = Duration::from_secs(1);

/// `send_files`' arguments, and `Tool::SendFilesFrom`'s, which has no `from`.
#[derive(Deserialize, Serialize)]
pub(super) struct SendArgs {
    pub(super) machine: String,
    pub(super) paths: Vec<String>,
    pub(super) dest: Option<String>,
    #[serde(skip_serializing)]
    pub(super) from: Option<String>,
}

/// Offers each path here, then has `target` fetch it: the target's own
/// transfers do the writing, under its own rules about where. `shown` is the
/// calling session, when it runs on this machine.
pub(super) async fn send_files(
    transfers: Option<&Transfers>,
    mesh: &Mesh,
    target: &Machine,
    request: &Request,
    args: SendArgs,
    shown: Option<&Sessions>,
) -> Result<Reply, String> {
    let SendArgs { paths, dest, .. } = args;

    if paths.is_empty() {
        return Err("Give at least one path to send.".to_owned());
    }

    let transfers =
        transfers.ok_or("This machine's file transfers did not start, so it sends no files.")?;

    if target.id == mesh.me() {
        return Err("That is this machine.".to_owned());
    }

    // Every path is offered before any is fetched, so the call knows all
    // it sends.
    let mut offered = Vec::with_capacity(paths.len());

    for path in &paths {
        let offer = transfers.offer_to(path, target.id).await;
        offered.push(offer.map_err(|e| format!("{e:#}")));
    }

    let total = offered.iter().flatten().map(offered_size).sum();
    let mut before = 0u64;
    let mut lines = Vec::new();
    let mut failed = false;

    for (path, offer) in paths.iter().zip(offered) {
        let sent = match offer {
            Ok(offer) => {
                let sent = Sent {
                    done: before,
                    total,
                };
                let fetched =
                    have_fetched(mesh, target, request, &offer, dest.clone(), shown, sent).await;
                before = before.saturating_add(offered_size(&offer));
                fetched
            }
            Err(why) => Err(why),
        };
        failed |= sent.is_err();
        let line = match sent {
            Ok(text) => format!("- {path}: {text}"),
            Err(why) => format!("- {path}: not sent: {why}"),
        };
        lines.push(line);
    }

    Ok(done(lines.join("\n"), failed))
}

/// The bytes `offer` holds.
fn offered_size(offer: &Offer) -> u64 {
    match &offer.reply {
        TransferReply::Offered { size, .. } => *size,
        _ => 0,
    }
}

/// Has `target` fetch `offer`, showing the caller's session how far it has
/// gone past `sent`: its text, or why it was not sent.
async fn have_fetched(
    mesh: &Mesh,
    target: &Machine,
    request: &Request,
    offer: &Offer,
    dest: Option<String>,
    shown: Option<&Sessions>,
    sent: Sent,
) -> Result<String, String> {
    let TransferReply::Offered {
        content,
        from,
        name,
        executable,
        ..
    } = offer.reply.clone()
    else {
        return Err("the offer was not made".to_owned());
    };
    let incoming = Incoming {
        from,
        content,
        name,
        executable,
        dest,
    };
    let call = Request {
        tool: Tool::SendFiles,
        args: serde_json::to_string(&incoming).map_err(|e| e.to_string())?,
        ..request.clone()
    };

    let fetched = over_the_mesh(mesh, target.id, &call);
    tokio::pin!(fetched);
    let reply = match shown {
        Some(sessions) => tokio::select! {
            reply = &mut fetched => reply,
            () = show_sent(sessions, &request.session, offer.sent(), sent) => fetched.await,
        },
        None => fetched.await,
    };

    match reply {
        Ok(Reply::Done {
            text,
            failed: false,
        }) => Ok(format!("sent to {}: {text}", target.name)),
        Ok(Reply::Done { text, .. }) => Err(text),
        Ok(other) => Err(format!("{other:?}")),
        Err(e) => Err(format!("{e:#}")),
    }
}

/// Shows `session` the bytes sent of one offer after the ones `sent`
/// counts, at most every `SHOW_SENT_EVERY`, until the offer ends or the
/// session cannot be shown.
async fn show_sent(
    sessions: &Sessions,
    session: &SessionId,
    mut offer: watch::Receiver<u64>,
    sent: Sent,
) {
    loop {
        let done = sent
            .done
            .saturating_add(watched::read_and_update(&mut offer, |bytes| *bytes));
        let shown = Sent { done, ..sent };

        if let Err(e) = sessions.sending(session, shown).await {
            log::debug!("send progress not shown: {e:#}");
            return;
        }

        tokio::time::sleep(SHOW_SENT_EVERY).await;

        if offer.changed().await.is_err() {
            return;
        }
    }
}
