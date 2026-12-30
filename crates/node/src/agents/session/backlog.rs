//! The prompts a session holds for its agent.

use crate::agents::acp::Prompt;
use agent_client_protocol::RequestCancellationHandle;
use beep_proto::MAX_AGENT_IMAGES_TOTAL;
use std::collections::VecDeque;
use tokio::sync::oneshot;

/// Why a steer cannot be taken back.
const DELIVERED: &str = "The agent already has this message.";
/// Why none is, when the agent took one since the user looked.
const MOVED_ON: &str = "The agent took a queued message meanwhile. Try again.";

/// The prompts a session holds for its agent: the ones queued behind the turn, the
/// steers that go first, and the one steer the adapter is answering now. The actor
/// is the one writer; every reader of "what waits" asks here.
#[derive(Default)]
pub(super) struct Backlog {
    /// Prompts waiting for the agent to be free, the first prompt among them.
    queued: VecDeque<Prompt>,
    /// Messages for the running turn, sent once its tool call finishes.
    steers: VecDeque<Prompt>,
    /// The steer sent with `_session/steering`, until the adapter answers.
    steering: Option<PendingSteer>,
}

pub(super) struct PendingSteer {
    pub(super) prompt: Prompt,
    pub(super) shown: bool,
    /// The user took it back while the adapter still held it: it is not
    /// waiting, and goes nowhere if the adapter hands it back.
    pub(super) dropped: bool,
    /// Asks the agent to give it back, when the agent can.
    pub(super) cancel: Option<RequestCancellationHandle>,
    /// The user's order to take the steers back, until the agent answers.
    pub(super) taking_back: Option<TakingBack>,
}

/// Steers the user takes back while the agent holds the first of them.
pub(super) struct TakingBack {
    /// Those behind it, which wait again when the agent kept the first.
    behind: VecDeque<Prompt>,
    done: oneshot::Sender<Result<(), String>>,
}

impl Backlog {
    pub(super) fn new(queued: impl IntoIterator<Item = Prompt>) -> Self {
        Self {
            queued: queued.into_iter().collect(),
            ..Self::default()
        }
    }

    /// Adds a prompt behind the others, or a steer behind the steers.
    pub(super) fn push(&mut self, prompt: Prompt, steer: bool) {
        if steer {
            self.steers.push_back(prompt);
        } else {
            self.queued.push_back(prompt);
        }
    }

    /// Puts a prompt first among the queued ones.
    pub(super) fn push_front(&mut self, prompt: Prompt) {
        self.queued.push_front(prompt);
    }

    /// Prepends `history` to the first queued prompt's context, returning it if no prompt is queued.
    pub(super) fn prepend_context(&mut self, history: String) -> Option<String> {
        let prompt = self.queued.front_mut()?;
        prompt.context = Some(match prompt.context.take() {
            Some(existing) => format!("{history}\n{existing}"),
            None => history,
        });
        None
    }

    pub(super) fn push_front_steer(&mut self, prompt: Prompt) {
        self.steers.push_front(prompt);
    }

    pub(super) fn pop_steer(&mut self) -> Option<Prompt> {
        self.steers.pop_front()
    }

    /// The waiting steers merged as one prompt, up to the per-prompt image limits.
    pub(super) fn take_steers(&mut self) -> Option<Prompt> {
        take_steers(&mut self.steers)
    }

    /// Records the steer the adapter is now answering, and what asks for it back.
    pub(super) fn begin_steer(
        &mut self,
        prompt: Prompt,
        cancel: Option<RequestCancellationHandle>,
    ) {
        self.steering = Some(PendingSteer {
            prompt,
            shown: false,
            dropped: false,
            cancel,
            taking_back: None,
        });
    }

    pub(super) fn take_steering(&mut self) -> Option<PendingSteer> {
        self.steering.take()
    }

    pub(super) fn steering(&self) -> Option<&PendingSteer> {
        self.steering.as_ref()
    }

    pub(super) fn steering_mut(&mut self) -> Option<&mut PendingSteer> {
        self.steering.as_mut()
    }

    pub(super) fn is_steering(&self) -> bool {
        self.steering.is_some()
    }

    pub(super) fn steers_empty(&self) -> bool {
        self.steers.is_empty()
    }

    pub(super) fn has_prompts(&self) -> bool {
        !(self.queued.is_empty() && self.steers.is_empty())
    }

    /// What waits, in the order the state shows it: the steer the adapter
    /// holds (unless the user took it back), the steers, then the queue.
    pub(super) fn prompts(&self) -> impl Iterator<Item = &Prompt> {
        self.steers_held().chain(&self.queued)
    }

    fn steers_held(&self) -> impl Iterator<Item = &Prompt> {
        self.steering
            .iter()
            .filter(|steer| !steer.dropped)
            .map(|steer| &steer.prompt)
            .chain(&self.steers)
    }

    /// Prompts and steers waiting, as the state counts them.
    pub(super) fn waiting(&self) -> u32 {
        u32::try_from(self.prompts().count()).unwrap_or(u32::MAX)
    }

    pub(super) fn messages(&self) -> Vec<String> {
        self.prompts().map(listed).collect()
    }

    /// The next prompt to send: the steers waiting, as one, ahead of the queue.
    pub(super) fn next(&mut self) -> Option<Prompt> {
        take_steers(&mut self.steers).or_else(|| self.queued.pop_front())
    }

    /// Takes the steers back for the user and answers `done`: at once, or in
    /// `taken_back` when the agent holds one and is asked for it. Refused, with
    /// every steer left as it was, when the agent has one for good: the app
    /// sends all but one again, so one it saw `waiting` must not be gone.
    pub(super) fn take_back(
        &mut self,
        waiting: &[String],
        done: oneshot::Sender<Result<(), String>>,
    ) -> Result<(), agent_client_protocol::Error> {
        let mut held: Vec<String> = self.steers_held().map(listed).collect();
        let all_wait = held.is_empty()
            || waiting.iter().all(|seen| {
                let at = held.iter().position(|text| text == seen);
                at.map(|at| held.swap_remove(at)).is_some()
            });
        let taking = self
            .steering
            .as_ref()
            .is_some_and(|steer| steer.taking_back.is_some());
        if taking || !all_wait {
            let _ = done.send(Err(MOVED_ON.to_owned()));
            return Ok(());
        }

        let Some(steer) = &mut self.steering else {
            let taken = if self.steers.is_empty() {
                Err(DELIVERED.to_owned())
            } else {
                Ok(())
            };
            self.steers.clear();
            let _ = done.send(taken);
            return Ok(());
        };

        let Some(cancel) = steer.cancel.as_ref().filter(|_| !steer.shown) else {
            let _ = done.send(Err(DELIVERED.to_owned()));
            return Ok(());
        };

        cancel.cancel()?;
        steer.dropped = true;
        steer.taking_back = Some(TakingBack {
            behind: std::mem::take(&mut self.steers),
            done,
        });
        Ok(())
    }

    /// The agent answered for the `steer` being taken back. Those behind it
    /// wait again when it was delivered. When nobody waits for the answer any
    /// more, the user was told it failed: then `steer` waits again too.
    pub(super) fn taken_back(&mut self, steer: &mut PendingSteer) {
        let Some(TakingBack { behind, done }) = steer.taking_back.take() else {
            return;
        };

        let answer = if steer.shown {
            Err(DELIVERED.to_owned())
        } else {
            Ok(())
        };
        let taken = answer.is_ok();
        let heard = done.send(answer).is_ok();
        if taken && heard {
            return;
        }

        steer.dropped = false;
        for prompt in behind.into_iter().rev() {
            self.steers.push_front(prompt);
        }
    }

    /// A user stop keeps the steers: they go as the next prompt. Any other stop
    /// drops them, in flight or not. A cancel already sent for a steer
    /// (`Stopping::Steer`) cannot be taken back; the turn ends.
    pub(super) fn cancel(&mut self, by_user: bool) {
        self.queued.clear();

        if by_user {
            return;
        }

        self.steers.clear();
        if let Some(steer) = &mut self.steering {
            steer.dropped = true;
            if let Some(taking) = &mut steer.taking_back {
                taking.behind.clear();
            }
        }
    }

    /// Everything that waits, in the order of `prompts`, for the session to
    /// carry on with. A steer the transcript shows reached the agent.
    pub(super) fn drain(&mut self) -> impl Iterator<Item = Prompt> {
        let (sent, behind) = match self.steering.take() {
            Some(steer) => (
                (!steer.dropped && !steer.shown).then_some(steer.prompt),
                steer
                    .taking_back
                    .map(|taking| taking.behind)
                    .unwrap_or_default(),
            ),
            None => (None, VecDeque::new()),
        };

        sent.into_iter()
            .chain(behind)
            .chain(self.steers.drain(..))
            .chain(self.queued.drain(..))
    }
}

/// A prompt as the state lists it: its words, then a line for each image.
fn listed(prompt: &Prompt) -> String {
    let mut text = prompt.text.clone();

    for image in &prompt.images {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("[Image: {}]", image.name));
    }

    text
}

/// The steers waiting, as one prompt: their words in order and their
/// images, as many as one prompt takes. The rest wait for the next.
fn take_steers(steers: &mut VecDeque<Prompt>) -> Option<Prompt> {
    let mut merged = steers.pop_front()?;

    while let Some(next) = steers.front() {
        let bytes = merged
            .images
            .iter()
            .chain(&next.images)
            .fold(0usize, |n, image| n.saturating_add(image.data.len()));
        if bytes > MAX_AGENT_IMAGES_TOTAL {
            break;
        }

        let Some(next) = steers.pop_front() else {
            break;
        };
        if merged.text.is_empty() {
            merged.text = next.text;
        } else if !next.text.is_empty() {
            merged.text = format!("{}\n\n{}", merged.text, next.text);
        }
        merged.images.extend(next.images);
        merged.context = match (merged.context.take(), next.context) {
            (Some(first), Some(second)) => Some(format!("{first}\n{second}")),
            (first, second) => first.or(second),
        };
    }

    Some(merged)
}
