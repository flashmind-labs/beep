//! Dictation and live voice: a page records and plays the sound, and the provider channels,
//! the on-device models and the keys stay here. A session belongs to the view that began it.

pub(crate) mod dictation;
pub(crate) mod live;
pub(crate) mod local_dictation;
pub(crate) mod local_engine;
pub(crate) mod tools;

pub(crate) use dictation::Dictations;
pub(crate) use live::Voices;
pub(crate) use local_dictation::LocalDictation;
pub(crate) use local_engine::LocalEngine;
