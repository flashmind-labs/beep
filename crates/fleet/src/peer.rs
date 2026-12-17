//! Reaching a machine of the mesh: a shell and the list of found folders over its client, and what
//! the machine says about itself.

use crate::error::{FleetError, Result};
use async_trait::async_trait;
use beep_mesh::PeerClient;
use beep_projects::{Clip, Shell, ShellOutput, for_machine};
use beep_proto::node::{
    EnvReport,
    shell::{self, Event, Request},
    status::{self, Report},
};
use std::time::Duration;
use tokio::time::timeout;

/// How long a machine has to say what it offers and what it is.
const PROBE: Duration = Duration::from_secs(3);
/// Slack past a command's own limit, for the machine to say it timed out.
const SHELL_SLACK: Duration = Duration::from_secs(10);

/// A shell on one machine, over its `shell/1` protocol. Scripts are POSIX sh, and on Windows
/// they run in the sh of Git for Windows. A script may carry a token, so nothing here logs it.
pub struct PeerShell {
    client: PeerClient,
    windows: bool,
    complete_output: bool,
    answered: Option<(String, ShellOutput)>,
}

impl PeerShell {
    pub fn new(client: PeerClient, windows: bool) -> Self {
        Self {
            client,
            windows,
            complete_output: false,
            answered: None,
        }
    }

    /// The machine's client, for reads that need no shell.
    pub fn client(&self) -> &PeerClient {
        &self.client
    }

    /// Keeps what a script prints whole instead of clipping it. For framed replies that validate
    /// their byte lengths and bound their own output.
    pub fn complete_output(mut self) -> Self {
        self.complete_output = true;
        self
    }

    /// Answers `script`, and only it, with `output` instead of running it.
    pub fn answered(mut self, script: String, output: ShellOutput) -> Self {
        self.answered = Some((script, output));
        self
    }
}

#[async_trait]
impl Shell for PeerShell {
    async fn run(&self, script: &str, limit: Duration) -> anyhow::Result<ShellOutput> {
        if let Some((expected, output)) = &self.answered
            && expected == script
        {
            return Ok(output.clone());
        }

        let run = async {
            let timeout_secs = u32::try_from(limit.as_secs().max(1)).unwrap_or(u32::MAX);
            let request = Request::Run {
                command: for_machine(script, self.windows).into_owned(),
                timeout_secs,
            };
            let (_tx, mut rx) = self.client.open_sending(shell::PROTOCOL, &request).await?;
            let mut clip = Clip::default();
            let mut whole = String::new();

            loop {
                match rx.recv::<Event>().await? {
                    Some(Event::Output { text }) if self.complete_output => whole.push_str(&text),
                    Some(Event::Output { text }) => clip.push(&text),
                    Some(Event::Done {
                        exit_code,
                        timed_out,
                        ..
                    }) => {
                        return Ok(ShellOutput {
                            exit_code,
                            timed_out,
                            output: if self.complete_output {
                                whole
                            } else {
                                clip.finish()
                            },
                        });
                    }
                    Some(_) => {}
                    None => anyhow::bail!("the machine closed the shell"),
                }
            }
        };
        timeout(limit + SHELL_SLACK, run)
            .await
            .map_err(|_| anyhow::anyhow!("the machine did not finish the command"))?
    }
}

/// What a machine said about itself on `status/1`.
#[derive(Default)]
pub(crate) struct Probe {
    pub(crate) offers: Vec<String>,
    pub(crate) env: Option<EnvReport>,
}

impl Probe {
    pub(crate) fn offers(&self, protocol: &str) -> bool {
        self.offers.iter().any(|offered| offered == protocol)
    }
}

/// Reads the machine's `Offers` and `Env`. A machine that is slow to say gets what it said so far.
pub(crate) async fn probe(client: &PeerClient) -> Result<Probe> {
    let mut said = Probe::default();
    let mut offered = false;
    let read = async {
        // Held open: finishing our half would end the stream.
        let (_tx, mut rx) = client.open(status::PROTOCOL).await?;

        while !(offered && said.env.is_some()) {
            match rx.recv::<Report>().await.map_err(FleetError::Other)? {
                Some(Report::Offers(offers)) => {
                    said.offers = offers;
                    offered = true;
                }
                Some(Report::Env(env)) => said.env = Some(env),
                Some(_) => {}
                None => break,
            }
        }

        Ok::<(), FleetError>(())
    };

    match timeout(PROBE, read).await {
        Ok(Ok(())) | Err(_) => {}
        Ok(Err(e)) => return Err(e),
    }

    Ok(said)
}
