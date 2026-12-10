//! Persistent jukebox state; behavior is based on the pinned Sophisticated Backpacks and Core release.
use super::{
    Context, HOST, Owner, STORE_LOCK, Stack, Store, has_bag, inception, read, single_item_id,
    stack_fields, write,
};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    content::World,
    effects::SOUND_RECORDS,
    entities::{ENTITY_ALIVE, Entity},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    hash::{BuildHasher, RandomState},
    sync::{LazyLock, Mutex, OnceLock},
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Control {
    Play,
    Stop,
    Next,
    Previous,
    Shuffle,
    Repeat,
    Finished,
}

impl Control {
    pub fn from_tag(tag: u64) -> Option<Self> {
        Some(match tag {
            super::JUKEBOX_PLAY => Self::Play,
            super::JUKEBOX_STOP => Self::Stop,
            super::JUKEBOX_NEXT => Self::Next,
            super::JUKEBOX_PREVIOUS => Self::Previous,
            super::JUKEBOX_SHUFFLE => Self::Shuffle,
            super::JUKEBOX_REPEAT => Self::Repeat,
            _ => return None,
        })
    }
}

const DATA: &str = "sophisticatedbackpacks:jukebox";

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    size: usize,
    slots_in_row: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            size: 12,
            slots_in_row: 4,
        }
    }
}

impl Config {
    // Core JukeboxUpgradeConfig.java:11–12; Backpacks Config.java:196.
    fn valid(&self) -> bool {
        (1..=16).contains(&self.size) && (1..=6).contains(&self.slots_in_row)
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

fn slots_for_width(count: usize, width: usize) -> impl Iterator<Item = usize> {
    let count = count.min(16);
    // The stock chest menu has five disc rows and one control row. Widen
    // only when necessary to keep every disc reachable in that fixed space.
    let width = width.max(count.div_ceil(5));
    (0..count).map(move |index| index / width * 9 + index % width)
}

pub(super) fn menu_slots(count: usize) -> impl Iterator<Item = usize> {
    slots_for_width(
        count,
        CONFIG.get().copied().unwrap_or_default().slots_in_row,
    )
}

pub(super) fn configure() {
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("jukebox.json")) {
            Ok(bytes) => serde_json::from_slice::<Config>(&bytes)
                .ok()
                .filter(Config::valid)
                .unwrap_or_else(|| {
                    moddedmc_api::warn("Backpacks: invalid jukebox.json; using release defaults");
                    Config::default()
                }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(_) => {
                moddedmc_api::warn("Backpacks: cannot read jukebox.json; using release defaults");
                Config::default()
            }
        },
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Song {
    pub sound: String,
    pub ticks: u32,
}

fn inline_song(fields: &HashMap<String, Value>) -> Option<Song> {
    let sound = match fields.get("sound_event")? {
        Value::String(id) => id,
        Value::Compound(event) => match event.get("sound_id")? {
            Value::String(id) => id,
            _ => return None,
        },
        _ => return None,
    };
    let (namespace, path) = sound.split_once(':')?;
    if namespace.is_empty()
        || path.is_empty()
        || !namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        || !path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
    {
        return None;
    }
    let seconds = match fields.get("length_in_seconds")? {
        Value::Float(value) => f64::from(*value),
        Value::Double(value) => *value,
        Value::Int(value) => f64::from(*value),
        _ => return None,
    };
    let ticks = (seconds * 20.0).ceil();
    if !ticks.is_finite() || ticks <= 0.0 || ticks > f64::from(i32::MAX) {
        return None;
    }
    Some(Song {
        sound: sound.clone(),
        ticks: ticks as u32,
    })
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
                Some(Value::Compound(value)) => match value.get("song") {
                    Some(Value::String(name)) => name.strip_prefix("minecraft:")?,
                    Some(Value::Compound(fields)) => return inline_song(fields),
                    None => return inline_song(value),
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
    #[serde(default)]
    pending: VecDeque<usize>,
    #[serde(default)]
    history: VecDeque<usize>,
}

pub(super) fn capacity(raw: &[u8]) -> Option<usize> {
    match single_item_id(raw)?.as_str() {
        "sophisticatedbackpacks:jukebox_upgrade" => Some(1),
        "sophisticatedbackpacks:advanced_jukebox_upgrade" => {
            Some(CONFIG.get().copied().unwrap_or_default().size)
        }
        _ => None,
    }
}

pub(super) fn advanced(raw: &[u8]) -> bool {
    single_item_id(raw).as_deref() == Some("sophisticatedbackpacks:advanced_jukebox_upgrade")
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
    fn at(&self, index: usize) -> Option<Song> {
        song(self.discs.get(index)?.as_deref()?)
    }

    fn rebuild(&mut self, exclude_active: bool, mut seed: u64) {
        self.pending = (0..self.discs.len())
            .filter(|&i| (!exclude_active || self.active != Some(i)) && self.at(i).is_some())
            .collect();
        if self.shuffle {
            // Fisher-Yates on a maximum of sixteen slots; the seed is supplied
            // by the caller so tests can exercise a reproducible permutation.
            for i in (1..self.pending.len()).rev() {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                self.pending.swap(i, ((seed >> 32) as usize) % (i + 1));
            }
        }
    }

    fn select(&mut self, index: usize) -> Option<Song> {
        let song = self.at(index)?;
        if let Some(old) = self.active {
            self.history.push_back(old);
            if self.history.len() > self.discs.len() {
                self.history.pop_front();
            }
        }
        self.active = Some(index);
        self.playback = Playback::Playing;
        Some(song)
    }

    pub fn start(&mut self, seed: u64) -> Option<Song> {
        // A persisted playing flag without a live session is stale. Normal
        // stopped playback instead uses the queue prepared by disc edits or
        // a shuffle toggle, rebuilding only when it is empty.
        if self.playback == Playback::Playing {
            self.clear_playing();
        }
        self.next(true, seed)
    }

    fn toggle_shuffle(&mut self, seed: u64) {
        self.shuffle = !self.shuffle;
        self.rebuild(self.playback == Playback::Playing, seed);
    }

    fn cycle_repeat(&mut self) {
        self.repeat = match self.repeat {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        };
    }

    fn next(&mut self, wrap: bool, seed: u64) -> Option<Song> {
        let discs = &self.discs;
        self.pending
            .retain(|&i| discs.get(i).and_then(|raw| song(raw.as_deref()?)).is_some());
        if self.pending.is_empty() && wrap {
            self.rebuild(false, seed);
        }
        while let Some(index) = self.pending.pop_front() {
            if let Some(song) = self.select(index) {
                return Some(song);
            }
        }
        None
    }

    fn previous(&mut self) -> Option<Song> {
        while let Some(index) = self.history.pop_back() {
            if let Some(song) = self.at(index) {
                if let Some(old) = self.active {
                    // Java prepends the current track without removing any
                    // existing occurrences from a rebuilt playlist.
                    self.pending.push_front(old);
                }
                self.active = Some(index);
                return Some(song);
            }
        }
        None
    }

    fn finished(&mut self, seed: u64) -> Option<Song> {
        let next = if self.repeat == RepeatMode::One {
            self.active.and_then(|i| self.at(i))
        } else {
            self.next(self.repeat == RepeatMode::All, seed)
        };
        if next.is_none() {
            // Natural exhaustion clears the playing flag and active slot;
            // only an explicit stop clears the previous-track history.
            self.clear_playing();
        }
        next
    }

    // Losing the playback keep-alive clears the active track, but does not
    // discard the remaining playlist or previous-track history.
    fn clear_playing(&mut self) {
        self.active = None;
        self.playback = Playback::Stopped;
    }

    pub fn stop(&mut self) {
        self.clear_playing();
        self.pending.clear();
        self.history.clear();
    }

    pub fn load(raw: &[u8]) -> Option<Self> {
        let capacity = capacity(raw)?;
        Self::load_with_capacity(raw, capacity)
    }

    fn load_with_capacity(raw: &[u8], capacity: usize) -> Option<Self> {
        let mut state = match super::custom_data(raw).and_then(|mut fields| fields.remove(DATA)) {
            None => Self {
                discs: vec![None; capacity],
                shuffle: false,
                repeat: RepeatMode::Off,
                playback: Playback::Stopped,
                active: None,
                pending: VecDeque::new(),
                history: VecDeque::new(),
            },
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<_> = bytes.iter().map(|b| *b as u8).collect();
                serde_json::from_slice(&bytes).ok()?
            }
            Some(_) => return None,
        };
        let max_capacity = if advanced(raw) { 16 } else { 1 };
        if state.discs.len() > max_capacity
            || state
                .active
                .is_some_and(|i| state.discs.get(i).is_none_or(Option::is_none))
        {
            return None;
        }
        // Keep occupied legacy slots accessible after a config reduction.
        // Empty trailing slots can be removed without losing any discs.
        let retained = state
            .discs
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |i| i + 1);
        let capacity = capacity.max(retained);
        // A shuffle toggle rebuilds the queue but retains history. Going
        // backwards can then prepend up to one full inventory of history.
        if state.pending.len() > 2 * max_capacity
            || state.history.len() > max_capacity
            || state
                .pending
                .iter()
                .chain(&state.history)
                .any(|&i| i >= max_capacity)
        {
            return None;
        }
        state.discs.resize(capacity, None);
        state.pending.retain(|&i| i < capacity);
        state.history.retain(|&i| i < capacity);
        if state.history.len() > capacity {
            state.history.drain(..state.history.len() - capacity);
        }
        if state.pending.len() > 2 * capacity {
            state.pending.truncate(2 * capacity);
        }
        Some(state)
    }

    pub fn save(&self, raw: &[u8]) -> Option<Vec<u8>> {
        let capacity = capacity(raw)?;
        let max_capacity = if advanced(raw) { 16 } else { 1 };
        if !(capacity..=max_capacity).contains(&self.discs.len()) {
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
        if self.active.is_some_and(|i| {
            !super::same_stack(&slots[i], &self.discs[i])
                && self
                    .at(i)
                    .is_none_or(|old| slots[i].as_deref().and_then(song).as_ref() != Some(&old))
        }) {
            // Retire native playback only when the actual song changes.
            // Keep the remaining playlist and history.
            self.clear_playing();
        }
        // The source processes inventory changes even while not playing.
        for (i, (new, old)) in slots.iter().zip(&self.discs).enumerate() {
            if new.is_none() {
                self.pending.retain(|&slot| slot != i);
                self.history.retain(|&slot| slot != i);
            } else if old.is_none() && !self.pending.contains(&i) {
                self.pending.push_back(i);
            }
        }
        self.discs.clone_from_slice(slots);
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Location {
    Carried(Owner),
    Placed(crate::placed_transfer::Session),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PlaybackAnchor {
    location: Location,
    root: (u64, u8),
    link: Option<crate::linked::View>,
}

impl PlaybackAnchor {
    fn from_context(context: Context) -> Self {
        Self {
            location: context
                .placed
                .map_or(Location::Carried(context.owner), Location::Placed),
            root: context.root(),
            link: context.link,
        }
    }

    fn storage_present(self, store: &Store, bag: u64) -> bool {
        let (root, tier) = self.root;
        let physical = match self.location {
            Location::Carried(_) => {
                store.root_lockout(root, tier).is_none()
                    && store.bags.get(&root).is_some_and(|bag| bag.tier == tier)
            }
            Location::Placed(cell) => store.placed.get(&root).is_some_and(|carrier| {
                carrier.position == cell.position
                    && super::single_bag(&carrier.stack) == Some(self.root)
            }),
        };
        physical
            && store.group_view(root, tier) == self.link
            && (self.link.map_or(root, |view| view.canonical) == bag
                || self.link.is_none()
                    && inception::upgrade_bags(&inception::members(store, root))
                        .any(|id| id == bag))
    }

    fn carrier_present(self, entity: Entity<'_>, owner: Owner) -> bool {
        let Some(host) = HOST.get() else { return false };
        owner.matches(entity)
            && entity.flags() & ENTITY_ALIVE != 0
            && host.mobs.game_mode(entity) != Some(3)
            && has_bag(entity, self.root.0, self.root.1)
    }

    fn present(self, world: World<'_>, store: &Store) -> bool {
        let Some(host) = HOST.get() else { return false };
        match self.location {
            Location::Carried(owner) => host
                .entities
                .with_entity(world, owner.entity, |entity| {
                    self.carrier_present(entity, owner)
                        && super::has_unique_loaded_carrier(world, entity, self.root.0, self.root.1)
                })
                .unwrap_or(false),
            Location::Placed(cell) => {
                crate::placed_transfer::live_session(world, store, self.root.0, self.root.1, cell)
            }
        }
    }

    fn emitter(self, world: World<'_>) -> Option<i32> {
        match self.location {
            Location::Carried(owner) => Some(owner.entity),
            Location::Placed(cell) => {
                let position = cell.position.map(|part| f64::from(part) + 0.5);
                moddedmc_api::stacks::require_displays().ok()?.spawn_item(
                    world,
                    &super::marker("minecraft:paper")?,
                    &moddedmc_api::abi::ItemDisplay {
                        position,
                        scale: 0.0,
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        context: 0,
                        interpolation: 0,
                    },
                )
            }
        }
    }
}

#[derive(Clone)]
struct Session {
    anchor: PlaybackAnchor,
    emitter: i32,
    song: Song,
    index: usize,
    until: u64,
    last_keep_alive: u64,
}

type SessionKey = (usize, u64, usize);
static SESSIONS: LazyLock<Mutex<HashMap<SessionKey, Session>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn retired_sessions(
    sessions: &HashMap<SessionKey, Session>,
    key: SessionKey,
    location: Location,
) -> Option<Vec<SessionKey>> {
    let mut retired = Vec::new();
    for (other, session) in sessions {
        if other.0 != key.0 && other.1 == key.1 && other.2 == key.2 {
            if !matches!((session.anchor.location, location),
                (Location::Carried(previous), Location::Carried(current)) if previous.uuid == current.uuid)
            {
                return None;
            }
            retired.push(*other);
        }
    }
    Some(retired)
}

impl Session {
    fn keep_alive_due(&self, now: u64) -> bool {
        now.saturating_sub(self.last_keep_alive) > 5
    }

    fn keep_alive_expired(&self, now: u64) -> bool {
        now.saturating_sub(self.last_keep_alive) > 10
    }

    fn due(&self, now: u64) -> bool {
        self.keep_alive_due(now) || now >= self.until
    }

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

    fn keep_alive_admitted(&self, world: World<'_>) -> bool {
        let Some(host) = HOST.get() else { return false };
        let Location::Carried(owner) = self.anchor.location else {
            return true;
        };
        host.entities
            .with_entity(world, owner.entity, |entity| {
                owner.matches(entity)
                    && super::nerfs::jukebox_keep_alive(
                        entity,
                        self.anchor.root.0,
                        self.anchor.root.1,
                    )
            })
            .unwrap_or(false)
    }

    fn stop_sound(&self, world: World<'_>) {
        if let Some(host) = HOST.get() {
            host.effects
                .stop_entity_audio(world, self.emitter, &self.song.sound);
        }
    }

    fn silence(&self, world: World<'_>) {
        self.stop_sound(world);
        if matches!(self.anchor.location, Location::Placed(_))
            && let Ok(displays) = moddedmc_api::stacks::require_displays()
        {
            displays.remove(world, self.emitter);
        }
    }

    fn note(&self, world: World<'_>) {
        if let Some(host) = HOST.get() {
            let Location::Carried(owner) = self.anchor.location else {
                if let Location::Placed(cell) = self.anchor.location {
                    let [x, y, z] = cell.position.map(f64::from);
                    host.effects.particles(
                        world,
                        "minecraft:note",
                        [x + 0.5, y + 1.15, z + 0.5],
                        [0.0; 3],
                        0.0,
                        1,
                    );
                }
                return;
            };
            host.entities.with_entity(world, owner.entity, |entity| {
                if !owner.matches(entity)
                    || entity
                        .player_inventory_stack(38)
                        .as_deref()
                        .and_then(super::single_bag)
                        != Some(self.anchor.root)
                {
                    return;
                }
                if let Some(view) = entity.view() {
                    host.effects.particles(
                        world,
                        "minecraft:note",
                        note_position(view.position, view.body_yaw),
                        [0.12, 0.08, 0.12],
                        0.0,
                        1,
                    );
                }
            });
        }
    }
}

fn note_position(mut position: [f64; 3], yaw: f32) -> [f64; 3] {
    let radians = f64::from(yaw).to_radians();
    position[0] += radians.sin() * 0.3;
    position[1] += 1.25;
    position[2] -= radians.cos() * 0.3;
    position
}

fn upgrade(store: &mut Store, key: SessionKey) -> Option<&mut Vec<u8>> {
    store
        .bags
        .get_mut(&key.1)?
        .upgrades
        .get_mut(key.2)?
        .as_mut()
}

/// Called from the queued menu action while the storage lock is held.
pub(super) fn transport(
    world: World<'_>,
    entity: Entity<'_>,
    context: Context,
    store: &mut Store,
    control: Control,
    now: u64,
) -> bool {
    let (Some(slot), Ok(mut sessions)) = (context.jukebox_slot(), SESSIONS.lock()) else {
        return false;
    };
    let key = (world.id(), store.canonical(context.bag), slot);
    let anchor = PlaybackAnchor::from_context(context);
    if !context.owner.matches(entity)
        || !store.live_context(world, context)
        || !anchor.storage_present(store, key.1)
        || !anchor.present(world, store)
    {
        return false;
    }
    // The old dimension may not be ticking. Retire its session only after
    // a successful transition by the same verified carrier owner.
    let Some(retired) = retired_sessions(&sessions, key, anchor.location) else {
        return false;
    };
    if !retired.is_empty() && matches!(control, Control::Next | Control::Previous) {
        return true;
    }
    if !transition(world, anchor, store, control, now, key, &mut sessions) {
        return false;
    }
    for old in retired {
        sessions.remove(&old);
    }
    true
}

fn transition(
    world: World<'_>,
    anchor: PlaybackAnchor,
    store: &mut Store,
    control: Control,
    now: u64,
    key: SessionKey,
    sessions: &mut HashMap<SessionKey, Session>,
) -> bool {
    let Some(host) = HOST.get() else { return false };
    let current = sessions.get(&key).cloned();
    if current.as_ref().is_some_and(|s| s.anchor != anchor) {
        return false;
    }
    let Some(raw) = upgrade(store, key) else {
        return false;
    };
    let previous = raw.clone();
    let Some(mut state) = Jukebox::load(raw) else {
        return false;
    };
    let live = current.as_ref().is_some_and(|s| s.matches(&state));
    if !live && state.playback == Playback::Playing {
        state.clear_playing();
    }
    let seed = RandomState::new().hash_one((key.1, now));
    let (new_song, stop) = match control {
        Control::Play if live => return true,
        Control::Play => {
            let Some(song) = state.start(seed) else {
                return false;
            };
            (Some(song), false)
        }
        Control::Stop => {
            state.stop();
            (None, true)
        }
        Control::Next | Control::Previous if !live => return true,
        Control::Finished if !live => return false,
        Control::Next => {
            let Some(song) = state.next(true, seed) else {
                return false;
            };
            (Some(song), false)
        }
        Control::Previous => {
            let Some(song) = state.previous() else {
                return true;
            };
            (Some(song), false)
        }
        Control::Finished => {
            let song = state.finished(seed);
            let stop = song.is_none();
            (song, stop)
        }
        Control::Shuffle => {
            if !advanced(raw) {
                return false;
            }
            state.toggle_shuffle(seed);
            (None, false)
        }
        Control::Repeat => {
            if !advanced(raw) {
                return false;
            }
            state.cycle_repeat();
            (None, false)
        }
    };
    if new_song.as_ref().is_some_and(|song| {
        sessions.iter().any(|(other, s)| {
            *other != key
                && other.0 == world.id()
                && s.anchor.location == anchor.location
                && s.song.sound == song.sound
        })
    }) {
        return false;
    }
    let Some(replacement) = state.save(raw) else {
        return false;
    };
    *raw = replacement;
    if !write(world, store) {
        if let Some(raw) = upgrade(store, key) {
            *raw = previous;
        }
        return false;
    }
    if let Some(song) = new_song {
        let emitter = current
            .as_ref()
            .map(|session| session.emitter)
            .or_else(|| anchor.emitter(world));
        if emitter.is_none_or(|emitter| {
            !host.effects.start_entity_audio(
                world,
                emitter,
                &song.sound,
                SOUND_RECORDS,
                2.0,
                1.0,
                song.ticks,
                false,
            )
        }) {
            if current.is_none()
                && matches!(anchor.location, Location::Placed(_))
                && let (Some(emitter), Ok(displays)) =
                    (emitter, moddedmc_api::stacks::require_displays())
            {
                displays.remove(world, emitter);
            }
            if let Some(raw) = upgrade(store, key) {
                *raw = previous;
            }
            write(world, store);
            return false;
        }
        if let Some(old) = current
            && old.song.sound != song.sound
        {
            old.stop_sound(world);
        }
        sessions.insert(
            key,
            Session {
                anchor,
                emitter: emitter.expect("successful playback has an emitter"),
                index: state.active.expect("start selects a disc"),
                until: now.saturating_add(u64::from(song.ticks)),
                last_keep_alive: now,
                song,
            },
        );
    } else if stop && let Some(session) = sessions.remove(&key) {
        session.silence(world);
    }
    true
}

/// Advance completed tracks and stop removed or inaccessible playback.
pub(super) fn tick(world: World<'_>, now: u64) {
    // The source sends its keep-alive after more than five elapsed ticks; still process a track
    // finishing between those checks on its exact deadline.
    if !SESSIONS.lock().is_ok_and(|sessions| {
        sessions
            .iter()
            .any(|(key, session)| key.0 == world.id() && session.due(now))
    }) {
        return;
    }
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
    let keys: Vec<_> = sessions
        .iter()
        .filter(|(k, session)| k.0 == world.id() && session.due(now))
        .map(|(key, _)| *key)
        .collect();
    for key in keys {
        let Some(session) = sessions.get(&key).cloned() else {
            continue;
        };
        let valid =
            session.anchor.storage_present(&store, key.1) && session.anchor.present(world, &store);
        let state = upgrade(&mut store, key).and_then(|raw| Jukebox::load(raw));
        let matches = state.as_ref().is_some_and(|state| session.matches(state));
        let admitted = valid && matches && session.keep_alive_admitted(world);
        if valid && matches && now < session.until {
            if admitted {
                if let Some(live) = sessions.get_mut(&key) {
                    live.last_keep_alive = now;
                }
                session.note(world);
                continue;
            }
            // A temporarily unequipped carrier may resume before the
            // release's ten-tick keep-alive timeout.
            if !session.keep_alive_expired(now) {
                continue;
            }
        }
        if admitted
            && transition(
                world,
                session.anchor,
                &mut store,
                Control::Finished,
                now,
                key,
                &mut sessions,
            )
        {
            continue;
        }
        session.silence(world);
        sessions.remove(&key);
        if matches
            && let Some(mut state) = state
            && let Some(raw) = upgrade(&mut store, key)
        {
            state.clear_playing();
            if let Some(replacement) = state.save(raw) {
                *raw = replacement;
                write(world, &store);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bag, HorizontalFacing, INCEPTION, PlacedCarrier, marker, with_new_identity};

    fn carrier(id: u64) -> Vec<u8> {
        with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), id).unwrap()
    }

    fn anchor(root: u64, tier: u8) -> PlaybackAnchor {
        PlaybackAnchor {
            location: Location::Carried(Owner {
                entity: 11,
                uuid: [1; 16],
            }),
            root: (root, tier),
            link: None,
        }
    }

    #[test]
    fn nested_playback_tracks_the_carrier_instead_of_its_old_menu_slot() {
        let mut store = Store::default();
        let mut root = Bag::new(2);
        root.upgrades[0] = marker(INCEPTION);
        root.items[2] = Some(carrier(2));
        store.bags.insert(1, root);
        store.bags.insert(2, Bag::new(0));
        let anchor = anchor(1, 2);
        assert!(anchor.storage_present(&store, 2));

        store.bags.get_mut(&1).unwrap().items.swap(2, 5);
        assert!(anchor.storage_present(&store, 2));

        store.bags.get_mut(&1).unwrap().items[6] = Some(carrier(2));
        assert!(!anchor.storage_present(&store, 2));
        store.bags.get_mut(&1).unwrap().items[6] = None;
        assert!(anchor.storage_present(&store, 2));

        store.bags.get_mut(&1).unwrap().upgrades[0] = None;
        assert!(!anchor.storage_present(&store, 2));
        store.bags.get_mut(&1).unwrap().upgrades[0] = marker(INCEPTION);
        store.bags.get_mut(&1).unwrap().items[5] = None;
        assert!(!anchor.storage_present(&store, 2));
    }

    #[test]
    fn placing_a_carrier_invalidates_its_entity_playback_anchor() {
        let mut store = Store::default();
        store.bags.insert(7, Bag::new(0));
        let anchor = anchor(7, 0);
        assert!(anchor.storage_present(&store, 7));
        store.placed.insert(
            7,
            PlacedCarrier {
                dimension: "minecraft:overworld".into(),
                position: [10, 64, 20],
                facing: HorizontalFacing::South,
                waterlogged: false,
                stack: carrier(7),
            },
        );
        assert!(!anchor.storage_present(&store, 7));
        store.placed.remove(&7);
        assert!(anchor.storage_present(&store, 7));
        store.bags.remove(&7);
        assert!(!anchor.storage_present(&store, 7));
    }

    #[test]
    fn menu_buttons_dispatch_their_own_controls() {
        for (tag, control) in [
            (crate::JUKEBOX_PLAY, Control::Play),
            (crate::JUKEBOX_STOP, Control::Stop),
            (crate::JUKEBOX_NEXT, Control::Next),
            (crate::JUKEBOX_PREVIOUS, Control::Previous),
            (crate::JUKEBOX_SHUFFLE, Control::Shuffle),
            (crate::JUKEBOX_REPEAT, Control::Repeat),
        ] {
            assert_eq!(Control::from_tag(tag), Some(control));
        }
        for tag in [
            crate::linked::LINK,
            crate::linked::UNLINK,
            crate::linked::CLEAR,
            85,
        ] {
            assert_eq!(Control::from_tag(tag), None);
        }
    }

    #[test]
    fn start_selects_first_playable_disc_and_stop_clears_selection() {
        let raw = marker("sophisticatedbackpacks:advanced_jukebox_upgrade").unwrap();
        let mut state = Jukebox::load(&raw).unwrap();
        assert_eq!(state.start(0), None);
        state.discs[3] = marker("minecraft:music_disc_cat");
        assert_eq!(
            state.start(0),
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

    fn playlist() -> (Vec<u8>, Jukebox) {
        let raw = marker("sophisticatedbackpacks:advanced_jukebox_upgrade").unwrap();
        let mut state = Jukebox::load(&raw).unwrap();
        state.discs[0] = marker("minecraft:music_disc_cat");
        state.discs[3] = marker("minecraft:music_disc_13");
        state.discs[9] = marker("minecraft:music_disc_5");
        (raw, state)
    }

    #[test]
    fn worn_note_origin_follows_body_facing() {
        let origin = [10.0, 64.0, 10.0];
        let south = note_position(origin, 0.0);
        let west = note_position(origin, 90.0);
        assert_eq!(south, [10.0, 65.25, 9.7]);
        assert!((west[0] - 10.3).abs() < 1e-9);
        assert!((west[2] - 10.0).abs() < 1e-9);
    }

    #[test]
    fn custom_inline_record_resolves_its_event_and_duration_and_never_falls_back() {
        let raw = marker("minecraft:music_disc_cat").unwrap();
        let mut fields = stack_fields(&raw).unwrap();
        let inline = |seconds| {
            Value::Compound(HashMap::from([
                (
                    "sound_event".into(),
                    Value::Compound(HashMap::from([(
                        "sound_id".into(),
                        Value::String("test:music.custom".into()),
                    )])),
                ),
                ("length_in_seconds".into(), Value::Float(seconds)),
            ]))
        };
        for (seconds, expected) in [(12.25, Some(245)), (0.0, None), (f32::NAN, None)] {
            fields.insert(
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:jukebox_playable".into(),
                    inline(seconds),
                )])),
            );
            let raw = fastnbt::to_bytes(&fields).unwrap();
            assert!(accepts_disc(&raw));
            assert_eq!(
                song(&raw),
                expected.map(|ticks| Song {
                    sound: "test:music.custom".into(),
                    ticks
                })
            );
        }
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "!minecraft:jukebox_playable".into(),
                Value::Compound(HashMap::new()),
            )])),
        );
        let raw = fastnbt::to_bytes(&fields).unwrap();
        assert!(!accepts_disc(&raw));
        assert!(song(&raw).is_none());
    }

    #[test]
    fn active_session_rejects_replaced_disc_or_stale_playback_flag() {
        let (_, mut state) = playlist();
        let track = state.start(0).unwrap();
        let session = Session {
            anchor: anchor(7, 0),
            emitter: 11,
            song: track,
            index: 0,
            until: 100,
            last_keep_alive: 20,
        };
        assert!(!session.due(25));
        assert!(session.due(26));
        assert!(!session.keep_alive_expired(30));
        assert!(session.keep_alive_expired(31));
        assert!(session.matches(&state));
        let key = (1, 7, 0);
        let sessions = HashMap::from([(key, session.clone())]);
        let other = Location::Carried(Owner {
            entity: 12,
            uuid: [2; 16],
        });
        assert_eq!(
            retired_sessions(&sessions, (2, 7, 0), session.anchor.location),
            Some(vec![key])
        );
        assert!(retired_sessions(&sessions, (2, 7, 0), other).is_none());
        assert_eq!(retired_sessions(&sessions, (2, 8, 0), other), Some(vec![]));
        let mut slots = state.discs.clone();
        slots[0] = marker("minecraft:music_disc_stal");
        assert!(state.replace_discs(&slots));
        assert!(!session.matches(&state));
        assert!(state.start(0).is_some());
        assert!(!session.matches(&state));
    }

    #[test]
    fn sequential_finish_wrap_and_previous_follow_source_controls() {
        let (raw, mut state) = playlist();
        assert!(state.start(42).is_some());
        assert_eq!(state.active, Some(0));
        assert!(state.finished(42).is_some());
        assert_eq!(state.active, Some(3));
        assert!(state.previous().is_some());
        assert_eq!(state.active, Some(0));
        assert!(state.next(true, 42).is_some());
        assert_eq!(state.active, Some(3));
        // Menu updates round-trip the pending playlist without restarting it.
        state = Jukebox::load(&state.save(&raw).unwrap()).unwrap();
        assert!(state.finished(42).is_some());
        assert_eq!(state.active, Some(9));
        assert!(state.finished(42).is_none());
        assert_eq!(state.playback, Playback::Stopped);
        assert_eq!(state.active, None);
        state.cycle_repeat();
        assert_eq!(state.repeat, RepeatMode::All);
        state.start(42).unwrap();
        state.next(true, 42).unwrap();
        state.next(true, 42).unwrap();
        assert!(state.finished(42).is_some());
        assert_eq!(state.active, Some(0));
        state.cycle_repeat();
        assert_eq!(state.repeat, RepeatMode::One);
        assert!(state.finished(42).is_some());
        assert_eq!(state.active, Some(0));
        assert!(state.next(true, 42).is_some());
        assert_eq!(state.active, Some(3));
        state.cycle_repeat();
        assert_eq!(state.repeat, RepeatMode::Off);
    }

    #[test]
    fn shuffle_visits_each_disc_once_and_inventory_changes_update_queue() {
        let (_, mut state) = playlist();
        state.shuffle = true;
        assert!(state.start(42).is_some());
        let active = state.active.unwrap();
        let mut seen = vec![active];
        while state.finished(42).is_some() {
            seen.push(state.active.unwrap());
        }
        seen.sort_unstable();
        assert_eq!(seen, vec![0, 3, 9]);

        state.shuffle = false;
        assert!(state.start(42).is_some());
        let mut slots = state.discs.clone();
        slots[3] = None;
        slots[5] = marker("minecraft:music_disc_stal");
        assert!(state.replace_discs(&slots));
        assert!(state.finished(42).is_some());
        assert_eq!(state.active, Some(9));
        assert!(state.finished(42).is_some());
        assert_eq!(state.active, Some(5));
        assert!(state.finished(42).is_none());
    }

    #[test]
    fn previous_after_shuffle_toggle_preserves_rebuilt_queue() {
        let (raw, mut state) = playlist();
        state.start(42).unwrap();
        state.next(true, 42).unwrap();
        assert_eq!(state.active, Some(3));
        // Turning shuffle off rebuilds in slot order, excluding the active
        // disc but retaining previously played tracks in history.
        state.toggle_shuffle(42);
        assert!(state.shuffle);
        state.toggle_shuffle(42);
        assert!(!state.shuffle);
        state.previous().unwrap();
        assert_eq!(state.active, Some(0));
        state = Jukebox::load(&state.save(&raw).unwrap()).unwrap();
        for index in [3, 0, 9] {
            state.next(false, 42).unwrap();
            assert_eq!(state.active, Some(index));
        }
        assert!(state.next(false, 42).is_none());
    }

    #[test]
    fn rebuilt_playlist_and_full_history_survive_serialization() {
        let (raw, mut state) = playlist();
        state.discs.fill(marker("minecraft:music_disc_cat"));
        state.start(42).unwrap();
        for _ in 0..12 {
            state.next(true, 42).unwrap();
        }
        state.toggle_shuffle(42);
        for _ in 0..12 {
            state.previous().unwrap();
        }
        assert_eq!(state.pending.len(), 23);
        assert_eq!(Jukebox::load(&state.save(&raw).unwrap()), Some(state));
    }

    #[test]
    fn stopped_playlist_keeps_disc_additions_and_shuffle_preparation() {
        let (raw, mut state) = playlist();
        state.toggle_shuffle(42);
        let prepared = state.pending.clone();
        assert_eq!(prepared.len(), 3);
        let mut slots = state.discs.clone();
        slots[1] = marker("minecraft:music_disc_stal");
        assert!(state.replace_discs(&slots));
        state = Jukebox::load(&state.save(&raw).unwrap()).unwrap();
        state.start(123).unwrap();
        assert_eq!(state.active, Some(prepared[0]));
        for index in [prepared[1], prepared[2], 1] {
            state.finished(123).unwrap();
            assert_eq!(state.active, Some(index));
        }
        assert!(state.finished(123).is_none());
        // A natural finish retains history. An explicit stop forgets it.
        state.start(123).unwrap();
        state.previous().unwrap();
        assert_eq!(state.active, Some(prepared[2]));
        state.stop();
        state.start(123).unwrap();
        assert!(state.previous().is_none());
    }

    #[test]
    fn lost_playback_resumes_pending_tracks_and_retains_history() {
        let (raw, mut state) = playlist();
        state.start(42).unwrap();
        state.next(true, 42).unwrap();
        assert_eq!(state.active, Some(3));

        // A persisted playing state can outlive the native session.
        let mut stale = Jukebox::load(&state.save(&raw).unwrap()).unwrap();
        stale.start(42).unwrap();
        assert_eq!(stale.active, Some(9));
        stale.previous().unwrap();
        assert_eq!(stale.active, Some(0));

        // The keep-alive loss path persists a stopped state with the same
        // queue and history; an explicit stop still clears both.
        state.clear_playing();
        let mut stopped = Jukebox::load(&state.save(&raw).unwrap()).unwrap();
        stopped.start(42).unwrap();
        assert_eq!(stopped.active, Some(9));
        stopped.previous().unwrap();
        assert_eq!(stopped.active, Some(0));
        stopped.stop();
        stopped.start(42).unwrap();
        assert!(stopped.previous().is_none());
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
    fn configured_advanced_capacity_preserves_discs_when_reduced() {
        let config: Config = serde_json::from_str(r#"{"size":16}"#).unwrap();
        assert!(config.valid());
        assert!(
            !Config {
                size: 17,
                ..Config::default()
            }
            .valid()
        );
        assert!(
            !Config {
                size: 0,
                ..Config::default()
            }
            .valid()
        );
        let raw = marker("sophisticatedbackpacks:advanced_jukebox_upgrade").unwrap();
        let mut state = Jukebox::load_with_capacity(&raw, config.size).unwrap();
        assert_eq!(state.discs.len(), 16);
        state.discs[15] = marker("minecraft:music_disc_cat");
        let saved = state.save(&raw).unwrap();
        let mut reduced = Jukebox::load_with_capacity(&saved, 4).unwrap();
        assert_eq!(reduced.discs.len(), 16);
        assert_eq!(
            stack_fields(reduced.discs[15].as_deref().unwrap()),
            stack_fields(state.discs[15].as_deref().unwrap())
        );
        reduced.discs[15] = None;
        let saved = reduced.save(&raw).unwrap();
        assert_eq!(
            Jukebox::load_with_capacity(&saved, 4).unwrap().discs.len(),
            4
        );
    }

    #[test]
    fn configured_disc_rows_keep_all_slots_below_controls() {
        let config: Config = serde_json::from_str(r#"{"slotsInRow":3}"#).unwrap();
        assert!(config.valid());
        assert!(
            !Config {
                slots_in_row: 0,
                ..config
            }
            .valid()
        );
        assert!(
            !Config {
                slots_in_row: 7,
                ..config
            }
            .valid()
        );
        assert_eq!(
            slots_for_width(7, config.slots_in_row).collect::<Vec<_>>(),
            vec![0, 1, 2, 9, 10, 11, 18]
        );
        for count in 1..=16 {
            for width in 1..=6 {
                let slots: Vec<_> = slots_for_width(count, width).collect();
                assert_eq!(slots.len(), count);
                assert!(slots.windows(2).all(|pair| pair[0] < pair[1]));
                assert!(slots.iter().all(|&slot| slot < 45));
            }
        }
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

    #[test]
    fn editing_active_disc_metadata_preserves_playback_and_queue() {
        let (raw, mut state) = playlist();
        state.start(42).unwrap();
        let track = state.next(true, 42).unwrap();
        let mut slots = state.discs.clone();
        let mut fields = stack_fields(slots[3].as_deref().unwrap()).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:jukebox_playable".into(),
                Value::String("minecraft:13".into()),
            )])),
        );
        slots[3] = Some(fastnbt::to_bytes(&fields).unwrap());
        assert!(state.replace_discs(&slots));
        let mut restored = Jukebox::load(&state.save(&raw).unwrap()).unwrap();
        assert_eq!(restored.playback, Playback::Playing);
        assert_eq!(restored.active, Some(3));
        assert_eq!(restored.at(3), Some(track));
        assert_eq!(restored.pending, vec![9]);
        assert_eq!(restored.history, vec![0]);
        restored.finished(42).unwrap();
        assert_eq!(restored.active, Some(9));
    }

    #[test]
    fn removing_active_disc_preserves_pending_playlist_and_history() {
        let (raw, mut state) = playlist();
        state.start(42).unwrap();
        state.next(true, 42).unwrap();
        assert_eq!(state.active, Some(3));

        let mut slots = state.discs.clone();
        slots[3] = None;
        assert!(state.replace_discs(&slots));
        assert_eq!(state.playback, Playback::Stopped);
        assert_eq!(state.active, None);

        let mut restored = Jukebox::load(&state.save(&raw).unwrap()).unwrap();
        restored.start(42).unwrap();
        assert_eq!(restored.active, Some(9));
        restored.previous().unwrap();
        assert_eq!(restored.active, Some(0));
    }
}
