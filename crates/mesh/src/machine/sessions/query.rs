use super::{MODELS_TIMEOUT, Reading, Sessions, ask, hinted, once, query_reply};
use crate::{
    MeshError, PeerClient,
    machine::{said, unexpected},
};
use beep_proto::SessionId;
use beep_proto::node::agent::{
    Detail, Entry, ExternalAsk, ExternalSession, HistoryCursor, LiveStatus, ModelList,
    SessionFolder, SessionInfo, SessionPage, SessionsReply, SessionsRequest, Steer, TimelineTurn,
};

/// Every agent session on the node.
pub async fn list<S: Sessions + ?Sized>(node: &S) -> Result<Vec<SessionInfo>, MeshError> {
    query_reply!(ask(node, SessionsRequest::List {}).await?, SessionsReply::Sessions { sessions } => sessions)
}

/// `list` with the running reviewers that have a parent. A node from
/// before `ListAll` closes the stream, and gives `list` instead.
pub async fn list_all<S: Sessions + ?Sized>(node: &S) -> Result<Vec<SessionInfo>, MeshError> {
    match ask(node, SessionsRequest::ListAll {}).await {
        Ok(reply) => query_reply!(reply, SessionsReply::Sessions { sessions } => sessions),
        Err(MeshError::Link(_)) => list(node).await,
        Err(e) => Err(e),
    }
}

/// One page of a session's transcript, with whether it reaches entry 0.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptPage {
    pub entries: Vec<Entry>,
    pub earlier: u32,
    pub at_start: bool,
}

/// The last `last` transcript entries of `session` and how many came before them.
pub async fn transcript(
    node: &PeerClient,
    session: &SessionId,
    last: u32,
    thoughts: bool,
) -> Result<(Vec<Entry>, u32), MeshError> {
    let page = transcript_before(node, session, last, thoughts, None, Detail::Full, 0).await?;
    Ok((page.entries, page.earlier))
}

/// As `transcript`, the `last` entries before entry `before` when given. A
/// node from before `before` answers with the last entries: an answer whose
/// `earlier` plus entries (thoughts kept) does not end at `before` is that.
///
/// `call` is the hash of a call the page must hold, 0 for any: a node whose
/// entries moved answers with the page that holds it, numbered as asked.
pub async fn transcript_before(
    node: &PeerClient,
    session: &SessionId,
    last: u32,
    thoughts: bool,
    before: Option<u64>,
    detail: Detail,
    call: u32,
) -> Result<TranscriptPage, MeshError> {
    let request = SessionsRequest::Transcript {
        session: session.clone(),
        last,
        thoughts,
        before,
        detail,
        call,
    };
    query_reply!(
        once(node, request).await?,
        SessionsReply::Transcript {
            entries,
            earlier,
            at_start,
        } => TranscriptPage {
            entries,
            earlier,
            at_start,
        }
    )
}

/// Sessions of `agent` started outside Beep, newest first: at most `limit`,
/// or only `only`. A list is followed; one session is looked up once.
pub async fn external<S: Sessions + ?Sized>(
    node: &S,
    agent: &str,
    limit: u32,
    only: Option<SessionId>,
) -> Result<Vec<ExternalSession>, MeshError> {
    let reading = match only {
        Some(_) => Reading::Once,
        None => Reading::Followed,
    };
    let request = SessionsRequest::External {
        agent: agent.to_owned(),
        limit,
        session: only,
    };
    let reply = node.sessions(request, reading, super::READ_TIMEOUT).await;
    external_reply(hinted(reply, "list them")?)
}

/// The sessions `asks` started outside Beep, each looked up once; `None`
/// from a node from before the question, which the caller asks one by one.
pub async fn external_named(
    node: &PeerClient,
    asks: Vec<ExternalAsk>,
) -> Result<Option<Vec<ExternalSession>>, MeshError> {
    match once(node, SessionsRequest::ExternalNamed { sessions: asks }).await {
        Ok(reply) => external_reply(reply).map(Some),
        // A node from before it cannot read the request and closes the stream.
        Err(MeshError::Link(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The sessions coding agents ran in `folders` or below, newest first.
pub async fn in_folders<S: Sessions + ?Sized>(
    node: &S,
    folders: Vec<String>,
    limit: u32,
) -> Result<Vec<ExternalSession>, MeshError> {
    external_reply(hinted(
        ask(node, SessionsRequest::InFolders { folders, limit }).await,
        "list them",
    )?)
}

fn external_reply(reply: SessionsReply) -> Result<Vec<ExternalSession>, MeshError> {
    query_reply!(reply, SessionsReply::External { sessions } => sessions)
}

/// One metadata page, or `None` when the node does not support pagination.
pub async fn in_folders_page<S: Sessions + ?Sized>(
    node: &S,
    folders: Vec<String>,
    limit: u32,
    before: Option<HistoryCursor>,
) -> Result<Option<SessionPage>, MeshError> {
    match once(
        node,
        SessionsRequest::InFoldersPage {
            folders,
            limit,
            before,
        },
    )
    .await
    {
        Ok(reply) => query_reply!(reply, SessionsReply::SessionPage { page } => Some(page)),
        Err(MeshError::Link(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// How Claude Code session `session`, started outside Beep, does now, after
/// queuing `steer` for its next hook when given.
pub async fn live<S: Sessions + ?Sized>(
    node: &S,
    session: &SessionId,
    steer: Option<Steer>,
) -> Result<LiveStatus, MeshError> {
    let session = session.clone();
    let request = match steer {
        Some(steer) => SessionsRequest::Steer { session, steer },
        None => SessionsRequest::Live { session },
    };
    query_reply!(hinted(ask(node, request).await, "for live status")?, SessionsReply::Live { status } => *status)
}

/// The git checkouts coding agents worked in on the node, newest first.
pub async fn found_folders<S: Sessions + ?Sized>(
    node: &S,
    limit: u32,
) -> Result<Vec<SessionFolder>, MeshError> {
    let reply = hinted(
        once(node, SessionsRequest::Folders { limit }).await,
        "find them",
    )?;
    query_reply!(reply, SessionsReply::Folders { folders } => folders)
}

/// The models `agent` can run on the node. Link failures remain errors so
/// callers can retry rather than treating them as a fixed model.
pub async fn models<S: Sessions + ?Sized>(node: &S, agent: &str) -> Result<ModelList, MeshError> {
    let request = SessionsRequest::Models {
        agent: agent.to_owned(),
    };
    let reply = node
        .sessions(request, Reading::Once, MODELS_TIMEOUT)
        .await?;
    query_reply!(reply, SessionsReply::Models { models } => models)
}

/// Dated session turns on the node (`since <= at < before`), newest first,
/// capped at `limit`. Returns `Ok(None)` when the node is older than `Timeline`.
/// The members of the family of `session` on this node, whether some were
/// cut, and their turns; `None` when it does not know the request.
pub async fn family<S: Sessions + ?Sized>(
    node: &S,
    session: SessionId,
) -> Result<Option<(Vec<SessionInfo>, bool, Vec<TimelineTurn>)>, MeshError> {
    match once(node, SessionsRequest::Family { session }).await {
        Ok(SessionsReply::Family {
            agents,
            more,
            turns,
        }) => Ok(Some((agents, more, turns))),
        Err(MeshError::Link(_)) => Ok(None),
        Ok(SessionsReply::Error { message }) => Err(said(message)),
        Ok(other) => Err(unexpected(&other)),
        Err(error) => Err(error),
    }
}

/// A page of the node's turn log; `None` when it does not know the request.
pub async fn timeline<S: Sessions + ?Sized>(
    node: &S,
    before: Option<u64>,
    since: Option<u64>,
    limit: u32,
) -> Result<Option<(Vec<TimelineTurn>, bool)>, MeshError> {
    let request = SessionsRequest::Timeline {
        before,
        since,
        limit,
    };

    match once(node, request).await {
        Ok(SessionsReply::Timeline { turns, more }) => Ok(Some((turns, more))),
        Err(MeshError::Link(_)) => Ok(None),
        Ok(SessionsReply::Error { message }) => Err(said(message)),
        Ok(other) => Err(unexpected(&other)),
        Err(error) => Err(error),
    }
}
