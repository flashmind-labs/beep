//! Ports on other machines, reached through a port on this computer's loopback. A forward
//! listens until the app quits.

use anyhow::{Context, Result};
use beep_fleet::Machines;
use beep_mesh::Mesh;
use iroh::EndpointId;
use std::{
    collections::HashMap,
    net::Ipv4Addr,
    sync::{Mutex, PoisonError},
};
use tokio::{
    io::{copy_bidirectional, join},
    net::{TcpListener, TcpStream},
    task::{JoinHandle, JoinSet},
};

/// The open forwards, by machine and port.
#[derive(Default)]
pub(super) struct Forwards(Mutex<HashMap<(EndpointId, u16), Forward>>);

struct Forward {
    local: u16,
    task: JoinHandle<()>,
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Forwards {
    /// Forwards `port` of `machine` to this computer and answers the local port: the same one
    /// when it is free. This computer's own ports need none.
    pub(super) async fn forward(
        &self,
        machines: &Machines,
        mesh: &Mesh,
        machine: EndpointId,
        port: u16,
    ) -> Result<u16> {
        if machine == mesh.me() {
            return Ok(port);
        }
        if let Some(local) = self.open(machine, port) {
            return Ok(local);
        }

        // Offline first, so a failed dial below is most likely an older node.
        machines.client(machine).await?;
        mesh.forward_connection(machine).await.with_context(|| {
            format!(
                "Could not reach the ports of {}. Update beep-node there if it is older",
                machines.name_of(machine)
            )
        })?;
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
            Ok(listener) => listener,
            Err(_) => TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                .await
                .context("could not listen on this computer")?,
        };
        let local = listener
            .local_addr()
            .context("could not listen on this computer")?
            .port();

        // Another click may have opened one while this one bound.
        Ok(self.keep(machine, port, local, || {
            tokio::spawn(serve(listener, mesh.clone(), machine, port))
        }))
    }

    fn open(&self, machine: EndpointId, port: u16) -> Option<u16> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(machine, port))
            .filter(|forward| !forward.task.is_finished())
            .map(|forward| forward.local)
    }

    fn keep(
        &self,
        machine: EndpointId,
        port: u16,
        local: u16,
        start: impl FnOnce() -> JoinHandle<()>,
    ) -> u16 {
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(forward) = open.get(&(machine, port))
            && !forward.task.is_finished()
        {
            return forward.local;
        }

        open.insert(
            (machine, port),
            Forward {
                local,
                task: start(),
            },
        );
        local
    }
}

/// Pipes each connection to the listener over its own stream to `port`.
async fn serve(listener: TcpListener, mesh: Mesh, machine: EndpointId, port: u16) {
    let mut streams = JoinSet::new();

    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let tcp = match accepted {
                    Ok((tcp, _)) => tcp,
                    Err(error) => {
                        tracing::warn!("stopped forwarding port {port}: {error}");
                        return;
                    }
                };

                streams.spawn(pipe(tcp, mesh.clone(), machine, port));
            }
            Some(ended) = streams.join_next(), if !streams.is_empty() => {
                if let Ok(Err(error)) = ended {
                    tracing::debug!("a connection to port {port} ended: {error:#}");
                }
            }
        }
    }
}

async fn pipe(mut tcp: TcpStream, mesh: Mesh, machine: EndpointId, port: u16) -> Result<()> {
    let (send, recv) = mesh.forward_stream(machine, port).await?;
    copy_bidirectional(&mut tcp, &mut join(recv, send)).await?;
    Ok(())
}
