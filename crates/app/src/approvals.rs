//! Pending agent tool approvals and interactive questions surfaced on open sessions.

use beep_proto::{
    AgentOption, AgentQuestion,
    node::agent::{AnswerOption, OptionKind, Question as WireQuestion},
};
use serde::{Deserialize, Serialize};

/// One selectable choice presented for a [`PendingQuestion`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
}

/// An open permission approval or clarifying question waiting for user input on a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingQuestion {
    pub id: String,
    pub text: String,
    pub detail: Option<String>,
    pub options: Vec<QuestionOption>,
    pub allow_free_text: bool,
}

impl From<&AgentOption> for QuestionOption {
    fn from(option: &AgentOption) -> Self {
        let description = if option.allow {
            Some("Allow the requested action".to_owned())
        } else {
            Some("Decline the requested action".to_owned())
        };
        Self {
            id: option.id.clone(),
            label: option.name.clone(),
            description,
        }
    }
}

impl From<AgentOption> for QuestionOption {
    fn from(option: AgentOption) -> Self {
        Self::from(&option)
    }
}

impl From<&AgentQuestion> for PendingQuestion {
    fn from(question: &AgentQuestion) -> Self {
        Self {
            id: question.id.to_string(),
            text: question.text.clone(),
            detail: question
                .detail
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .map(str::to_owned),
            options: question.options.iter().map(QuestionOption::from).collect(),
            // Node `Request::Answer` forwards any non-option text as the user's declining prompt.
            allow_free_text: true,
        }
    }
}

impl From<AgentQuestion> for PendingQuestion {
    fn from(question: AgentQuestion) -> Self {
        Self::from(&question)
    }
}

impl From<&AnswerOption> for QuestionOption {
    fn from(option: &AnswerOption) -> Self {
        let description = match option.kind {
            OptionKind::AllowOnce => Some("Allow this action once".to_owned()),
            OptionKind::AllowAlways => Some("Always allow in this session".to_owned()),
            OptionKind::RejectOnce => Some("Decline this action".to_owned()),
            OptionKind::RejectAlways => Some("Always decline in this session".to_owned()),
            _ => None,
        };
        Self {
            id: option.id.clone(),
            label: option.name.clone(),
            description,
        }
    }
}

impl From<&WireQuestion> for PendingQuestion {
    fn from(question: &WireQuestion) -> Self {
        Self {
            id: question.id.to_string(),
            text: question.text.clone(),
            detail: question
                .detail
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .map(str::to_owned),
            options: question.options.iter().map(QuestionOption::from).collect(),
            allow_free_text: true,
        }
    }
}

impl From<WireQuestion> for PendingQuestion {
    fn from(question: WireQuestion) -> Self {
        Self::from(&question)
    }
}

#[cfg(test)]
#[path = "tests/approvals.rs"]
mod tests;
