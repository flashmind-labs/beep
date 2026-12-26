//! Prompt contents, image validation and steering requests.

use crate::logs::picture::{Picture, image_line};
use agent_client_protocol::{
    UntypedMessage,
    v1::schema::{
        ContentBlock, ImageContent, InitializeResponse, PromptRequest, SessionId, TextContent,
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};
use beep_proto::{ApiError, Upload, check_agent_images};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// The name the node knows its Codex bridge by, which says it steers.
pub(in crate::agents) const CODEX_NAME: &str = "beep-node codex-acp";

/// A message for the agent: its text, then any images.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(in crate::agents) struct Prompt {
    pub(in crate::agents) text: String,
    pub(in crate::agents) images: Vec<Upload>,
    /// Beep's word to the agent that goes with this message, ahead of the
    /// text and apart from it: the text stays what the user typed.
    #[serde(default)]
    pub(in crate::agents) context: Option<String>,
}

impl From<String> for Prompt {
    fn from(text: String) -> Self {
        Self {
            text,
            images: Vec::new(),
            context: None,
        }
    }
}

impl Prompt {
    /// How the transcript shows it: the text, then a line per image by its
    /// key, `[image: image-<key>]`, which the apps ask the node for.
    pub(in crate::agents) fn shown(&self) -> String {
        let mut shown = self.text.clone();

        for image in &self.images {
            if !shown.is_empty() {
                shown.push('\n');
            }
            shown.push_str(&image_line(&image.data));
        }

        shown
    }

    /// Its images, for the transcript's lines to show.
    pub(in crate::agents) fn pictures(&self) -> impl Iterator<Item = Picture> + '_ {
        self.images.iter().map(|image| Picture {
            mime: image.mime.clone(),
            data: image.data.clone(),
        })
    }

    /// A prompt with images, refused when there are too many, they are too
    /// large, or one is not the image it says it is.
    pub(in crate::agents) fn with_images(
        text: String,
        images: Vec<Upload>,
    ) -> Result<Self, String> {
        check_agent_images(&images).map_err(|e| match e {
            ApiError::BadRequest { message } => message,
            other => other.to_string(),
        })?;
        Ok(Self {
            text,
            images,
            context: None,
        })
    }

    /// The bytes it holds, to bound what waits in a queue.
    pub(in crate::agents) fn size(&self) -> usize {
        self.images.iter().fold(self.text.len(), |n, image| {
            n.saturating_add(image.data.len())
        })
    }
}

/// Whether the agent the `initialize` answer describes takes image blocks.
pub(in crate::agents) fn takes_images(initialized: &InitializeResponse) -> bool {
    initialized.agent_capabilities.prompt_capabilities.image
}

/// How an agent takes a steer while a turn runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::agents) enum Steering {
    /// It cannot: the session cancels the turn at a tool boundary and sends
    /// the steer as the next prompt.
    #[default]
    None,
    /// `_session/steering`, leaving an idle session's input with us.
    Method,
    /// Another `session/prompt`, which supersedes the running prompt and
    /// leaves background commands and subagents running (`agy acp` 1.5+).
    Prompt,
}

/// How the agent the `initialize` answer describes takes a steer. Only
/// `_session/steering` versions with the host-owned idle fallback are used,
/// since older adapters may start a detached turn when the running prompt
/// just ended.
pub(in crate::agents) fn steering_mode(initialized: &InitializeResponse) -> Steering {
    let Some(agent) = initialized.agent_info.as_ref() else {
        return Steering::None;
    };
    let Some(version) = parse_version(&agent.version) else {
        return Steering::None;
    };

    if agent.name == "Antigravity ACP Server" && version >= (1, 5, 0) {
        return Steering::Prompt;
    }

    if !steering_says(initialized, "supported") {
        return Steering::None;
    }

    let minimum = match agent.name.as_str() {
        "@agentclientprotocol/codex-acp" => (2, 4, 0),
        "@agentclientprotocol/claude-agent-acp" => (0, 65, 0),
        "flsh" => (0, 2, 14),
        "pi-acp" => (0, 0, 34),
        CODEX_NAME => (0, 0, 0),
        _ => return Steering::None,
    };

    if version >= minimum {
        Steering::Method
    } else {
        Steering::None
    }
}

/// Whether the agent answers a cancelled `_session/steering` it still holds
/// at once, without injecting it. Others may hold it until their tool call
/// ends and inject it all the same.
pub(in crate::agents) fn gives_steers_back(initialized: &InitializeResponse) -> bool {
    steering_says(initialized, "cancel")
}

fn steering_says(initialized: &InitializeResponse, ability: &str) -> bool {
    initialized
        .meta
        .as_ref()
        .and_then(|meta| meta.get("steering"))
        .is_some_and(|steering| steering[ability] == true)
}

fn parse_version(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.split('.');
    let parsed = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(parsed)
}

/// Inject into the running turn, leaving an idle session's input with us.
pub(in crate::agents) fn steering(
    session: &SessionId,
    input: &Prompt,
) -> Result<UntypedMessage, agent_client_protocol::Error> {
    let request = prompt(session, input, None);
    UntypedMessage::new(
        "_session/steering",
        json!({
            "sessionId": session,
            "prompt": request.prompt,
            "_meta": {"steering": {"idleBehavior": "promptRequired"}},
        }),
    )
}

#[derive(Debug, Deserialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub(in crate::agents) enum SteeringOutcome {
    Injected,
    PromptRequired,
    Failed,
}

/// `session/prompt` with `brief` and the prompt's own context (Beep's word to
/// the agent, each tagged) and the text first, then each image as an image block. Only images go when there is
/// no text.
pub(in crate::agents) fn prompt(
    session: &SessionId,
    prompt: &Prompt,
    brief: Option<&str>,
) -> PromptRequest {
    let mut blocks = Vec::with_capacity(3 + prompt.images.len());

    for context in brief.into_iter().chain(prompt.context.as_deref()) {
        blocks.push(ContentBlock::Text(TextContent::new(crate::tags::context(
            context,
        ))));
    }

    if !prompt.text.is_empty() || prompt.images.is_empty() {
        blocks.push(ContentBlock::Text(TextContent::new(prompt.text.as_str())));
    }
    for image in &prompt.images {
        blocks.push(ContentBlock::Image(ImageContent::new(
            STANDARD.encode(&image.data),
            image.mime.as_str(),
        )));
    }

    PromptRequest::new(session.clone(), blocks)
}

#[cfg(test)]
#[path = "../../tests/agents_acp_prompt.rs"]
mod tests;
