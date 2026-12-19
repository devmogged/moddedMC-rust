//! Release seafloor contact semantics and actor-dependent Muck collision.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, ENTITY_NO_MOD_EQUIPMENT, ENTITY_NON_LIVING},
    content::{CollisionBox, Content, UNLOADED_STATE, World},
    entities::{self, EntitiesExtension, Entity},
    equipment, tags,
};

pub(crate) const ID: &str = "alexscaves:muck";
const BOOTS: &str = "alexscaves:diving_boots";
const DENIZENS: &str = "alexscaves:seafloor_denizens";
const FULL: CollisionBox = CollisionBox {
    min: [0.0; 3],
    max: [1.0; 3],
};
const SINK: CollisionBox = CollisionBox {
    max: [1.0, 13.0 / 16.0, 1.0],
    ..FULL
};

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_collision_envelope()?;
    let actors = entities::require()?;
    actors.require_registry_id()?;
    actors.require_extension(EntitiesExtension::Movement)?;
    equipment::require()?.require_living_armor()?;
    tags::require()?;
    Ok(())
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    content.set_state_shapes(registry, ID, &[SINK], &[FULL], Some(collision))?;
    content.set_collision_envelope(registry, ID, &FULL)
}

fn ocean_actor(actor: Entity<'_>) -> bool {
    let id = crate::mob_catalog::logical_entity_id(actor);
    if tags::require().is_ok_and(|tags| tags.contains("entity_type", DENIZENS, id)) {
        return true;
    }
    actor.flags() & (ENTITY_NON_LIVING | ENTITY_NO_MOD_EQUIPMENT) == 0
        && equipment::require()
            .ok()
            .and_then(|api| api.living_armor(actor))
            .is_some_and(|armor| armor[3] == BOOTS)
}

unsafe extern "C" fn collision(
    raw: *const abi::CollisionContext,
    boxes: *mut CollisionBox,
    capacity: usize,
) -> usize {
    // SAFETY: the host supplies the callback-scoped context and output buffer.
    let Some(context) = (unsafe { raw.as_ref() }) else {
        return usize::MAX;
    };
    // SAFETY: the handles are borrowed only while this callback is executing.
    let Some((_, actor)) = (unsafe { context.world_and_entity() }) else {
        return usize::MAX;
    };
    if capacity == 0
        || boxes.is_null()
        || !(actor.type_id() == "minecraft:falling_block" || ocean_actor(actor))
    {
        return usize::MAX;
    }
    // SAFETY: the caller supplied at least one writable collision box.
    unsafe { boxes.write(FULL) };
    1
}

fn muck_state() -> Option<u32> {
    static STATE: OnceLock<u32> = OnceLock::new();
    if let Some(&state) = STATE.get() {
        return Some(state);
    }
    let state = crate::CONTENT.get()?.state(ID)?;
    let _ = STATE.set(state);
    Some(state)
}

/// Return true only for our Muck block. The caller keeps the shared contact hook
/// for fluids and other Alex's Caves states.
pub(crate) fn inside(world: World<'_>, pos: Pos, state: u32, actor: Entity<'_>) -> bool {
    if muck_state() != Some(state) {
        return false;
    }
    let Some(view) = actor.view() else {
        return true;
    };
    if actor.flags() & ENTITY_NON_LIVING == 0 {
        let mut sample = [UNLOADED_STATE];
        world.read(&[Pos::from_coords(view.position)], &mut sample);
        if sample[0] != state {
            return true;
        }
    }
    let (new_y, motion) = contact(f64::from(pos.y), view.motion, ocean_actor(actor));
    if let Some(y) = new_y {
        actor.set_position([view.position[0], y, view.position[2]]);
    }
    actor.change(&abi::EntityChange {
        mask: abi::SET_MOTION,
        motion,
        ..Default::default()
    });
    true
}

fn contact(block_y: f64, [x, y, z]: [f64; 3], ocean: bool) -> (Option<f64>, [f64; 3]) {
    if ocean {
        (Some(block_y + 1.0), [x, y + 0.1, z])
    } else {
        (None, [x * 0.85, y, z * 0.85])
    }
}

#[cfg(test)]
#[test]
fn contact_preserves_ordinary_vertical_motion_and_recovers_ocean_actors() {
    assert_eq!(contact(-40., [2., 0., -2.], false), (None, [1.7, 0., -1.7]));
    assert_eq!(
        contact(-40., [2., 0., -2.], true),
        (Some(-39.), [2., 0.1, -2.])
    );
}
