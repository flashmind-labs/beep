//! Access to replicated values and their change notifications, and reading
//! them as the types they hold.

use super::Mesh;
use crate::{Held, Key, MeshError};
use beep_proto::node::{
    harness::HarnessConfig,
    mesh_state::{
        DictationSettings, DockerSettings, EditorSettings, SavedVersion, SkillSync, StateValue,
        ToolUpdateSettings, VoiceSettings,
    },
};
use beep_proto::{FlshSettings, settings::Settings};
use iroh::EndpointId;
use tokio::sync::{broadcast, watch};

impl Mesh {
    /// Writes a value, durable on return. Desktops only.
    pub async fn set(&self, key: Key, value: Option<Vec<u8>>) -> Result<(), MeshError> {
        let touched = key.clone();
        self.inner
            .store
            .run(move |core| core.set(key, value))
            .await?;
        // No receiver is a normal state.
        self.inner.changes.send(touched).ok();
        Ok(())
    }

    /// Writes `value` only if this mesh never held `key`: a key it holds, or held and deleted,
    /// keeps its state. Returns whether it wrote. Desktops only.
    pub async fn set_if_new(&self, key: Key, value: Vec<u8>) -> Result<bool, MeshError> {
        let touched = key.clone();
        let wrote = self
            .inner
            .store
            .run(move |core| core.set_if_new(key, value))
            .await?;

        if wrote {
            self.inner.changes.send(touched).ok();
        }

        Ok(wrote)
    }

    /// Writes `value` only while the live write of `key` has the stamp `expected` (`Mesh::stamp`), or, for `None`, while this mesh never held it. Checked next to the write, so a
    /// change that arrived since is not overwritten. Returns whether it wrote. Desktops only.
    pub async fn set_if_stamp(
        &self,
        key: Key,
        expected: Option<(u64, EndpointId)>,
        value: Vec<u8>,
    ) -> Result<bool, MeshError> {
        let touched = key.clone();
        let wrote = self
            .inner
            .store
            .run(move |core| core.set_if_stamp(key, expected, value))
            .await?;

        if wrote {
            self.inner.changes.send(touched).ok();
        }

        Ok(wrote)
    }

    /// What `key` holds and the stamp of its last write, a delete included, read together:
    /// what `swap` compares against.
    pub async fn held(&self, key: &Key) -> Result<Held, MeshError> {
        let key = key.clone();
        self.inner.store.run(move |core| Ok(core.held(&key))).await
    }

    /// Writes `value`, or deletes `key` with `None`, only while the stamp of its last write is
    /// still the one `held` read: a write that arrived since is not overwritten. Returns
    /// whether it wrote. Desktops only.
    pub async fn swap(
        &self,
        key: Key,
        held: &Held,
        value: Option<Vec<u8>>,
    ) -> Result<bool, MeshError> {
        let (touched, expected) = (key.clone(), held.stamp);
        let wrote = self
            .inner
            .store
            .run(move |core| core.swap(key, expected, value))
            .await?;

        if wrote {
            self.inner.changes.send(touched).ok();
        }

        Ok(wrote)
    }

    pub fn get(&self, key: &Key) -> Option<Vec<u8>> {
        self.inner.view().values.get(key).cloned()
    }

    /// When the value of `key` was written and by which device: the stamp the mesh orders its
    /// writes by, so a different stamp is a different write and a greater one a later.
    pub fn stamp(&self, key: &Key) -> Option<(u64, EndpointId)> {
        self.inner.view().stamps.get(key).copied()
    }

    /// The value of `key` with its stamp, read from one snapshot.
    pub fn get_stamped(&self, key: &Key) -> Option<(Vec<u8>, (u64, EndpointId))> {
        let view = self.inner.view();

        Some((view.values.get(key)?.clone(), *view.stamps.get(key)?))
    }

    /// Live keys whose text form starts with `prefix`, each with its value and stamp, read from
    /// one snapshot so a value is never paired with another write's stamp.
    pub fn scan_stamped(&self, prefix: &str) -> Vec<(Key, Vec<u8>, (u64, EndpointId))> {
        let view = self.inner.view();

        view.values
            .iter()
            .filter(|(key, _)| key.to_string().starts_with(prefix))
            .filter_map(|(key, value)| Some((key.clone(), value.clone(), *view.stamps.get(key)?)))
            .collect()
    }

    /// Live keys whose text form starts with `prefix`, such as `project/`.
    pub fn scan(&self, prefix: &str) -> Vec<(Key, Vec<u8>)> {
        self.inner
            .view()
            .values
            .iter()
            .filter(|(key, _)| key.to_string().starts_with(prefix))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }

    /// Keys that changed, written here or taken from a peer. A receiver that
    /// falls behind gets `Lagged` and must rescan; subscribe before the first
    /// `scan` so nothing falls between the two.
    pub fn changes(&self) -> broadcast::Receiver<Key> {
        self.inner.changes.subscribe()
    }

    /// Rises whenever the device list, the state or who is online changes.
    pub fn updates(&self) -> watch::Receiver<u64> {
        self.inner.rev.subscribe()
    }
}

/// The value at `key`, `None` when there is none or it does not read.
pub fn read<T: StateValue>(mesh: &Mesh, key: &Key) -> Option<T> {
    let bytes = mesh.get(key)?;
    decode(key, &bytes)
}

/// Every value under `prefix` that reads; one that does not is left out and its key logged.
pub fn scan<T: StateValue>(mesh: &Mesh, prefix: &str) -> Vec<(Key, T)> {
    mesh.scan(prefix)
        .into_iter()
        .filter_map(|(key, bytes)| {
            let value = decode(&key, &bytes)?;
            Some((key, value))
        })
        .collect()
}

/// The settings every machine shares, as `mesh` holds them. What does not read, or is not there,
/// is left at its default.
pub fn settings(mesh: &Mesh) -> Settings {
    let mut versions: Vec<(Key, SavedVersion)> = scan(mesh, "instructions/");
    versions.sort_by(|a, b| (a.1.saved_ms, &a.0).cmp(&(b.1.saved_ms, &b.0)));

    Settings {
        flsh: read::<FlshSettings>(mesh, &Key::Flsh).unwrap_or_default(),
        // `harness/<agent>/<machine>` holds paths of one machine, which are not shared settings.
        harnesses: scan::<HarnessConfig>(mesh, "harness/")
            .into_iter()
            .filter_map(|(key, config)| match key {
                Key::Harness(name) if !name.contains('/') => Some((name, config)),
                _ => None,
            })
            .collect(),
        skill_sync: read::<SkillSync>(mesh, &Key::SkillSync)
            .unwrap_or_default()
            .enabled,
        docker: read::<DockerSettings>(mesh, &Key::Docker).unwrap_or_default(),
        tool_updates: read::<ToolUpdateSettings>(mesh, &Key::ToolUpdates).unwrap_or_default(),
        editor: read::<EditorSettings>(mesh, &Key::Editor).unwrap_or_default(),
        dictation: read::<DictationSettings>(mesh, &Key::Dictation).unwrap_or_default(),
        voice: read::<VoiceSettings>(mesh, &Key::Voice).unwrap_or_default(),
        instructions: versions
            .pop()
            .map(|(_, saved)| saved.text)
            .unwrap_or_default(),
    }
}

/// `bytes`, the value at `key`, as a `T`; `None`, logged, when it does not read.
pub fn decode<T: StateValue>(key: &Key, bytes: &[u8]) -> Option<T> {
    match T::from_bytes(bytes) {
        Ok(value) => Some(value),
        Err(_) => {
            tracing::warn!("ignored {key} in the mesh: it does not read");
            None
        }
    }
}
