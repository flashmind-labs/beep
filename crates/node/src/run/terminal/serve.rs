//! Serving one `terminal/1` stream: the caller's requests answered from the
//! node's terminals, and an attached terminal streamed to it.

use super::{
    pty::Live,
    terminals::{Terminals, unknown},
};
use crate::lock;
use anyhow::Result;
use beep_proto::node::{
    LinkRx, LinkTx,
    terminal::{MAX_INPUT, Reply, Request},
};
use beep_proto::watched;
use futures::FutureExt;
use serde_bytes::ByteBuf;
use std::sync::Arc;

/// The far side of a `terminal/1` stream: the caller, over the link, or
/// the node, over the terminal host's socket.
pub(super) trait Peer {
    async fn send(&mut self, reply: &Reply) -> Result<()>;
    async fn recv(&mut self) -> Result<Option<Request>>;
}

pub(super) struct Link {
    pub(super) tx: LinkTx,
    pub(super) rx: LinkRx,
}

impl Peer for Link {
    async fn send(&mut self, reply: &Reply) -> Result<()> {
        self.tx.send(reply).await
    }

    async fn recv(&mut self) -> Result<Option<Request>> {
        self.rx.recv().await
    }
}

pub(super) async fn serve_with(terminals: &Terminals, peer: &mut impl Peer) -> Result<()> {
    while let Some(request) = peer.recv().await? {
        if let Request::Attach { id, from } = request {
            return match terminals.live(id) {
                Some(live) => attach(live, from, peer).await,
                None => peer.send(&unknown(id)).await,
            };
        }

        let reply = terminals.answer(request).await;
        peer.send(&reply).await?;
    }

    Ok(())
}

/// Streams terminal `live` from byte `from` and types what the peer sends
/// into it, until it ends or the peer closes the stream.
async fn attach(live: Arc<Live>, from: u64, peer: &mut impl Peer) -> Result<()> {
    let mut changed = live.changed.subscribe();
    let mut next = from;

    loop {
        // Marked seen before reading, so output that lands after the read
        // still wakes the wait below.
        watched::read_and_update(&mut changed, |_| ());
        let (chunk, state) = {
            let screen = lock(&live.screen);
            (screen.read_from(next), screen.phase.state())
        };

        if let Some((at, data)) = chunk {
            // Input first: on a slow link output can wait for ever, and a key
            // press such as Ctrl+C is what ends it.
            if let Some(request) = peer.recv().now_or_never()
                && !heard(&live, peer, request)
            {
                return Ok(());
            }

            next = at + data.len() as u64;
            peer.send(&Reply::Output {
                at,
                data: ByteBuf::from(data),
            })
            .await?;
            continue;
        }

        if !state.is_running() {
            return peer.send(&Reply::Ended { task: live.task() }).await;
        }

        tokio::select! {
            woke = changed.changed() => if woke.is_err() {
                return Ok(());
            },
            request = peer.recv() => if !heard(&live, peer, request) {
                return Ok(());
            },
        }
    }
}

/// Does what an attached peer sent to `live`, `first` and all that waits behind it: false
/// once it detached. Keys that queued are typed as one, since a terminal takes only so many
/// writes at a time and drops the rest.
fn heard(live: &Live, peer: &mut impl Peer, first: Result<Option<Request>>) -> bool {
    let mut keys = Vec::new();
    let mut next = Some(first);

    let attached = loop {
        match next {
            Some(Ok(Some(Request::Input { data }))) if data.len() <= MAX_INPUT => {
                keys.extend_from_slice(&data);
            }
            Some(Ok(Some(Request::Input { data }))) => {
                log::debug!("dropped {} bytes of input past the limit", data.len());
            }
            Some(Ok(Some(Request::Resize { size }))) => {
                live.resize(size);
            }
            Some(Ok(Some(other))) => log::debug!("ignored {other:?} on an attached terminal"),
            Some(Ok(None) | Err(_)) => break false,
            None => break true,
        }
        // The rest waits in the stream while this much is taken.
        next = (keys.len() < MAX_INPUT)
            .then(|| peer.recv().now_or_never())
            .flatten();
    };

    if !keys.is_empty() {
        live.type_keys(keys);
    }

    attached
}
