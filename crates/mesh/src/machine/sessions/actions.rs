use super::{
    ADOPT_TIMEOUT, DIFF_TIMEOUT, NodeWork, READ_TIMEOUT, REPORT_TIMEOUT, REVIEW_TIMEOUT, Reading,
    Sessions, UPDATE_TIMEOUT, ask, hinted, once, work_reply,
};
use crate::{
    MeshError, PeerClient,
    machine::{said, unexpected},
};
use beep_proto::SessionId;
use beep_proto::{
    WorkDiff,
    node::{
        agent::{AgentCommand, DiffAsk, ReviewOrder, ReviewRun, SessionsReply, SessionsRequest},
        harness::HarnessReport,
    },
};
use iroh::EndpointId;

/// The commands and skills the running session `session` offers on the
/// node; none when it is not running or the agent reports none.
pub async fn commands(
    node: &PeerClient,
    session: &SessionId,
) -> Result<NodeWork<Vec<AgentCommand>>, MeshError> {
    let request = SessionsRequest::Commands {
        session: session.clone(),
    };
    work_reply!(once(node, request).await?, SessionsReply::Commands { commands } => commands)
}

/// Starts a temporary reviewer on the node as `order` says; it refuses one
/// over the limits, or an agent it does not have.
pub async fn start_review(
    node: &PeerClient,
    order: ReviewOrder,
) -> Result<NodeWork<ReviewRun>, MeshError> {
    let request = SessionsRequest::StartReview { order };
    let reply = hinted(
        node.sessions(request, Reading::Once, REVIEW_TIMEOUT).await,
        "review",
    )?;
    work_reply!(reply, SessionsReply::Review { run } => run)
}

/// How the review `id` on the node stands.
pub async fn review(node: &PeerClient, id: &SessionId) -> Result<NodeWork<ReviewRun>, MeshError> {
    let request = SessionsRequest::Review { id: id.clone() };
    work_reply!(ask(node, request).await?, SessionsReply::Review { run } => run)
}

/// The reviews of the session `session`'s work on the node, oldest first;
/// none from a node from before reviews.
pub async fn reviews(node: &PeerClient, session: &SessionId) -> Result<Vec<ReviewRun>, MeshError> {
    let request = SessionsRequest::Reviews {
        session: session.clone(),
    };

    match ask(node, request).await? {
        SessionsReply::Reviews { runs } => Ok(runs),
        SessionsReply::Error { .. } => Ok(Vec::new()),
        other => Err(unexpected(&other)),
    }
}

/// Deletes the ended session `session` of `agent` from the node; it refuses
/// one that runs, and a harness it cannot edit.
pub async fn delete_session(
    node: &PeerClient,
    agent: &str,
    session: &SessionId,
) -> Result<NodeWork<()>, MeshError> {
    let request = SessionsRequest::DeleteSession {
        agent: agent.to_owned(),
        session: session.clone(),
    };
    let reply = hinted(once(node, request).await, "delete sessions")?;
    work_reply!(reply, SessionsReply::Deleted {} => ())
}

/// What changed in the checkout `ask.root` on the node.
pub async fn diff(node: &PeerClient, ask_for: DiffAsk) -> Result<NodeWork<WorkDiff>, MeshError> {
    let reply = node
        .sessions(
            SessionsRequest::Diff { ask: ask_for },
            Reading::Followed,
            DIFF_TIMEOUT,
        )
        .await?;
    work_reply!(reply, SessionsReply::Diff { diff } => diff)
}

/// What the node finds of each harness; `None` from a node too old to say.
pub async fn harnesses<S: Sessions + ?Sized>(
    node: &S,
    refresh: bool,
) -> Result<Option<HarnessReport>, MeshError> {
    harness_reply(
        node.sessions(
            SessionsRequest::Harnesses { refresh },
            Reading::Once,
            REPORT_TIMEOUT,
        )
        .await,
    )
}

/// Installs or updates `agent` on the node; `None` from a node too old to.
pub async fn update_harness<S: Sessions + ?Sized>(
    node: &S,
    agent: &str,
) -> Result<Option<HarnessReport>, MeshError> {
    let request = SessionsRequest::UpdateHarness {
        agent: agent.to_owned(),
    };
    harness_reply(node.sessions(request, Reading::Once, UPDATE_TIMEOUT).await)
}

/// Installs the ACP adapters the node's agents lack now; `false` from a
/// node too old to.
pub async fn install_adapters(node: &PeerClient) -> Result<bool, MeshError> {
    match node
        .sessions(
            SessionsRequest::InstallAdapters {},
            Reading::Once,
            READ_TIMEOUT,
        )
        .await
    {
        Ok(SessionsReply::AdaptersInstalling {}) => Ok(true),
        Ok(SessionsReply::Error { message }) if message.starts_with("this node does not serve") => {
            Ok(false)
        }
        Ok(SessionsReply::Error { message }) => Err(said(message)),
        Ok(other) => Err(unexpected(&other)),
        // A node from before it cannot read the request and closes the stream.
        Err(MeshError::Link(_)) => Ok(false),
        Err(e) => Err(e),
    }
}

fn harness_reply(
    reply: Result<SessionsReply, MeshError>,
) -> Result<Option<HarnessReport>, MeshError> {
    match reply {
        Ok(SessionsReply::Harnesses { report }) => Ok(Some(report)),
        // A node from before harnesses says it does not serve them.
        Ok(SessionsReply::Error { message }) if message.starts_with("this node does not serve") => {
            Ok(None)
        }
        Ok(SessionsReply::Error { message }) => Err(said(message)),
        Ok(other) => Err(unexpected(&other)),
        // A node from before harnesses closes the stream.
        Err(MeshError::Link(e)) => {
            tracing::debug!("node did not report its harnesses; error={e:#}");
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// Has the node of the live session `manager` make the running session
/// `session` of `machine` (the node's own when `None`) its child.
pub async fn adopt_session(
    node: &PeerClient,
    manager: &SessionId,
    session: &SessionId,
    machine: Option<EndpointId>,
) -> Result<NodeWork<()>, MeshError> {
    let request = SessionsRequest::AdoptSession {
        manager: manager.clone(),
        session: session.clone(),
        machine,
    };
    let reply = hinted(
        node.sessions(request, Reading::Once, ADOPT_TIMEOUT).await,
        "give sessions to a manager",
    )?;
    work_reply!(reply, SessionsReply::Adopted {} => ())
}

/// Moves a closed session to another working folder.
pub async fn relocate_session(
    node: &PeerClient,
    agent: &str,
    session: &SessionId,
    folder: &str,
) -> Result<NodeWork<()>, MeshError> {
    let reply = hinted(
        ask(
            node,
            SessionsRequest::RelocateSession {
                agent: agent.to_owned(),
                session: session.clone(),
                folder: folder.to_owned(),
            },
        )
        .await,
        "move sessions between projects",
    )?;
    work_reply!(reply, SessionsReply::Deleted {} => ())
}
