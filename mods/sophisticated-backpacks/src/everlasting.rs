//! Dropped everlasting backpacks use the vanilla bubble-column rise, then hover.
use crate::{HOST, Store, everlasting, read_shared, single_bag};
use moddedmc_api::{
    RegistrationError, Registry, abi, content::World, entities::Entity, fluid_world, stacks,
};
use std::{
    hash::{BuildHasher, RandomState},
    sync::{
        LazyLock, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

static NATIVE_ITEM_TICKS: AtomicBool = AtomicBool::new(false);
static FLUID_GEOMETRY: OnceLock<fluid_world::FluidGeometry> = OnceLock::new();
static PARTICLES: LazyLock<RandomState> = LazyLock::new(RandomState::new);

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if let Ok(geometry) = fluid_world::require_geometry() {
        let _ = FLUID_GEOMETRY.set(geometry);
    }
    let Ok(ground) =
        stacks::require_ground_entities().and_then(stacks::GroundEntities::require_item_tick)
    else {
        // Older hosts retain the deployed behavior until they expose item-specific ticking.
        return Ok(());
    };
    crate::release_ground_routes::everlasting_drop(ground, reg, f64::INFINITY, tick_item)?;
    if let Ok(ground) = ground.require_item_fire_immunity() {
        for &id in crate::release_ground_routes::EVERLASTING_DROP_ITEMS {
            // The same canonical installed-wrapper query already guards item loss.
            ground.on_item_fire_immunity(reg, id, crate::item_explosion_immunity)?;
        }
    }
    NATIVE_ITEM_TICKS.store(true, Ordering::Release);
    Ok(())
}

fn tick_item(event: stacks::GroundItemTick<'_>) {
    let now = event.world.game_time().unwrap_or_default() as u64;
    step_drop(event.world, event.item, now, || read_shared(event.world));
}

const PHASE_KEY: &str = "sophisticatedbackpacks:everlasting_phase";
// Named-root NBT compounds containing a single byte named p.
const RISING: &[u8] = &[10, 0, 0, 1, 0, 1, b'p', 1, 0];
const HOVERING: &[u8] = &[10, 0, 0, 1, 0, 1, b'p', 2, 0];

#[derive(Debug, PartialEq)]
enum Motion {
    Unchanged,
    Rise([f64; 3]),
    Hover,
}

fn motion(phase: Option<&[u8]>, wet: Option<bool>, velocity: [f64; 3]) -> Motion {
    if phase == Some(HOVERING) {
        Motion::Unchanged
    } else if wet == Some(true) {
        // Vanilla onInsideBubbleColumn(false): +0.06, capped at 0.7.
        Motion::Rise([velocity[0], (velocity[1] + 0.06).min(0.7), velocity[2]])
    } else if wet == Some(false) && phase == Some(RISING) {
        Motion::Hover
    } else {
        Motion::Unchanged
    }
}

fn below_world(min_y: Option<i32>, y: f64) -> bool {
    min_y.is_some_and(|floor| y < f64::from(floor) + 1.0)
}

// This callback runs before native fluid flags refresh. The same loaded
// geometry used by fluid queries keeps a rising bag moving through the real
// surface, rather than treating a momentary dry flag as the end of the rise.
fn immersed_in_fluid(world: World<'_>, [x, y, z]: [f64; 3]) -> bool {
    let position = moddedmc_api::Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    };
    let wet = world.with_fluid_id(position, |fluid| {
        matches!(
            fluid,
            "minecraft:water"
                | "minecraft:flowing_water"
                | "minecraft:lava"
                | "minecraft:flowing_lava"
        )
    });
    wet == Some(true)
        && FLUID_GEOMETRY
            .get()
            .and_then(|geometry| geometry.heights(world, position))
            .is_some_and(|heights| y < f64::from(position.y) + f64::from(heights.height))
}

fn set_motion(entity: Entity<'_>, velocity: [f64; 3]) -> bool {
    entity.change(&abi::EntityChange {
        mask: abi::SET_MOTION,
        motion: velocity,
        ..Default::default()
    })
}

fn step_drop(
    world: World<'_>,
    entity: Entity<'_>,
    now: u64,
    store: impl FnOnce() -> Option<std::sync::Arc<Store>>,
) {
    let Some(host) = HOST.get() else { return };
    let (Some(raw), Some(view)) = (host.stacks.entity_stack(entity), entity.view()) else {
        return;
    };
    if single_bag(&raw).is_none() || !store().is_some_and(|store| everlasting(&store, &raw)) {
        return;
    }
    let [x, y, z] = view.position;
    let phase = entity.data(PHASE_KEY);
    let reported = entity.water_contact().map(|(water, _, lava)| water || lava);
    let wet = if below_world(world.min_y(), y)
        || reported == Some(true)
        || immersed_in_fluid(world, view.position)
    {
        Some(true)
    } else {
        reported
    };
    match motion(phase.as_deref(), wet, view.motion) {
        Motion::Rise(velocity) => {
            if set_motion(entity, velocity) && phase.as_deref() != Some(RISING) {
                entity.set_data(PHASE_KEY, RISING);
            }
        }
        Motion::Hover => {
            if host.mobs.set_no_gravity(entity, true) && set_motion(entity, [0.0; 3]) {
                entity.set_data(PHASE_KEY, HOVERING);
            }
        }
        Motion::Unchanged => {}
    }
    host.mobs.set_on_fire(entity, 0);
    let id = entity.id();
    if PARTICLES.hash_one((now, id, 0u8)).is_multiple_of(20) {
        let fraction =
            |axis| (PARTICLES.hash_one((now, id, axis)) >> 11) as f64 / (1u64 << 53) as f64;
        host.effects.particles(
            world,
            "minecraft:happy_villager",
            [
                x + 0.5 - fraction(1u8),
                y + fraction(2u8) * 0.5,
                z + 0.5 - fraction(3u8),
            ],
            [0.0, 0.1, 0.0],
            1.0,
            0,
        );
    }
}

pub(super) fn tick(world: World<'_>, now: u64, has_everlasting: bool) {
    let Some(host) = HOST.get() else { return };
    let check_mob_music = now.is_multiple_of(10);
    let scan_items = has_everlasting && !NATIVE_ITEM_TICKS.load(Ordering::Acquire);
    if !scan_items && !check_mob_music {
        return;
    }
    if check_mob_music {
        super::mob_backpacks::reconcile_playing(world, now);
    }
    let mut exclude = abi::ENTITY_HANGING | abi::ENTITY_PUSH_IGNORED | abi::ENTITY_IS_PLAYER;
    if !scan_items {
        exclude |= abi::ENTITY_NON_LIVING | abi::ENTITY_NO_MOD_EQUIPMENT;
    }
    let mut store = None;
    for id in
        host.entities
            .entities_matching(world, [-30_000_001.0; 3], [30_000_001.0; 3], -1, exclude)
    {
        host.entities.with_entity(world, id, |entity| {
            let Some(view) = entity.view() else { return };
            if view.kind & abi::ENTITY_ITEM != 0 {
                if scan_items {
                    step_drop(world, entity, now, || {
                        store.get_or_insert_with(|| read_shared(world)).clone()
                    });
                }
            } else if check_mob_music
                && (view.kind & (abi::ENTITY_PLAYER | abi::ENTITY_LIVING)) == abi::ENTITY_LIVING
            {
                super::mob_backpacks::music_tick(world, entity, now);
            }
        });
    }
    if now.is_multiple_of(20) {
        super::mob_backpacks::retire_music(world);
    }
}
