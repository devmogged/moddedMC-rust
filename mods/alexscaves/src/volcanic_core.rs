//! Ominous Catalysts awaken an actual native Luxtructosaurus at a loaded
//! Volcanic Core. Idle cores do not scan the world for items.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{BlockUpdate, ENTITY_LIVING, EntityChange, SET_MOTION, UNLOADED_STATE, UPDATE_CLIENTS},
    block_ticks::{self, ScheduledBlock},
    containers,
    content::{
        Content, ContentEvent, EntitySnapshot, LOADED, MOVED_STATE_CHANGED, STATE_CHANGED,
        UNLOADED, World, WorldExtension,
    },
    entities::{self, Entity},
    equipment::{self, Slot},
    mobs,
    player_transactions::BlockEntityEdit,
    stacks::{self, GroundItemTick},
    tags, worldgen_lookup,
};

use crate::{CONTENT, abyssal_altar::Nbt, release_saved_fields::volcanic_core::SavedFields};

pub(crate) const CORE: &str = crate::release_machine_owners::VOLCANIC_CORE[0];
const COOLED: &str = "alexscaves:flood_basalt";
const CATALYST: &str = crate::release_ground_routes::OMINOUS_CATALYST_DROP_ITEMS[0];
const BOSS: &str = "alexscaves:luxtructosaurus";
const PAID: &str = "moddedmc:PendingVolcanoAwakening";
const AWAKENING: &str = "alexscaves:summon_luxtructosaurus";
const WAIT: i32 = 24_000;
const SOFTEN: f64 = 0.8_f32 as f64;
const PULL: f64 = 0.2_f32 as f64;
const EAT_DISTANCE: f32 = 0.66;

#[derive(Default)]
struct Pending {
    items: HashSet<i32>,
    cooling: HashSet<Pos>,
}

static WORK: Mutex<Option<HashMap<&'static str, Pending>>> = Mutex::new(None);
static LOADED_CORES: Mutex<Option<HashMap<&'static str, HashSet<Pos>>>> = Mutex::new(None);
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::FluidId)?;
    content.require_extension(WorldExtension::CompareTransition)?;
    content.require_extension(WorldExtension::Random)?;
    block_ticks::require()?.require_neighbor()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    block_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<HotCore>(registry, CORE)?;
    if containers::require_ground_block_entity_insert().is_err() {
        return Ok(());
    }
    mobs::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_criterion_trigger(registry, AWAKENING)?;
    let ground = stacks::require_ground_entities()
        .and_then(stacks::GroundEntities::require_item_tick)
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    crate::release_ground_routes::ominous_catalyst_drop(
        ground,
        registry,
        f64::INFINITY,
        schedule_item,
    )
}

struct HotCore;

impl ScheduledBlock for HotCore {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(schedule_cooling);
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(schedule_cooling);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let Some(basalt) = CONTENT.get().and_then(|content| content.state(COOLED)) else {
            return;
        };
        match lava_support(world, pos) {
            Some(false) => {
                world.compare_transition(
                    BlockUpdate {
                        position: pos,
                        state: basalt,
                        flags: UPDATE_CLIENTS,
                    },
                    state,
                    None,
                );
            }
            // Do not read unloaded terrain as dry or generate its chunk. A pending
            // native tick will recheck when the other side becomes available.
            None => schedule_cooling(world, pos, state),
            Some(true) => {}
        }
    }
}

fn schedule_cooling(world: World<'_>, pos: Pos, _: u32) {
    if lava_support(world, pos) != Some(true)
        && let (Some(delay), Ok(ticks)) = (world.random_int(40), block_ticks::require())
    {
        ticks.schedule(world, pos, 60 + delay as u32);
    }
}

fn lava_support(world: World<'_>, pos: Pos) -> Option<bool> {
    let tags = tags::require().ok()?;
    let mut wet = 0;
    let mut dry = 0;
    for face in 0..crate::neodymium::FACES.len() {
        let neighbor = crate::neodymium::relative(pos, face);
        if world.block_state(neighbor).is_none() {
            continue;
        }
        if world
            .fluid_id(neighbor)
            .is_some_and(|fluid| tags.contains("fluid", "minecraft:lava", &fluid))
        {
            wet += 1;
        } else {
            dry += 1;
        }
    }
    if wet > 3 {
        Some(true)
    } else if dry >= 3 {
        Some(false)
    } else {
        None
    }
}

/// Released entityInside: the resident Core never burns native fire-immune
/// creatures, Frost Walker's wearer, or an actor that is not living.
pub(crate) fn inside(state: u32, entity: Entity<'_>) -> bool {
    static CORE_STATE: OnceLock<u32> = OnceLock::new();
    let core = CORE_STATE.get_or_init(|| {
        CONTENT
            .get()
            .and_then(|content| content.state(CORE))
            .unwrap_or(UNLOADED_STATE)
    });
    if state != *core || state == UNLOADED_STATE {
        return false;
    }
    // A host that cannot report true native immunity keeps the old safe no-contact behavior.
    if entity.fire_immune() == Some(false)
        && entity
            .view()
            .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
        && let (Ok(gear), Ok(mobs)) = (equipment::require(), mobs::require())
        && gear.require_living_slot_wear().is_ok()
        && !gear
            .living_slot_stack(entity, Slot::Feet)
            .as_deref()
            .is_some_and(frost_walker)
    {
        entity.hurt("minecraft:hot_floor", 1.0);
        mobs.set_on_fire(entity, 60);
    }
    true
}

fn frost_walker(boots: &[u8]) -> bool {
    crate::weapon_enchantments::level_in_archive(boots, "minecraft:frost_walker") > 0
}

fn schedule(world: World<'_>, f: impl FnOnce(&mut Pending)) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let mut all = WORK.lock().unwrap_or_else(PoisonError::into_inner);
    f(all
        .get_or_insert_with(HashMap::new)
        .entry(dimension)
        .or_default());
    ACTIVE.store(true, Ordering::Release);
}

fn schedule_item(context: GroundItemTick<'_>) {
    schedule(context.world, |next| {
        next.items.insert(context.item.id());
    });
}

fn snapshot(world: World<'_>, at: Pos) -> Option<(EntitySnapshot, Nbt)> {
    let before = world.entity_snapshot(at)?;
    if CONTENT.get()?.state(CORE)? != before.state {
        return None;
    }
    let nbt = fastnbt::from_bytes(&before.nbt).ok()?;
    Some((before, nbt))
}

fn remaining(nbt: &Nbt) -> i32 {
    SavedFields::read(nbt).cooldown.max(0)
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() && !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    track_cores(world, dimension, events);
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let work = {
        let mut all = WORK.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(worlds) = all.as_mut() else { return };
        let work = worlds.remove(dimension);
        ACTIVE.store(!worlds.is_empty(), Ordering::Release);
        work
    };
    let Some(Pending { items, cooling }) = work else {
        return;
    };
    // Only paid cores tick. A cold-loaded pending spawn is retried before
    // counting down the remaining loaded ticks.
    for at in cooling {
        if advance(world, at).is_some_and(|remain| remain > 0) {
            schedule(world, |entry| {
                entry.cooling.insert(at);
            });
        }
    }
    if !items.is_empty()
        && let Ok(entities) = entities::require()
    {
        let cores: Vec<_> = LOADED_CORES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|worlds| worlds.get(dimension))
            .into_iter()
            .flatten()
            .copied()
            .collect();
        if cores.is_empty() {
            return;
        }
        for item in items {
            entities.with_entity(world, item, |entity| charge(world, entity, &cores));
        }
    }
}

fn track_cores(world: World<'_>, dimension: &'static str, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Some(state) = CONTENT.get().and_then(|content| content.state(CORE)) else {
        return;
    };
    for event in events.iter().filter(|event| {
        matches!(
            event.reason,
            LOADED | UNLOADED | STATE_CHANGED | MOVED_STATE_CHANGED
        ) && (event.state == state || event.previous == state)
    }) {
        let present = if event.reason == UNLOADED || event.state != state {
            None
        } else {
            snapshot(world, event.position)
        };
        {
            let mut worlds = LOADED_CORES.lock().unwrap_or_else(PoisonError::into_inner);
            if present.is_some() {
                worlds
                    .get_or_insert_with(HashMap::new)
                    .entry(dimension)
                    .or_default()
                    .insert(event.position);
            } else if let Some(cores) = worlds.as_mut().and_then(|all| all.get_mut(dimension)) {
                cores.remove(&event.position);
            }
        }
        if present.is_some_and(|(_, nbt)| remaining(&nbt) > 0) {
            schedule(world, |entry| {
                entry.cooling.insert(event.position);
            });
        }
    }
}

fn advance(world: World<'_>, at: Pos) -> Option<i32> {
    let (before, mut nbt) = snapshot(world, at)?;
    let left = remaining(&nbt);
    if left <= 0 {
        return None;
    }
    if matches!(nbt.get(PAID), Some(Value::Byte(1))) {
        if let Some(position) = summit(world, at)
            && let (Ok(api), Ok(entities)) = (mobs::require(), entities::require())
        {
            nbt.remove(PAID);
            let next = fastnbt::to_bytes(&nbt).ok()?;
            if world.compare_entity(at, &before, &next) {
                if let Some(boss) = api.spawn(world, BOSS, position) {
                    entities.with_entity(world, boss, |mob| {
                        api.make_persistent(mob);
                        crate::luxtructosaurus::awaken(world, mob);
                    });
                    credit_awakening(world, at, api, entities);
                } else if let Some((current, mut record)) = snapshot(world, at)
                    && current.incarnation == before.incarnation
                    && record == nbt
                {
                    record.insert(PAID.to_owned(), Value::Byte(1));
                    world.compare_entity(at, &current, &fastnbt::to_bytes(&record).ok()?);
                }
            }
        }
        return Some(left);
    }
    let after = left - 1;
    SavedFields { cooldown: after }.write_to(&mut nbt);
    let bytes = fastnbt::to_bytes(&nbt).ok()?;
    // A changed preimage must be reread on the next actual serial tick.
    Some(if world.compare_entity(at, &before, &bytes) {
        after
    } else {
        left
    })
}

fn credit_awakening(world: World<'_>, core: Pos, mobs: mobs::Mobs, entities: entities::Entities) {
    let center = center(core);
    // The released box is centered on the Core, not the actual spawn point,
    // and excludes spectators, not Creative. Native hit selection for players
    // is exactly non-spectator and still present.
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            if player.is_pickable() == Some(true)
                && player
                    .body()
                    .is_some_and(|body| inside_bounds(center, body.min, body.max))
            {
                mobs.fire_criterion_trigger(player, AWAKENING, "{}");
            }
        });
    }
}

fn charge(world: World<'_>, item: Entity<'_>, cores: &[Pos]) -> Option<()> {
    let at = item.view()?;
    let body = item.body()?;
    let stacks = stacks::require().ok()?;
    let raw = stacks.entity_stack(item)?;
    let stack: Nbt = fastnbt::from_bytes(&raw).ok()?;
    if !matches!(stack.get("id"), Some(Value::String(name)) if name == CATALYST) {
        return None;
    }
    let mut candidates: Vec<_> = cores
        .iter()
        .filter_map(|&pos| {
            let center = center(pos);
            if !inside_bounds(center, body.min, body.max) {
                return None;
            }
            let delta = offset(center, at.position);
            let distance = (distance_squared(delta) as f32).sqrt();
            (distance < 100.).then_some((distance, pos, delta))
        })
        .collect();
    candidates.sort_unstable_by(|first, second| {
        first.0.total_cmp(&second.0).then_with(|| {
            (first.1.x, first.1.y, first.1.z).cmp(&(second.1.x, second.1.y, second.1.z))
        })
    });
    let (distance, pos, delta, before, mut nbt) =
        candidates.into_iter().find_map(|(distance, pos, delta)| {
            let (before, nbt) = snapshot(world, pos)?;
            (remaining(&nbt) == 0).then_some((distance, pos, delta, before, nbt))
        })?;
    let motion = attraction(delta, at.motion);
    item.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
    if distance >= EAT_DISTANCE {
        return Some(());
    }

    let tx = containers::require_ground_block_entity_insert().ok()?;
    // Never publish a speculative actor while the physical source is refusing.
    // The payment and obligation are the *same* real ground/block settlement.
    summit(world, pos)?;
    SavedFields { cooldown: WAIT }.write_to(&mut nbt);
    nbt.insert(PAID.to_owned(), Value::Byte(1));
    let after = fastnbt::to_bytes(&nbt).ok()?;
    if !tx.compare(
        world,
        item,
        &raw,
        1,
        BlockEntityEdit {
            position: pos,
            expected: &before,
            replacement: &after,
        },
    ) {
        return None;
    }
    schedule(world, |entry| {
        entry.cooling.insert(pos);
    });
    Some(())
}

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5)
}

fn offset(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|n| from[n] - to[n])
}

fn inside_bounds(center: [f64; 3], min: [f64; 3], max: [f64; 3]) -> bool {
    [20., 100., 20.]
        .into_iter()
        .enumerate()
        .all(|(axis, range)| max[axis] > center[axis] - range && min[axis] < center[axis] + range)
}

fn distance_squared(delta: [f64; 3]) -> f64 {
    delta.into_iter().map(|value| value * value).sum()
}

fn attraction(delta: [f64; 3], old: [f64; 3]) -> [f64; 3] {
    let length = distance_squared(delta).sqrt();
    let pull = if length < 1e-4 { 0. } else { PULL / length };
    std::array::from_fn(|n| delta[n] * pull + old[n] * SOFTEN)
}

fn summit(world: World<'_>, core: Pos) -> Option<[f64; 3]> {
    let (_, world_top) = worldgen_lookup::require().ok()?.height_bounds(world)?;
    let tags = tags::require().ok()?;
    // The release's double loop starts at -5 on both axes *and* stops
    // after that same value. Keep this specific column rather than using
    // a heightmap or searching for the highest rim.
    let mut at = Pos {
        x: core.x - 5,
        y: core.y,
        z: core.z - 5,
    };
    let mut top = core.y;
    while at.y < world_top {
        let mut state = [UNLOADED_STATE];
        if !world.read(&[at], &mut state) || state[0] == UNLOADED_STATE {
            return None;
        }
        let id = crate::worldgen::block_id(state[0])?;
        if !tags.contains("block", "alexscaves:volcano_blocks", &id) {
            break;
        }
        top = at.y;
        at.y = at.y.saturating_add(1);
    }
    Some([
        f64::from(core.x) + 0.5,
        f64::from(top) + 2.,
        f64::from(core.z) + 0.5,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_boss_cooldown_keeps_exact_type_and_paid_marker() {
        let mut nbt = Nbt::new();
        assert_eq!(remaining(&nbt), 0);
        nbt.insert("BossSpawnCooldown".into(), Value::String("wrong".into()));
        assert_eq!(remaining(&nbt), 0);
        nbt.insert("BossSpawnCooldown".into(), Value::Int(-3));
        assert_eq!(remaining(&nbt), 0);
        nbt.insert(PAID.into(), Value::Byte(1));
        SavedFields { cooldown: 17 }.write_to(&mut nbt);
        assert_eq!(remaining(&nbt), 17);
        assert_eq!(nbt.get("BossSpawnCooldown"), Some(&Value::Int(17)));
        assert_eq!(nbt.get(PAID), Some(&Value::Byte(1)));
    }

    #[test]
    fn volcano_attraction_preserves_previous_motion_and_has_strict_box_edges() {
        let velocity = attraction([0., 5., 0.], [1., 2., 3.]);
        assert_eq!(velocity, [SOFTEN, 2. * SOFTEN + PULL, 3. * SOFTEN]);
        assert!(inside_bounds(
            [0.; 3],
            [19.99, 99.99, -20.1],
            [20.25, 100.24, -19.85]
        ));
        assert!(!inside_bounds([0.; 3], [20., 0., 0.], [20.25, 0.25, 0.25]));
        assert!(!inside_bounds(
            [0.; 3],
            [0., 100., 0.],
            [0.25, 100.25, 0.25]
        ));
    }
}
