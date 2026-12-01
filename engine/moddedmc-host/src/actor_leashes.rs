use std::sync::Arc;

use moddedmc_api::abi::{self, EntityRef, Pos};
use pumpkin_core::entity::{
    EntityBase, can_have_a_leash_attached_to, decoration::leash_knot::LeashKnotEntity,
    interaction::InteractionEntity,
};
use pumpkin_data::tag::{self, Taggable};
use pumpkin_nbt::tag::NbtTag;

pub static LEASHES: abi::ActorLeashesV1 = abi::ActorLeashesV1 {
    size: size_of::<abi::ActorLeashesV1>(),
    holder,
    attach,
    attach_fence,
    detach,
};

pub(crate) fn actor(base: &dyn EntityBase) -> Option<&InteractionEntity> {
    let carrier = base.cast_any().downcast_ref::<InteractionEntity>()?;
    (!carrier.entity.is_removed()
        && matches!(
            carrier.entity.get_custom_data("moddedmc", "native_actor"),
            Some(NbtTag::String(_))
        ))
    .then_some(carrier)
}

fn holder_id(carrier: &InteractionEntity) -> i32 {
    match carrier.entity.leash_connection() {
        None => abi::LEASH_NONE,
        Some(None) => abi::LEASH_EXPIRED,
        Some(Some(holder)) => holder.get_entity().entity_id,
    }
}

unsafe extern "C" fn holder(raw: EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for the call.
    unsafe { crate::content::entity(raw) }
        .and_then(actor)
        .map_or(abi::LEASH_INVALID, holder_id)
}

fn connect(carrier: &InteractionEntity, expected: i32, holder: &Arc<dyn EntityBase>) -> bool {
    let entity = &carrier.entity;
    if holder.get_entity().is_removed()
        || !Arc::ptr_eq(&entity.world.load(), &holder.get_entity().world.load())
        || !can_have_a_leash_attached_to(carrier, holder.as_ref())
    {
        return false;
    }
    match expected {
        abi::LEASH_NONE => entity.leash_to_if_free(holder),
        id if id > 0 && id != holder.get_entity().entity_id => {
            entity.leash_to_if_held_by(id, holder)
        }
        _ => false,
    }
}

unsafe extern "C" fn attach(raw: EntityRef, expected: i32, holder: i32) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(carrier) = (unsafe { crate::content::entity(raw) }).and_then(actor) else {
        return false;
    };
    carrier
        .entity
        .world
        .load()
        .get_entity_by_id(holder)
        .is_some_and(|holder| connect(carrier, expected, &holder))
}

unsafe extern "C" fn attach_fence(raw: EntityRef, expected: i32, pos: Pos) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(carrier) = (unsafe { crate::content::entity(raw) }).and_then(actor) else {
        return false;
    };
    if expected < 0 || holder_id(carrier) != expected {
        return false;
    }
    let world = carrier.entity.world.load();
    let pos = crate::content::block_pos(pos);
    if !world
        .get_block_state_id_if_loaded(&pos)
        .is_some_and(|state| state.to_block().has_tag(&tag::Block::MINECRAFT_FENCES))
    {
        return false;
    }
    if (carrier.entity.pos.load() - pos.to_centered_f64()).length() > 12.0 {
        return false;
    }
    let existing = LeashKnotEntity::get_knot(&world, pos);
    let knot = existing
        .clone()
        .unwrap_or_else(|| LeashKnotEntity::create_knot(&world, pos));
    let connected = connect(carrier, expected, &knot);
    if !connected && existing.is_none() && knot.get_entity().leashable_leashed_to().is_empty() {
        knot.get_entity().remove();
    }
    connected
}

unsafe extern "C" fn detach(raw: EntityRef, expected: i32, drop_lead: bool) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(carrier) = (unsafe { crate::content::entity(raw) }).and_then(actor) else {
        return false;
    };
    let holder = match expected {
        abi::LEASH_EXPIRED => None,
        id if id > 0 => Some(id),
        _ => return false,
    };
    carrier.entity.detach_observed_leash(holder, drop_lead)
}
