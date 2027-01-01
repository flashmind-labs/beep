//! ACP requests and bounded adapter transport.

pub(in crate::agents) mod bridge;
mod elicitation;
mod permissions;
mod prompt;
mod session;
mod tasks;
mod transport;

pub(super) use elicitation::{Answer, Fields, Form};
pub(super) use permissions::{allow_option, cancelled, plan_of, selected};
pub(super) use prompt::{Prompt, Steering, SteeringOutcome, prompt, steering};
pub(super) use session::{
    Capabilities, MAX_MODELS, ModelSwitch, Offered, PLAN_MODE, ResumeMethod, SystemPromptFormat,
    authenticate, error_message, initialize, initialized, new_session, offers, resume_session,
    session_created, set_effort, set_fast, startup_banner, switch_model, wire_name,
};
pub(super) use tasks::{AsyncTask, async_task, stop_task};
pub(super) use transport::transport;
