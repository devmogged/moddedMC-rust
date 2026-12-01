//! Persistent jukebox state; behavior is based on the pinned Sophisticated Backpacks and Core release.
use super::{
    Context, HOST, STORE_LOCK, Stack, Store, has_bag, read, single_item_id, stack_fields, write,
};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{content::World, effects::SOUND_RECORDS, entities::Entity};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Song {
    pub sound: String,
    pub ticks: u32,
}

// Vanilla 26.3 jukebox registry durations. The drop-in mod cannot depend on
// Pumpkin's generated registry. Explicit song overrides take precedence.
pub(super) fn song(raw: &[u8]) -> Option<Song> {
    let fields = stack_fields(raw)?;
    let id = single_item_id(raw)?;
    let name = match fields.get("components") {
        Some(Value::Compound(components)) => {
            if components.contains_key("!minecraft:jukebox_playable") {
                return None;
            }
            match components.get("minecraft:jukebox_playable") {
                Some(Value::String(name)) => name.strip_prefix("minecraft:")?,
                Some(Value::Compound(value)) => match value.get("song")? {
                    Value::String(name) => name.strip_prefix("minecraft:")?,
                    _ => return None,
                },
                Some(_) => return None,
                None => id.strip_prefix("minecraft:music_disc_")?,
            }
        }
        _ => id.strip_prefix("minecraft:music_disc_")?,
    };
    let seconds = match name {
        "11" => 71,
        "13" | "5" => 178,
        "blocks" => 345,
        "bounce" => 234,
        "cat" | "chirp" => 185,
        "creator" => 176,
        "creator_music_box" => 73,
        "far" => 174,
        "lava_chicken" => 134,
        "mall" => 197,
        "mellohi" => 96,
        "otherside" => 195,
        "pigstep" => 149,
        "precipice" => 299,
        "relic" => 218,
        "stal" => 150,
        "strad" => 188,
        "tears" => 175,
        "wait" => 238,
        "ward" => 251,
        _ => return None,
    };
    Some(Song {
        sound: format!("minecraft:music_disc.{name}"),
        ticks: seconds * 20,
    })
}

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
    pub fn start(&mut self) -> Option<Song> {
        let (index, song) = self
            .discs
            .iter()
            .enumerate()
            .find_map(|(index, raw)| Some((index, song(raw.as_deref()?)?)))?;
        self.active = Some(index);
        self.playback = Playback::Playing;
        Some(song)
    }

    pub fn stop(&mut self) {
        self.active = None;
        self.playback = Playback::Stopped;
    }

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

#[derive(Clone)]
struct Session {
    context: Context,
    song: Song,
    index: usize,
    until: u64,
}

type SessionKey = (usize, u64, usize);
static SESSIONS: LazyLock<Mutex<HashMap<SessionKey, Session>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

impl Session {
    fn matches(&self, state: &Jukebox) -> bool {
        state.playback == Playback::Playing
            && state.active == Some(self.index)
            && state
                .discs
                .get(self.index)
                .and_then(|raw| song(raw.as_deref()?))
                .as_ref()
                == Some(&self.song)
    }

    fn owner_present(&self, world: World<'_>) -> bool {
        let Some(host) = HOST.get() else { return false };
        host.entities
            .with_entity(world, self.context.owner.entity, |entity| {
                self.context.owner.matches(entity)
                    && has_bag(entity, self.context.root().0, self.context.root().1)
            })
            .unwrap_or(false)
    }

    fn silence(&self, world: World<'_>) {
        if let Some(host) = HOST.get() {
            host.entities
                .with_entity(world, self.context.owner.entity, |entity| {
                    if self.context.owner.matches(entity) {
                        host.effects
                            .stop_entity_audio(world, entity.id(), &self.song.sound);
                    }
                });
        }
    }
}

fn upgrade(store: &mut Store, context: Context) -> Option<&mut Vec<u8>> {
    store
        .bags
        .get_mut(&context.bag)?
        .upgrades
        .get_mut(context.jukebox_slot()?)?
        .as_mut()
}

/// Called from the queued menu action while the storage lock is held.
pub(super) fn transport(
    world: World<'_>,
    entity: Entity<'_>,
    context: Context,
    store: &mut Store,
    play: bool,
    now: u64,
) -> bool {
    let (Some(host), Some(slot), Ok(mut sessions)) =
        (HOST.get(), context.jukebox_slot(), SESSIONS.lock())
    else {
        return false;
    };
    let key = (world.id(), context.bag, slot);
    if !store.valid_context(context) || !context.owner.matches(entity) {
        return false;
    }
    if let Some(current) = sessions.get(&key) {
        if current.context.owner != context.owner {
            return false;
        }
        if play {
            return true;
        }
    }
    let Some(raw) = upgrade(store, context) else {
        return false;
    };
    let previous = raw.clone();
    let Some(mut state) = Jukebox::load(raw) else {
        return false;
    };
    let new_song = if play {
        let Some(song) = state.start() else {
            return false;
        };
        // The host identifies entity audio by emitter and sound key.
        if sessions.iter().any(|(other, s)| {
            other.0 == world.id() && s.context.owner == context.owner && s.song.sound == song.sound
        }) {
            return false;
        }
        Some(song)
    } else {
        state.stop();
        None
    };
    let Some(replacement) = state.save(raw) else {
        return false;
    };
    *raw = replacement;
    if !write(world, store) {
        if let Some(raw) = upgrade(store, context) {
            *raw = previous;
        }
        return false;
    }
    if let Some(song) = new_song {
        if !host.effects.start_entity_audio(
            world,
            entity.id(),
            &song.sound,
            SOUND_RECORDS,
            4.0,
            1.0,
            song.ticks,
            false,
        ) {
            if let Some(raw) = upgrade(store, context) {
                *raw = previous;
            }
            write(world, store);
            return false;
        }
        sessions.insert(
            key,
            Session {
                context,
                index: state.active.expect("start selects a disc"),
                until: now.saturating_add(u64::from(song.ticks)),
                song,
            },
        );
    } else if let Some(session) = sessions.remove(&key) {
        session.silence(world);
    }
    true
}

/// Stop expired, removed or inaccessible playback without touching other bags.
pub(super) fn tick(world: World<'_>, now: u64) {
    let Ok(_guard) = STORE_LOCK.lock() else {
        return;
    };
    let Ok(mut sessions) = SESSIONS.lock() else {
        return;
    };
    if !sessions.keys().any(|key| key.0 == world.id()) {
        return;
    }
    let Some(mut store) = read(world) else { return };
    let mut changed = false;
    sessions.retain(|key, session| {
        if key.0 != world.id() {
            return true;
        }
        let valid = store.valid_context(session.context) && session.owner_present(world);
        let state = upgrade(&mut store, session.context).and_then(|raw| Jukebox::load(raw));
        let matches = state.as_ref().is_some_and(|state| session.matches(state));
        if valid && matches && now < session.until {
            return true;
        }
        session.silence(world);
        if matches
            && let Some(mut state) = state
            && let Some(raw) = upgrade(&mut store, session.context)
        {
            state.stop();
            if let Some(replacement) = state.save(raw) {
                *raw = replacement;
                changed = true;
            }
        }
        false
    });
    if changed {
        write(world, &store);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::marker;

    #[test]
    fn start_selects_first_playable_disc_and_stop_clears_selection() {
        let raw = marker("sophisticatedbackpacks:advanced_jukebox_upgrade").unwrap();
        let mut state = Jukebox::load(&raw).unwrap();
        assert_eq!(state.start(), None);
        state.discs[3] = marker("minecraft:music_disc_cat");
        assert_eq!(
            state.start(),
            Some(Song {
                sound: "minecraft:music_disc.cat".into(),
                ticks: 3700,
            })
        );
        assert_eq!(state.active, Some(3));
        state.stop();
        assert_eq!(state.active, None);
        assert_eq!(state.playback, Playback::Stopped);
        assert!(state.discs[3].is_some());
    }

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
