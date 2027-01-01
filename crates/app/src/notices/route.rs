//! What each notice a machine of the mesh sends does to the tray and the
//! windows, and when it shows as a macOS notification.

use crate::{
    App, HostEvent, Notice,
    agents::outbox,
    agents::overlay::overlaid_chats,
    beep::state::Prefs,
    error::Result,
    fleet::Fleet,
    fleet::{alerts::Direct, session_mirror::SessionMirror},
    notes::{self, Note},
    targets::CenterTarget,
};
use beep_fleet::Read;
use beep_mesh::machine::listing::Host;
use beep_proto::AgentNoticeKey;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{sync::mpsc, time::sleep_until};

/// What a click or a button on a notification asks for, which `follow_actions`
/// carries out.
pub enum Action {
    Open(CenterTarget),
    Answer(AgentNoticeKey, bool),
    UpdateNodes,
}

/// The reply that picks the agent's allow-once or reject-once option.
pub(crate) fn agent_reply(allow: bool) -> &'static str {
    if allow { "allow" } else { "deny" }
}

/// How long after a machine's stream opens its news waits for the reads of the other apps. What
/// a machine sends first may be news it held while this app was away, such as a phone in the
/// background, and another app may have read it meanwhile.
const SETTLE: Duration = Duration::from_secs(5);

/// Carries out what a notification's button asked for. A click opens at once; an answer goes to
/// its machine on its own task, so a slow machine holds up no other click. A failure shows as
/// another notification, since nothing else is on screen; one already answered elsewhere only
/// goes to the log.
pub async fn follow_actions(app: App, mut actions: mpsc::UnboundedReceiver<Action>) {
    while let Some(action) = actions.recv().await {
        match action {
            Action::Open(CenterTarget::Link(url)) => {
                if let Err(e) = crate::settings::app::open_link(&app, None, url) {
                    log::warn!("opening a link from a notification: {e}");
                }
            }
            Action::Open(target) => app.tell(HostEvent::OpenCenter(target)),
            Action::Answer(key, allow) => {
                let app = app.clone();

                tokio::spawn(async move {
                    if let Err(e) = answer_agent(&app, key, allow).await {
                        log::warn!("answering from a notification: {e}");
                        tell(
                            &app,
                            Notice::text("Beep could not send your answer", &e.to_string()),
                        );
                    }
                });
            }
            #[cfg(desktop)]
            Action::UpdateNodes => {
                tokio::spawn(crate::machines::node_updates::update_behind(app.clone()));
            }
            #[cfg(mobile)]
            Action::UpdateNodes => {}
        }
    }
}

/// Answers the question `key` names on the machine of the mesh that asked
/// it, as Allow or Deny on its notification do. The machine refuses an
/// answer to a question the session no longer asks, as a conflict.
pub async fn answer_agent(app: &App, key: AgentNoticeKey, allow: bool) -> Result<()> {
    let fleet = app.state::<Arc<Fleet>>().inner().clone();
    outbox::answer(app, &fleet, "", &key, agent_reply(allow).to_owned()).await
}

/// Routes what the machines of the mesh send.
pub async fn serve(app: App, mut direct: mpsc::Receiver<Direct>) {
    let mut settle = Instant::now();

    while let Some(direct) = direct.recv().await {
        match direct {
            Direct::Notice { notice, allow_deny } => {
                match notice.session_id.parse::<AgentNoticeKey>() {
                    Ok(key) => agent_notice(&app, &key, *notice, allow_deny, settle),
                    Err(_) => log::debug!("a machine sent a notice for no agent session"),
                }
            }
            Direct::Presence { machine, sessions } => {
                let fleet = app.state::<Arc<Fleet>>();
                let host = Host {
                    id: machine.to_string(),
                    name: fleet.name_of(machine),
                };
                app.state::<Arc<SessionMirror>>()
                    .presence(machine, host, sessions);
            }
            // A build: the bell keeps it, and the first machine to tell
            // it shows it.
            Direct::Run(news) => {
                if let Some(note) = notes::run_ended(&app, &news) {
                    let body = format!("{}: {}", note.source, note.text);
                    show_new(&app, note, body, settle);
                }
            }
            Direct::Phone { machine, device } => {
                let on = app.state::<Arc<Fleet>>().name_of(machine);
                let body = format!("{} on {on}", device.name);
                tell(&app, Notice::text("Phone connected", &body));
            }
            // Connected again: what waits on the user may have changed
            // meanwhile.
            Direct::Connected => {
                settle = Instant::now() + SETTLE;
                let _ = crate::store::on_screen::emit_latest(&app, "reconnected", ());
            }
        }
    }
}

/// Shows an unread `note` that has a target as a notification with `body`, which opens the
/// target when clicked.
pub fn show_new(app: &App, note: Note, body: String, settle: Instant) {
    if note.read {
        return;
    }

    let Some(target) = note.target.clone() else {
        return;
    };
    let read = note.mark();
    show_unread(app, read, settle, move |app| {
        tell(app, Notice::opening(&note.title, &body, target));
    });
}

/// A coding agent asked something or finished a turn. The bell keeps it, and the notice shows
/// unless agent notices are off, the session is on screen or any app read it.
/// A child's finished turn tells nothing, but a reviewer's means its review is in.
/// A question Allow and Deny cannot answer only opens its chat.
fn agent_notice(
    app: &App,
    key: &AgentNoticeKey,
    notice: beep_proto::Notice,
    allow_deny: bool,
    settle: Instant,
) {
    let rows = app.state::<Arc<SessionMirror>>().current();
    let link = rows.link(&key.machine_id, &key.session);
    let reviewer = link.is_some_and(|link| link.reviewer);

    // A released independent child is a chat of its own, and tells as one.
    let child = link.is_some_and(|link| link.has_parent())
        && !overlaid_chats(app, &app.state::<Arc<Fleet>>(), &rows)
            .iter()
            .any(|chat| chat.machine_id == key.machine_id && chat.id == key.session);

    if key.question.is_none() && !reviewer && child {
        return;
    }

    let looked_at = (app.facts().looking_at)();
    let on_screen: Vec<&str> = looked_at.iter().map(String::as_str).collect();

    let shown = app
        .state::<crate::agents::kept_transcripts::AgentsShown>()
        .shows(&on_screen, key, Instant::now());
    let unread = notes::agent_notice(app, key, &notice, allow_deny, shown, reviewer);

    if !app.state::<Prefs>().agent_notices() || shown {
        return;
    }

    if let Some(read) = unread {
        show_unread(app, read, settle, move |app| {
            tell(app, Notice::agent(&notice, allow_deny, reviewer))
        });
    }
}

/// Runs `show` for the note `read` names now, or at `settle` if no app read it by then.
fn show_unread(app: &App, read: Read, settle: Instant, show: impl FnOnce(&App) + Send + 'static) {
    if Instant::now() >= settle {
        show(app);
        return;
    }

    let app = app.clone();
    tokio::spawn(async move {
        sleep_until(settle.into()).await;

        if notes::still_unread(&app, &read) {
            show(&app);
        }
    });
}

/// Asks the host to show `notice`.
fn tell(app: &App, notice: Notice) {
    app.tell(HostEvent::Notify(notice));
}
