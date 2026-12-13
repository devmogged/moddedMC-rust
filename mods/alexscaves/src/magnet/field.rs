use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock},
};

use moddedmc_api::{
    InterfaceUnavailable,
    abi::{ENTITY_ITEM, ENTITY_LIVING, ENTITY_PLAYER, EntityChange, EntityView, SET_MOTION},
    content::{self, ContentEvent},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension, Entity},
    equipment::{self, Equipment},
    mobs::{self, Mobs},
    stacks::{self, StacksExtension},
    tags::{self, Tags},
};

use super::{Compound, Pos, STACKS, UNLOADED_STATE, Upgrades, World, decode, ids};

const MAGNETIC_ITEMS: &str = "alexscaves:ferromagnetic_items";
const MAGNETIC_ENTITIES: &str = "alexscaves:ferromagnetic_entities";
const MAGNETIZING: &str = "alexscaves:magnetizing";
const PULL_STRENGTH: f64 = 0.2_f32 as f64;
const SPECTATOR: i32 = 3;
/// The host rejects block reads of more than this many positions at once.
const READ_BATCH: usize = 4096;

struct Api {
    entities: Entities,
    equipment: Equipment,
    effects: Effects,
    mobs: Mobs,
    tags: Tags,
}

static API: OnceLock<Api> = OnceLock::new();
static ACTIVE: LazyLock<Mutex<HashMap<&'static str, HashSet<Pos>>>> = LazyLock::new(Mutex::default);
static HAS_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Carriers)?;
    let equipment = equipment::require()?;
    equipment.require_living_armor()?;
    equipment.require_living_hands()?;
    let effects = effects::require()?;
    effects.require_effect_flags()?;
    stacks::require()?.require_extension(StacksExtension::Match)?;
    let _ = API.set(Api {
        entities,
        equipment,
        effects,
        mobs: mobs::require()?,
        tags: tags::require()?,
    });
    Ok(())
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (Some(api), Some(dimension), Some(states)) = (API.get(), world.dimension_id(), ids())
    else {
        return;
    };
    let mut active = {
        let mut map = ACTIVE.lock().unwrap_or_else(|error| error.into_inner());
        let active = map.remove(dimension).unwrap_or_default();
        if active.is_empty() && events.is_empty() {
            HAS_ACTIVE.store(!map.is_empty(), std::sync::atomic::Ordering::Relaxed);
            return;
        }
        active
    };
    for event in events {
        if decode(event.previous).is_none() && decode(event.state).is_none() {
            continue;
        }
        if event.reason == content::UNLOADED {
            active.remove(&event.position);
            continue;
        }
        let mut state = [UNLOADED_STATE];
        if world.read(&[event.position], &mut state)
            && decode(state[0])
                .is_some_and(|(color, direction)| state[0] == states[color][direction][1])
        {
            active.insert(event.position);
        } else {
            active.remove(&event.position);
        }
    }
    let positions: Vec<Pos> = active.iter().copied().collect();
    for batch in positions.chunks(READ_BATCH) {
        let mut block_states = vec![UNLOADED_STATE; batch.len()];
        if !world.read(batch, &mut block_states) {
            for pos in batch {
                active.remove(pos);
            }
            continue;
        }
        for (&pos, block_state) in batch.iter().zip(block_states) {
            let Some((color, direction)) = decode(block_state) else {
                active.remove(&pos);
                continue;
            };
            if block_state != states[color][direction][1] {
                active.remove(&pos);
                continue;
            }
            if let Some(upgrades) = world
                .block_entity(pos)
                .and_then(|bytes| fastnbt::from_bytes::<Compound>(&bytes).ok())
                .and_then(|nbt| Upgrades::read(&nbt))
            {
                let azure = color == 0;
                let range = upgrades.range() + i32::from(!azure);
                push_entities(world, api, pos, direction, range, azure);
            }
        }
    }
    let mut map = ACTIVE.lock().unwrap_or_else(|error| error.into_inner());
    if !active.is_empty() {
        map.insert(dimension, active);
    }
    HAS_ACTIVE.store(!map.is_empty(), std::sync::atomic::Ordering::Relaxed);
}

fn push_entities(world: World<'_>, api: &Api, pos: Pos, direction: usize, range: i32, azure: bool) {
    let origin = [pos.x, pos.y, pos.z].map(f64::from);
    let center = origin.map(|component| component + 0.5);
    let mut min = origin;
    let mut max = origin.map(|component| component + 1.0);
    // Vanilla directions are ordered in negative/positive pairs, starting with the Y axis.
    let axis = [1, 1, 2, 2, 0, 0][direction];
    if direction & 1 == 0 {
        min[axis] -= f64::from(range);
        max[axis] = origin[axis];
    } else {
        min[axis] += 1.0;
        max[axis] += f64::from(range);
    }
    for id in api.entities.entities_matching(world, min, max, -1, 0) {
        api.entities.with_entity(world, id, |entity| {
            let Some(view) = entity.view() else {
                return;
            };
            if !is_pulled(api, entity, view) {
                return;
            }
            let living = view.kind & ENTITY_LIVING != 0;
            let force = force(center, view.position, azure, living);
            if living {
                entity.reset_fall_distance();
            }
            let motion = std::array::from_fn(|axis| view.motion[axis] + force[axis]);
            entity.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..EntityChange::default()
            });
        });
    }
}

fn is_pulled(api: &Api, entity: Entity<'_>, view: EntityView) -> bool {
    if view.kind & ENTITY_PLAYER != 0
        && api
            .mobs
            .game_mode(entity)
            .is_none_or(|mode| mode == SPECTATOR)
    {
        return false;
    }
    if view.kind & ENTITY_ITEM != 0 {
        return STACKS.get().is_some_and(|stacks| {
            stacks
                .entity_stack(entity)
                .is_some_and(|stack| stacks.in_tag(&stack, MAGNETIC_ITEMS) == Some(true))
        });
    }
    let magnetic_item = |item: &str| api.tags.contains("item", MAGNETIC_ITEMS, item);
    if view.kind & ENTITY_LIVING != 0
        && (api.effects.has_effect(entity, MAGNETIZING) == Some(true)
            || api
                .equipment
                .living_armor(entity)
                .is_some_and(|items| items.iter().any(|item| magnetic_item(item)))
            || [true, false].into_iter().any(|main| {
                api.equipment
                    .living_held_item(entity, main)
                    .as_deref()
                    .is_some_and(magnetic_item)
            }))
    {
        return true;
    }
    api.tags
        .contains("entity_type", MAGNETIC_ENTITIES, entity.type_id())
}

fn force(center: [f64; 3], position: [f64; 3], azure: bool, living: bool) -> [f64; 3] {
    let pull: [f64; 3] = std::array::from_fn(|axis| position[axis] - center[axis]);
    let length = pull.iter().map(|value| value * value).sum::<f64>().sqrt();
    let sign = if azure { 1.0 } else { -1.0 };
    let mut pull = pull.map(|component| component * sign / length.max(1.0));
    if living {
        let abs = pull.map(f64::abs);
        // Equal magnitudes keep the diagonal just as the original's strict comparisons do.
        if let Some(axis) =
            (0..3).find(|&axis| abs[axis] > abs[(axis + 1) % 3] && abs[axis] > abs[(axis + 2) % 3])
        {
            for (other, component) in pull.iter_mut().enumerate() {
                if other != axis {
                    *component = 0.0;
                }
            }
        }
    }
    pull.map(|component| component * PULL_STRENGTH)
}
