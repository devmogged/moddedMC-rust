//! Nuclear Siren activation, presentation and natural cinder pedestals.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use crate::nuclear_furnace;
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError,
    content::{self, Content, ContentEvent, World, WorldExtension},
    entities::{self, Entity},
    mobs,
    stacks::{self, Displays, ItemDisplay},
    worldgen_configured_features::{Context, Region},
};

pub(crate) const ID: &str = "alexscaves:nuclear_siren";
const IDLE_MODEL: &str = "alexscaves:moddedmc/parts/nuclear_siren_idle";
const SOUND_MODEL: &str = "alexscaves:moddedmc/parts/nuclear_siren_loop";
const FADE_TICKS: u64 = 20;

const FURNACE_RANGE: i64 = 128;
const SEARCH_INTERVAL: u64 = 20;
const REMOTE_RANGE: u32 = 256;
const SIGNAL_EXPIRY: i64 = 20;
type RemoteKey = (&'static str, Pos);
#[derive(Clone, Copy, PartialEq, Eq)]
struct Observation {
    id: i32,
    uuid: [u8; 16],
    seen: i64,
    until_stopped: bool,
}

impl Observation {
    fn can_still_sound(self, now: i64) -> bool {
        self.until_stopped || self.seen.saturating_add(SIGNAL_EXPIRY) > now
    }

    fn matches_identity(self, id: i32, uuid: Option<[u8; 16]>) -> bool {
        self.id == id && uuid == Some(self.uuid)
    }
}

type RemoteObservations = HashMap<RemoteKey, Vec<Observation>>;
static REMOTE_ALERTS: LazyLock<Mutex<RemoteObservations>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const FURNACE_KEYS: [&str; 3] = ["NearestFurnaceX", "NearestFurnaceY", "NearestFurnaceZ"];

#[derive(Default)]
struct Siren {
    id: Option<i32>,
    furnace: Option<Pos>,
    age: u64,
    active: bool,
    just_loaded: bool,
    powered: bool,
    full_volume_at: Option<u64>,
}

#[derive(Default)]
struct Loaded {
    sirens: HashMap<Pos, Siren>,
    furnaces: Vec<Pos>,
}

type DimensionEmitters = HashMap<&'static str, Loaded>;
static EMITTERS: LazyLock<Mutex<DimensionEmitters>> = LazyLock::new(Mutex::default);
static HAS_EMITTERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DISPLAYS: OnceLock<Displays> = OnceLock::new();
struct Markers {
    idle: Vec<u8>,
    starting: Vec<u8>,
    active: Vec<u8>,
}
static MARKERS: OnceLock<Markers> = OnceLock::new();

static STATES: OnceLock<[[Option<u32>; 2]; 2]> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_dynamic_comparator_output()?;
    content.require_extension(WorldExtension::ContentEntityTransaction)?;
    mobs::require()?.require_extension(mobs::MobsExtension::Taming)?;
    let _ = DISPLAYS.set(stacks::require_displays()?);
    Ok(())
}

pub(crate) fn register() -> Result<(), RegistrationError> {
    let marker = |model: &str, full_volume| {
        fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 1i32,
            "components": {
                "minecraft:item_model": model,
                "minecraft:custom_data": {"moddedmc:loop_full_volume": full_volume}
            }
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)
    };
    MARKERS
        .set(Markers {
            idle: marker(IDLE_MODEL, 0i8)?,
            starting: marker(SOUND_MODEL, 0i8)?,
            active: marker(SOUND_MODEL, 1i8)?,
        })
        .map_err(|_| RegistrationError::InvalidDefinition)
}

fn power(state: u32) -> Option<bool> {
    let content = crate::CONTENT.get()?;
    let states = STATES.get_or_init(|| {
        [false, true].map(|powered| {
            [false, true]
                .map(|wet| content.state(&format!("{ID}[powered={powered},waterlogged={wet}]")))
        })
    });
    if states[1].contains(&Some(state)) {
        Some(true)
    } else {
        states[0].contains(&Some(state)).then_some(false)
    }
}

fn tracked_furnace(world: World<'_>, pos: Pos) -> Option<Pos> {
    let nbt = fastnbt::from_bytes::<HashMap<String, Value>>(&world.entity(pos)?).ok()?;
    let [Some(x), Some(y), Some(z)] = FURNACE_KEYS.map(|key| match nbt.get(key) {
        Some(Value::Int(n)) => Some(*n),
        _ => None,
    }) else {
        return None;
    };
    Some(Pos { x, y, z })
}

fn save_furnace(world: World<'_>, pos: Pos, furnace: Option<Pos>) -> bool {
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return false;
    };
    let Ok(mut nbt) = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt) else {
        return false;
    };
    if power(snapshot.state).is_none() {
        return false;
    }
    if let Some(target) = furnace {
        for (key, value) in FURNACE_KEYS.into_iter().zip([target.x, target.y, target.z]) {
            nbt.insert(key.into(), Value::Int(value));
        }
    } else {
        for key in FURNACE_KEYS {
            nbt.remove(key);
        }
    }
    fastnbt::to_bytes(&nbt).is_ok_and(|bytes| world.compare_entity(pos, &snapshot, &bytes))
}

/// A released Nucleeper alerts within the ten-tick search sphere. After the
/// actual live contact, the Siren follows that source until it disarms or is removed.
/// This observation is never saved as redstone or across an unloaded Siren.
pub(crate) fn remote_nucleeper(world: World<'_>, mob: Entity<'_>) {
    notify_source(world, mob, true);
}

pub(crate) fn remote_source(world: World<'_>, mob: Entity<'_>) {
    notify_source(world, mob, false);
}

/// The beam alerts while preparing. Each notified siren follows the
/// actual live source until its own stop predicate, including during firing.
pub(crate) fn remote_tremorzilla(world: World<'_>, mob: Entity<'_>) {
    notify_source(world, mob, true);
}

fn notify_source(world: World<'_>, mob: Entity<'_>, until_stopped: bool) {
    let (Some(dimension), Some(now), Some(view), Some(uuid)) = (
        world.dimension_id(),
        world.game_time(),
        mob.view(),
        mobs::require().ok().and_then(|api| api.uuid(mob)),
    ) else {
        return;
    };
    let origin = Pos::from_coords(view.position);
    let positions = {
        let loaded = EMITTERS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(entry) = loaded.get(dimension) else {
            return;
        };
        entry
            .sirens
            .keys()
            .copied()
            .filter(|pos| {
                [
                    pos.x.abs_diff(origin.x),
                    pos.y.abs_diff(origin.y),
                    pos.z.abs_diff(origin.z),
                ]
                .into_iter()
                .map(|n| u64::from(n).pow(2))
                .sum::<u64>()
                    <= u64::from(REMOTE_RANGE).pow(2)
            })
            .collect::<Vec<_>>()
    };
    let mut book = REMOTE_ALERTS.lock().unwrap_or_else(PoisonError::into_inner);
    for pos in positions {
        let row = book.entry((dimension, pos)).or_default();
        let id = mob.id();
        row.retain(|source| source.can_still_sound(now) && source.id != id);
        row.push(Observation {
            id,
            uuid,
            seen: now,
            until_stopped,
        });
    }
}

fn remote_active(world: World<'_>, pos: Pos) -> bool {
    let (Some(dimension), Some(now), Ok(native), Ok(identities)) = (
        world.dimension_id(),
        world.game_time(),
        entities::require(),
        mobs::require(),
    ) else {
        return false;
    };
    // Never hold this (or the Siren display registry) across a native actor lookup.
    let key = (dimension, pos);
    let sources = {
        let mut book = REMOTE_ALERTS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(row) = book.get_mut(&key) else {
            return false;
        };
        row.retain(|source| source.can_still_sound(now));
        if row.is_empty() {
            book.remove(&key);
            return false;
        }
        row.clone()
    };
    let mut active = false;
    let mut stopped = Vec::new();
    for observation in sources {
        if active && !observation.until_stopped {
            continue;
        }
        let sounding =
            native
                .with_entity(world, observation.id, |source| {
                    if !observation.matches_identity(source.id(), identities.uuid(source)) {
                        return false;
                    }
                    match crate::mob_catalog::logical_entity_id(source) {
                        crate::nucleeper::ID => crate::nucleeper::is_sounding(world, source),
                        crate::tremorzilla::ID => crate::tremorzilla::is_sounding_sirens(source),
                        _ => crate::nuclear_bomb::is_primed(source),
                    }
                })
                .unwrap_or(false);
        active |= sounding;
        if !sounding && observation.until_stopped {
            stopped.push(observation);
        }
    }
    if !stopped.is_empty() {
        let mut book = REMOTE_ALERTS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(row) = book.get_mut(&key) {
            row.retain(|observation| !stopped.contains(observation));
            if row.is_empty() {
                book.remove(&key);
            }
        }
    }
    active
}

pub(crate) fn comparator(world: World<'_>, pos: Pos, state: u32) -> Option<u8> {
    let active = power(state)?
        || tracked_furnace(world, pos)
            .is_some_and(|target| nuclear_furnace::is_critical(world, target))
        || remote_active(world, pos);
    Some(if active { 15 } else { 0 })
}

impl Siren {
    fn tick(
        &mut self,
        world: World<'_>,
        pos: Pos,
        furnaces: &[Pos],
        displays: Displays,
        markers: &Markers,
    ) {
        self.age += 1;
        let mut furnace = self
            .furnace
            .filter(|&target| nuclear_furnace::is_critical(world, target));
        if furnace.is_none() && self.age.is_multiple_of(SEARCH_INTERVAL) {
            furnace = furnaces.iter().copied().find(|target| {
                let distance: i64 = [pos.x - target.x, pos.y - target.y, pos.z - target.z]
                    .map(|n| i64::from(n).pow(2))
                    .into_iter()
                    .sum();
                distance <= FURNACE_RANGE.pow(2) && nuclear_furnace::is_critical(world, *target)
            });
        }
        if self.furnace != furnace {
            // Comparator reads can run synchronously during invalidation. Both paths
            // must use the committed target, even if another edit won the transaction.
            if save_furnace(world, pos, furnace) {
                self.furnace = furnace;
            } else {
                self.furnace = tracked_furnace(world, pos);
                furnace = self
                    .furnace
                    .filter(|&target| nuclear_furnace::is_critical(world, target));
            }
        }
        let active = self.powered || furnace.is_some() || remote_active(world, pos);
        let changed = active != self.active;
        if changed {
            self.active = active;
            self.full_volume_at = (active && !self.just_loaded).then_some(self.age + FADE_TICKS);
        }
        if changed || self.just_loaded {
            // A saved wire can still reflect an ephemeral alarm from before
            // shutdown. Reconcile it with the actual loaded sources once.
            world.update_comparator_output(pos);
        }
        self.just_loaded = false;
        let at_full = self.full_volume_at == Some(self.age);
        if !changed && !at_full && self.id.is_some() {
            return;
        }
        let marker = if !active {
            &markers.idle
        } else if self
            .full_volume_at
            .is_some_and(|deadline| self.age < deadline)
        {
            &markers.starting
        } else {
            &markers.active
        };
        if self
            .id
            .is_some_and(|id| displays.set_item(world, id, marker))
        {
            return;
        }
        self.id = displays.spawn_item(
            world,
            marker,
            &ItemDisplay {
                position: [pos.x, pos.y, pos.z].map(|value| f64::from(value) + 0.5),
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
                context: 0,
                interpolation: 0,
            },
        );
    }
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_EMITTERS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (Some(&displays), Some(markers), Some(dimension)) =
        (DISPLAYS.get(), MARKERS.get(), world.dimension_id())
    else {
        return;
    };
    let mut by_dimension = EMITTERS.lock().unwrap_or_else(PoisonError::into_inner);
    let Loaded { sirens, furnaces } = by_dimension.entry(dimension).or_default();
    for event in events {
        let pos = event.position;
        let unloaded = event.reason == content::UNLOADED;
        if !unloaded && nuclear_furnace::is_core(event.state) {
            if !furnaces.contains(&pos) {
                furnaces.push(pos);
            }
        } else if unloaded || nuclear_furnace::is_core(event.previous) {
            furnaces.retain(|target| *target != pos);
        }
        if let Some(powered) = power(event.state).filter(|_| !unloaded) {
            let siren = sirens.entry(pos).or_insert_with(|| Siren {
                furnace: tracked_furnace(world, pos),
                just_loaded: event.reason == content::LOADED,
                ..Siren::default()
            });
            siren.powered = powered;
        } else if let Some(siren) = sirens.remove(&pos) {
            REMOTE_ALERTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&(dimension, pos));
            if let Some(id) = siren.id {
                displays.remove(world, id);
            }
            if !unloaded && siren.active {
                world.update_comparator_output(pos);
            }
        }
    }
    for (&pos, siren) in sirens {
        siren.tick(world, pos, furnaces, displays, markers);
    }
    HAS_EMITTERS.store(
        by_dimension
            .values()
            .any(|l| !l.sirens.is_empty() || !l.furnaces.is_empty()),
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub(crate) fn generate(region: &mut Region<'_>, context: Context<'_>) -> bool {
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    let mut pos = context.origin;
    if !region.face_sturdy(
        Pos {
            y: pos.y - 1,
            ..pos
        },
        1,
    ) {
        return false;
    }
    let [Some(cinder), Some(wall), Some(fence), Some(siren)] = [
        "alexscaves:cinder_block",
        "alexscaves:cinder_block_wall[up=true,east=none,north=none,south=none,west=none,waterlogged=false]",
        "minecraft:dark_oak_fence",
        "alexscaves:nuclear_siren[powered=false,waterlogged=false]",
    ]
    .map(|id| content.state(id))
    else {
        return false;
    };
    let mut concrete = 0;
    while let Some(old) = region.read(pos) {
        if concrete > 0
            && !region.has_water(pos)
            && !crate::worldgen::block_id(old)
                .is_some_and(|id| matches!(id.as_str(), "alexscaves:acid" | "minecraft:lava"))
        {
            break;
        }
        region.replace(pos, old, cinder);
        pos.y += 1;
        concrete += 1;
    }
    if let Some(old) = region.read(pos) {
        region.replace(pos, old, wall);
    }
    pos.y += 1;
    let mut fences = 0;
    while fences < 1 + crate::worldgen::roll(region, 2) {
        if let Some(old) = region.read(pos) {
            region.replace(pos, old, fence);
        }
        pos.y += 1;
        fences += 1;
    }
    region
        .read(pos)
        .is_some_and(|old| region.replace(pos, old, siren))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_remote_observation_preserves_live_contact_but_not_reused_id() {
        let observed = Observation {
            id: 17,
            uuid: [42; 16],
            seen: 10,
            until_stopped: true,
        };
        assert!(observed.can_still_sound(100));
        assert!(observed.matches_identity(17, Some([42; 16])));
        assert!(!observed.matches_identity(17, Some([43; 16])));
        assert!(!observed.matches_identity(18, Some([42; 16])));
        assert!(!observed.matches_identity(17, None));

        let transient = Observation {
            until_stopped: false,
            ..observed
        };
        assert!(transient.can_still_sound(29));
        assert!(!transient.can_still_sound(30));
    }
}
