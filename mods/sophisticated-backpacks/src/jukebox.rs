//! Persistent jukebox state; behavior is based on the pinned Sophisticated Backpacks and Core release.
use super::{Stack, single_item_id, stack_fields};
use fastnbt::{ByteArray, Value};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Playback {
    #[default]
    Stopped,
    Playing,
}

/// Repeat policy for the current playlist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

const DATA: &str = "sophisticatedbackpacks:jukebox";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Jukebox {
    pub discs: Vec<Stack>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub playback: Playback,
    pub active: Option<usize>,
}

pub(super) fn capacity(raw: &[u8]) -> Option<usize> {
    match single_item_id(raw)?.as_str() {
        "sophisticatedbackpacks:jukebox_upgrade" => Some(1),
        "sophisticatedbackpacks:advanced_jukebox_upgrade" => Some(12),
        _ => None,
    }
}

// The host does not expose resolved jukebox song components yet. Recognize
// the vanilla record defaults and explicit playable components; do not
// mistake an explicitly removed component for a playable default.
pub(super) fn accepts_disc(raw: &[u8]) -> bool {
    let Some(id) = single_item_id(raw) else {
        return false;
    };
    let Some(fields) = stack_fields(raw) else {
        return false;
    };
    if let Some(Value::Compound(components)) = fields.get("components") {
        if components.contains_key("!minecraft:jukebox_playable") {
            return false;
        }
        if components.contains_key("minecraft:jukebox_playable") {
            return true;
        }
    }
    matches!(
        id.strip_prefix("minecraft:music_disc_"),
        Some(
            "11" | "13"
                | "5"
                | "blocks"
                | "bounce"
                | "cat"
                | "chirp"
                | "creator"
                | "creator_music_box"
                | "far"
                | "lava_chicken"
                | "mall"
                | "mellohi"
                | "otherside"
                | "pigstep"
                | "precipice"
                | "relic"
                | "stal"
                | "strad"
                | "tears"
                | "wait"
                | "ward"
        )
    )
}

impl Jukebox {
    pub fn load(raw: &[u8]) -> Option<Self> {
        let capacity = capacity(raw)?;
        let mut state = match super::custom_data(raw).and_then(|mut fields| fields.remove(DATA)) {
            None => Self {
                discs: vec![None; capacity],
                shuffle: false,
                repeat: RepeatMode::Off,
                playback: Playback::Stopped,
                active: None,
            },
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<_> = bytes.iter().map(|b| *b as u8).collect();
                serde_json::from_slice(&bytes).ok()?
            }
            Some(_) => return None,
        };
        if state.discs.len() > capacity
            || state
                .active
                .is_some_and(|i| state.discs.get(i).is_none_or(Option::is_none))
        {
            return None;
        }
        state.discs.resize(capacity, None);
        Some(state)
    }

    pub fn save(&self, raw: &[u8]) -> Option<Vec<u8>> {
        if self.discs.len() != capacity(raw)? {
            return None;
        }
        let mut fields = stack_fields(raw)?;
        let components = fields
            .entry("components".into())
            .or_insert_with(|| Value::Compound(HashMap::new()));
        let Value::Compound(components) = components else {
            return None;
        };
        let custom = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(HashMap::new()));
        let Value::Compound(custom) = custom else {
            return None;
        };
        let bytes = serde_json::to_vec(self)
            .ok()?
            .into_iter()
            .map(|b| b as i8)
            .collect();
        custom.insert(DATA.into(), Value::ByteArray(ByteArray::new(bytes)));
        fastnbt::to_bytes(&fields).ok()
    }

    pub fn replace_discs(&mut self, slots: &[Stack]) -> bool {
        if slots.len() != self.discs.len()
            || slots.iter().zip(&self.discs).any(|(new, old)| {
                !super::same_stack(new, old) && new.as_deref().is_some_and(|raw| !accepts_disc(raw))
            })
        {
            return false;
        }
        if self
            .active
            .is_some_and(|i| !super::same_stack(&slots[i], &self.discs[i]))
        {
            self.active = None;
            self.playback = Playback::Stopped;
        }
        self.discs.clone_from_slice(slots);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::marker;

    #[test]
    fn inventory_and_preferences_travel_with_upgrade_and_expand() {
        let basic = marker("sophisticatedbackpacks:jukebox_upgrade").unwrap();
        let mut state = Jukebox::load(&basic).unwrap();
        assert_eq!(state.discs.len(), 1);
        assert!(!state.replace_discs(&[marker("minecraft:stone")]));
        assert!(state.replace_discs(&[marker("minecraft:music_disc_cat")]));
        state.shuffle = true;
        state.repeat = RepeatMode::One;
        let saved = state.save(&basic).unwrap();
        assert_eq!(Jukebox::load(&saved), Some(state.clone()));
        let mut fields = stack_fields(&saved).unwrap();
        fields.insert(
            "id".into(),
            Value::String("sophisticatedbackpacks:advanced_jukebox_upgrade".into()),
        );
        let advanced = fastnbt::to_bytes(&fields).unwrap();
        let expanded = Jukebox::load(&advanced).unwrap();
        assert_eq!(expanded.discs.len(), 12);
        assert_eq!(expanded.discs[0], state.discs[0]);
        assert!(expanded.shuffle);
        assert_eq!(expanded.repeat, RepeatMode::One);
    }

    #[test]
    fn removing_active_disc_stops_without_losing_other_discs() {
        let raw = marker("sophisticatedbackpacks:advanced_jukebox_upgrade").unwrap();
        let mut state = Jukebox::load(&raw).unwrap();
        let mut slots = vec![None; 12];
        slots[0] = marker("minecraft:music_disc_cat");
        slots[1] = marker("minecraft:music_disc_13");
        assert!(state.replace_discs(&slots));
        state.active = Some(0);
        state.playback = Playback::Playing;
        slots[0] = None;
        assert!(state.replace_discs(&slots));
        assert_eq!(state.playback, Playback::Stopped);
        assert_eq!(state.active, None);
        assert_eq!(state.discs[1], slots[1]);
    }
}
