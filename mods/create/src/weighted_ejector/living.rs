//! Native Weighted Ejector activation, separate from the saved item trajectory.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{
        ENTITY_ALIVE, ENTITY_FLYING, ENTITY_HANGING, ENTITY_ITEM, ENTITY_NO_PHYSICS,
        ENTITY_PASSENGER, ENTITY_PLAYER, ENTITY_PUSH_IGNORED, ENTITY_SNEAKING, EntityChange,
        SET_MOTION, SET_ON_GROUND,
    },
    block_physics,
    content::World,
    entities::{self, EntitiesExtension, Entity, EntityView},
    mobs,
};

use super::{Lid, Target};

type Landings = HashMap<Pos, u64>;
static LANDINGS: LazyLock<Mutex<HashMap<usize, Landings>>> = LazyLock::new(Mutex::default);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    block_physics::require()?.require_land()?;
    entities::require()?.require_extension(EntitiesExtension::Carriers)
}

fn actor_view(entity: Entity<'_>) -> Option<EntityView> {
    let flags = entity.flags();
    let skip =
        ENTITY_HANGING | ENTITY_FLYING | ENTITY_PASSENGER | ENTITY_PUSH_IGNORED | ENTITY_NO_PHYSICS;
    let view = entity.view()?;
    (flags & ENTITY_ALIVE != 0 && flags & skip == 0 && view.kind & ENTITY_ITEM == 0).then_some(view)
}

pub(crate) fn on_landed(world: World<'_>, pos: Pos, state: u32, entity: Entity<'_>) {
    // Suppress your own bounce, not a different occupant's activation.
    if entity.flags() & ENTITY_SNEAKING != 0 {
        return;
    }
    let Some(view) = actor_view(entity) else {
        return;
    };
    if view.position[1].floor() as i32 != pos.y || world.has_neighbor_signal(pos) {
        return;
    }
    let Some(crate::kinetics::Kind::WeightedEjector(facing)) =
        crate::states().and_then(|states| states.kind(state))
    else {
        return;
    };
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return;
    };
    let Some((_, saved)) = super::load(&snapshot, facing) else {
        return;
    };
    if snapshot.state != state || saved.state != Lid::Charged || saved.powered {
        return;
    }
    // The midpoint adjustment belongs only to the released saved H=0 route.
    // A normal aimed pad launches outright and centers in the deferred launch.
    if saved.target.horizontal == 0 && view.on_ground {
        let centre = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.9375,
            f64::from(pos.z) + 0.5,
        ];
        let delta: [f64; 3] = std::array::from_fn(|i| centre[i] - view.position[i]);
        entity.change(&EntityChange {
            mask: SET_MOTION | SET_ON_GROUND,
            motion: [0.0, -0.125, 0.0],
            ..EntityChange::default()
        });
        if delta.iter().map(|d| d * d).sum::<f64>() > 0.25_f64.powi(2) {
            entity.set_position(std::array::from_fn(|i| view.position[i] + 0.5 * delta[i]));
            return;
        }
    }
    // The movement callback may re-enter while a Create world tick holds
    // its machine state. Only queue this cell's current native incarnation.
    LANDINGS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(world.id())
        .or_default()
        .insert(pos, snapshot.incarnation);
}

pub(super) fn take_landings(world: World<'_>) -> Landings {
    LANDINGS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&world.id())
        .unwrap_or_default()
}

pub(super) fn occupants(world: World<'_>, pos: Pos) -> Vec<i32> {
    let Some(entities) = crate::ENTITIES.get() else {
        return Vec::new();
    };
    let [x, y, z] = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    entities
        .entities_matching(
            world,
            [x + 0.0625, y, z + 0.0625],
            [x + 0.9375, y + 1.0, z + 0.9375],
            -1,
            ENTITY_PUSH_IGNORED | ENTITY_PASSENGER | ENTITY_NO_PHYSICS,
        )
        .into_iter()
        .filter(|&id| {
            entities.with_entity(world, id, |entity| actor_view(entity).is_some()) == Some(true)
        })
        .collect()
}

pub(super) fn launch(world: World<'_>, pos: Pos, target: Target, occupants: Vec<i32>) {
    let (Some(entities), Some(trajectory), Some([x, _, z])) = (
        crate::ENTITIES.get(),
        target.trajectory(),
        crate::kinetics::FACES.get(usize::from(target.facing)),
    ) else {
        return;
    };
    let [horizontal, vertical] = trajectory.launch_motion();
    let motion = [
        f64::from(*x) * horizontal,
        vertical,
        f64::from(*z) * horizontal,
    ];
    // The released check uses configured Euclidean range, not the
    // larger rounded number in the advancement's tooltip.
    let maxed = target.horizontal.pow(2) + target.vertical.pow(2) >= 625;
    for id in occupants {
        entities.with_entity(world, id, |entity| {
            let Some(view) = actor_view(entity) else {
                return;
            };
            entity.set_position([
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 1.0,
                f64::from(pos.z) + 0.5,
            ]);
            let motion = if view.kind & ENTITY_PLAYER != 0 {
                glide_from_ejector(entity, target.facing, motion)
            } else {
                motion
            };
            if entity.change(&EntityChange {
                mask: SET_MOTION | SET_ON_GROUND,
                motion,
                ..EntityChange::default()
            }) && maxed
                && view.kind & ENTITY_PLAYER != 0
                && !entity.is_simulated_player()
                && let Ok(mobs) = mobs::require()
            {
                mobs.award_advancement(entity, "create:ejector_maxed", "0");
            }
        });
    }
}

fn glide_from_ejector(entity: Entity<'_>, facing: u8, motion: [f64; 3]) -> [f64; 3] {
    // Java player inventory chest equipment (not the held item or hotbar).
    let has_elytra = entity
        .player_inventory_stack(38)
        .and_then(|stack| fastnbt::from_bytes::<fastnbt::Value>(&stack).ok())
        .is_some_and(|stack| {
            crate::processing_recipes::item_id(&stack) == Some("minecraft:elytra")
        });
    if !has_elytra {
        return motion;
    }
    let yaw = match facing {
        2 => 180.0,
        3 => 0.0,
        4 => 90.0,
        5 => -90.0,
        _ => return motion,
    };
    if !entity.set_player_look(yaw, -35.0) {
        return motion;
    }
    entity.change(&EntityChange {
        mask: SET_ON_GROUND,
        ..EntityChange::default()
    });
    // Vanilla retains authority over admission, damage and landing. In
    // particular it may immediately refuse a worn-out glider; the authored
    // Elytra launch still aimed and reduced its movement based on the item.
    entity.try_start_player_glide();
    motion.map(|part| part * 0.75)
}
