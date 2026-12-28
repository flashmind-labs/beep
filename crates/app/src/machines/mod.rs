//! The account's machines: listing, adding and updating them, their
//! terminals, emulators and forwarded ports, and this Mac as a node (`this_mac`, `mcp_command`).

pub(crate) mod add;
pub(crate) mod devices;
#[cfg(desktop)]
pub(crate) mod forwards;
pub mod list;
#[cfg(desktop)]
pub mod mcp_command;
pub(crate) mod mcp_servers;
#[cfg(desktop)]
pub(crate) mod node_updates;
pub(crate) mod sign_in;
pub mod terminals;
#[cfg(desktop)]
pub mod this_mac;
#[cfg(mobile)]
pub mod this_mac {
    use crate::{
        beep::state::Prefs,
        machines::{ThisMacStatus, ThisMacView},
    };
    use beep_proto::node::desktop::Permissions;
    use iroh::EndpointId;

    #[derive(Default)]
    pub struct Machine;

    impl Machine {
        pub fn start(&self) {}
        #[allow(clippy::manual_async_fn)]
        pub fn quit(&self) -> impl std::future::Future<Output = ()> + Send + 'static + use<> {
            async {}
        }
        pub fn name(&self) -> &str {
            "Phone"
        }
        pub fn view(&self, _: &Prefs, id: EndpointId, _: Permissions) -> ThisMacView {
            ThisMacView {
                id: id.to_string(),
                name: self.name().to_owned(),
                enabled: false,
                status: ThisMacStatus::Off,
                permissions: Permissions::default(),
                always_on: false,
            }
        }
        pub fn sync(&self, _: &Prefs) {}
    }
}
pub(crate) mod tools;

use crate::disk::lock;
use crate::error::{DesktopError, Result};
use beep_proto::node::desktop::Permissions;
use serde::Serialize;
use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Mutex, MutexGuard},
};

/// Whether this Mac is lent to the mesh, as Settings shows it. A phone is always `Off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThisMacStatus {
    Off,
    #[cfg_attr(mobile, allow(dead_code))]
    Connected,
}

/// What Settings shows under This Mac, and what the command center needs
/// to tell this Mac apart in the machine list.
#[derive(Debug, Serialize)]
pub struct ThisMacView {
    /// This Mac's key, its id in the mesh.
    id: String,
    /// The name this Mac has in the mesh.
    name: String,
    enabled: bool,
    status: ThisMacStatus,
    permissions: Permissions,
    /// The host does not turn it off, so no window offers to.
    always_on: bool,
}

/// What the windows follow, by key, each with where its input goes.
pub struct Registry<K, S>(Mutex<Following<K, S>>);

struct Following<K, S> {
    next: u64,
    by_key: HashMap<K, Follow<S>>,
}

struct Follow<S> {
    /// Which attach this is, so an older one ending leaves a newer alone.
    serial: u64,
    /// The window the key is in; closing it ends the follow.
    window: String,
    up: S,
}

impl<K, S> Default for Registry<K, S> {
    fn default() -> Self {
        Self(Mutex::new(Following {
            next: 0,
            by_key: HashMap::new(),
        }))
    }
}

impl<K: Eq + Hash, S: Clone> Registry<K, S> {
    fn lock(&self) -> MutexGuard<'_, Following<K, S>> {
        lock(&self.0)
    }

    pub fn follow(&self, key: K, window: &str, up: S) -> u64 {
        let mut following = self.lock();
        following.next += 1;
        let serial = following.next;
        let follow = Follow {
            serial,
            window: window.to_owned(),
            up,
        };
        following.by_key.insert(key, follow);
        serial
    }

    /// Window `label` closed: what it follows stops, which ends the streams.
    pub fn clear(&self, label: &str) {
        self.lock()
            .by_key
            .retain(|_, follow| follow.window != label);
    }

    pub fn unfollow(&self, key: &K, serial: u64) {
        let mut following = self.lock();

        if following
            .by_key
            .get(key)
            .is_some_and(|f| f.serial == serial)
        {
            following.by_key.remove(key);
        }
    }

    /// Drops `key`'s sender, which finishes its stream.
    pub fn detach(&self, key: &K) {
        self.lock().by_key.remove(key);
    }

    /// Where `key`'s input goes; `what` names it in the error.
    pub fn get(&self, key: &K, what: &str) -> Result<S> {
        self.lock()
            .by_key
            .get(key)
            .map(|follow| follow.up.clone())
            .ok_or_else(|| DesktopError::BadRequest(format!("The {what} is not attached.")))
    }
}

/// Forgets an attach once its stream ends, however it ends.
pub struct Unfollow<'a, K: Eq + Hash, S: Clone> {
    pub registry: &'a Registry<K, S>,
    pub key: K,
    pub serial: u64,
}

impl<K: Eq + Hash, S: Clone> Drop for Unfollow<'_, K, S> {
    fn drop(&mut self) {
        self.registry.unfollow(&self.key, self.serial);
    }
}
