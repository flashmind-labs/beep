//! The app as the backend sees it: what it holds, where it keeps files, and its
//! open windows.

use super::{
    Answer, HostEvent,
    view::{Listeners, Sink, View},
};
use crate::{
    disk::lock,
    error::{DesktopError, Result},
};
use beep_proto::node::desktop::Permissions;
use serde::Serialize;
use serde_json::Value;
use std::{
    any::{Any, TypeId, type_name},
    collections::{BTreeMap, HashMap},
    ops::Deref,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::mpsc;

/// The folders the app keeps its files in.
pub struct Dirs {
    pub data: PathBuf,
    pub cache: PathBuf,
    /// The user's home folder. `skill_reveal` trusts it: the note a mesh machine sends
    /// names a folder under it, and only there is one shown.
    pub home: PathBuf,
}

/// What only the host can tell of this computer. Each function is read at every call.
pub struct HostFacts {
    /// The app's version.
    pub version: String,
    /// The computer's name, which it has in a mesh and joins one under.
    pub name: Arc<dyn Fn() -> String + Send + Sync>,
    /// Whether the app starts at login.
    pub autostart: Box<dyn Fn() -> bool + Send + Sync>,
    /// What macOS grants the app.
    pub permissions: fn() -> Permissions,
    /// The Downloads folder, where saves go when none was picked; `None` when there is none.
    pub downloads: Box<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    /// The labels of the windows the user looks at, which hold no notice back for what they
    /// show.
    pub looking_at: Box<dyn Fn() -> Vec<String> + Send + Sync>,
}

/// The app, cheap to clone.
#[derive(Clone)]
pub struct App(Arc<Inner>);

/// An `App` that does not keep it alive, for what the app itself holds.
#[derive(Clone)]
pub(crate) struct WeakApp(Weak<Inner>);

impl WeakApp {
    pub(crate) fn upgrade(&self) -> Option<App> {
        self.0.upgrade().map(App)
    }
}

struct Inner {
    dirs: Dirs,
    facts: HostFacts,
    host: mpsc::UnboundedSender<HostEvent>,
    states: Mutex<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>,
    views: Mutex<BTreeMap<String, View>>,
    listeners: Arc<Listeners>,
}

/// A value the app holds.
pub struct State<T>(Arc<T>);

impl<T> State<T> {
    pub fn inner(&self) -> &T {
        &self.0
    }
}

impl<T> Deref for State<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl App {
    pub fn new(dirs: Dirs, facts: HostFacts, host: mpsc::UnboundedSender<HostEvent>) -> Self {
        Self(Arc::new(Inner {
            dirs,
            facts,
            host,
            states: Mutex::default(),
            views: Mutex::default(),
            listeners: Arc::default(),
        }))
    }

    pub(crate) fn downgrade(&self) -> WeakApp {
        WeakApp(Arc::downgrade(&self.0))
    }

    /// Holds `value` for the life of the app.
    ///
    /// # Panics
    ///
    /// When a `T` is held already: two owners of one state is a bug.
    pub fn manage<T: Send + Sync + 'static>(&self, value: T) {
        let mut states = lock(&self.0.states);
        assert!(
            !states.contains_key(&TypeId::of::<T>()),
            "{} is managed already",
            type_name::<T>()
        );
        states.insert(TypeId::of::<T>(), Arc::new(value));
    }

    /// The held `T`.
    ///
    /// # Panics
    ///
    /// When none is held: the app's setup manages every state before it is read.
    pub fn state<T: Send + Sync + 'static>(&self) -> State<T> {
        self.try_state()
            .unwrap_or_else(|| panic!("no {} is managed", type_name::<T>()))
    }

    pub fn try_state<T: Send + Sync + 'static>(&self) -> Option<State<T>> {
        let held = lock(&self.0.states).get(&TypeId::of::<T>()).cloned()?;
        held.downcast().ok().map(State)
    }

    pub fn dirs(&self) -> &Dirs {
        &self.0.dirs
    }

    pub fn facts(&self) -> &HostFacts {
        &self.0.facts
    }

    /// Asks the host for `event`. A host that stopped following drops it.
    pub fn tell(&self, event: HostEvent) {
        let _ = self.0.host.send(event);
    }

    /// Asks the host for the event `event` makes, and waits for how it went. Fails when no
    /// answer comes back: the host dropped the event or stopped following.
    pub fn ask(&self, event: impl FnOnce(Answer) -> HostEvent) -> Result<()> {
        let (answer, answered) = std::sync::mpsc::sync_channel(1);
        self.tell(event(Some(answer)));
        answered
            .recv()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("the app could not do that here").into()))
    }

    /// Opens the view of window `label`, which hears through `sink`.
    pub fn open_view(&self, label: &str, sink: Sink) -> View {
        let mut views = lock(&self.0.views);
        // Commands the window holds open must end with it, whichever view they took.
        let closed = views.get(label).map(View::closer).unwrap_or_default();
        let view = View::new(label, sink, closed);
        views.insert(label.to_owned(), view.clone());
        view
    }

    pub fn close_view(&self, label: &str) {
        if let Some(view) = lock(&self.0.views).remove(label) {
            view.close();
        }
    }

    pub fn view(&self, label: &str) -> Option<View> {
        lock(&self.0.views).get(label).cloned()
    }

    pub fn views(&self) -> Vec<View> {
        lock(&self.0.views).values().cloned().collect()
    }

    /// Sends `event` to every view, shown or not, and to its listeners once.
    pub fn emit(&self, event: &'static str, payload: impl Serialize) -> Result<()> {
        let payload = Arc::new(serde_json::to_value(payload).map_err(anyhow::Error::from)?);
        let mut failed = None;

        for view in self.views() {
            if !view.send(event, &payload) {
                failed = Some(view);
            }
        }
        self.hear(event, &payload);

        match failed {
            Some(view) => Err(DesktopError::Other(anyhow::anyhow!(
                "sending {event} to {} failed",
                view.label()
            ))),
            None => Ok(()),
        }
    }

    /// Sends `event` to window `label` alone, shown or not; an error when there is no such
    /// window or it did not take the event.
    pub fn send_to(&self, label: &str, event: &'static str, payload: impl Serialize) -> Result<()> {
        let payload = Arc::new(serde_json::to_value(payload).map_err(anyhow::Error::from)?);

        if !self
            .view(label)
            .is_some_and(|view| view.send(event, &payload))
        {
            return Err(DesktopError::Other(anyhow::anyhow!(
                "sending {event} to {label} failed"
            )));
        }

        self.hear(event, &payload);
        Ok(())
    }

    /// Sends `event` to every view but `sender`'s, and tells the listeners once of it.
    pub(crate) fn emit_others(&self, sender: &str, event: &'static str, payload: impl Serialize) {
        let Ok(payload) = serde_json::to_value(payload) else {
            return;
        };
        let payload = Arc::new(payload);
        let others: Vec<View> = self
            .views()
            .into_iter()
            .filter(|view| view.label() != sender)
            .collect();

        for view in &others {
            view.send(event, &payload);
        }

        if !others.is_empty() {
            self.hear(event, &payload);
        }
    }

    /// Tells the app's listeners of an event that was sent to chosen views.
    pub(crate) fn hear(&self, event: &str, payload: &Value) {
        self.0.listeners.hear(event, payload);
    }

    /// Calls `heard` once with each payload of `event` the app sends.
    pub fn listen(&self, event: &'static str, heard: impl Fn(&Value) + Send + Sync + 'static) {
        self.0.listeners.add(event, Arc::new(heard));
    }
}

/// What a host's build can do, as its pages ask for it.
#[derive(Clone, Copy, Serialize)]
pub struct Capabilities {
    pub local_host: bool,
    pub metrics_recording: bool,
    pub autostart: bool,
    pub image_clipboard: bool,
    pub desktop_control: bool,
    pub option_taps: bool,
    /// The page runs on the computer whose files these are: open, reveal, editors, save folder.
    pub native_files: bool,
    pub syncthing: bool,
    pub plugins: bool,
    /// Forwarded ports open on the computer the page runs on.
    pub forwards: bool,
    /// The page is a window of the app, not a tab of a browser: every shortcut and the zoom
    /// are the app's, and the app updates itself.
    pub app_window: bool,
    /// The page has a window of its own: an installed web app.
    pub own_window: bool,
    /// The browser can show notifications.
    pub notices: bool,
    /// Dictation and live voice.
    pub voice: bool,
    /// Reports of a problem, with the app's logs.
    pub reports: bool,
    /// The page signed in to its host, which lists the open logins.
    pub login_sessions: bool,
    /// Assistants connect to the host over MCP: the web version.
    pub assistants: bool,
    /// Projects synced on other devices are added here on their own: the web version.
    pub auto_projects: bool,
}
