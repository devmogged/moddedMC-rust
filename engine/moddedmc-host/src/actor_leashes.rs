use std::{
    ptr,
    sync::{Arc, OnceLock},
};

use moddedmc_api::abi::{self, EntityRef, Pos};
use pumpkin_core::entity::{
    Entity, EntityBase, can_have_a_leash_attached_to, decoration::leash_knot::LeashKnotEntity,
    install_interaction_leash_shear_commit, interaction::InteractionEntity,
};
use pumpkin_core::item::items::lead::LeadItem;
use pumpkin_core::world::World;
use pumpkin_data::entity::EntityType;
use pumpkin_data::tag::{self, Taggable};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::{boundingbox::BoundingBox, position::BlockPos};

const MAX_FENCE_REACH: f64 = 12.0;

pub static LEASHES: abi::ActorLeashesV1 = abi::ActorLeashesV1 {
    size: size_of::<abi::ActorLeashesV1>(),
    holder,
    attach,
    attach_fence,
    detach,
    fence_actors,
    bind_fence_mobs,
    attach_fence_exact,
    on_shear,
};

pub(super) struct ShearCommit {
    key: Box<str>,
    validate: abi::ActorLeashShearFn,
}

impl ShearCommit {
    pub(super) fn apply(&self, data: &mut NbtCompound, holder: &Entity) -> bool {
        let Some(saved) = data.get_compound(self.key.as_ref()) else {
            return false;
        };
        let saved = Nbt::from(saved.clone()).write_canonical();
        let knot = (holder.entity_type == &EntityType::LEASH_KNOT).then(|| {
            let pos = holder.block_pos.load().0;
            Pos {
                x: pos.x,
                y: pos.y,
                z: pos.z,
            }
        });
        // SAFETY: the saved NBT, holder UUID and optional position are borrowed for this call.
        if !unsafe {
            (self.validate)(
                abi::Str::new(&saved),
                holder.entity_uuid.as_bytes(),
                knot.as_ref().map_or(ptr::null(), ptr::from_ref),
            )
        } {
            return false;
        }
        data.child_tags.remove(self.key.as_ref());
        true
    }
}

unsafe extern "C" fn on_shear(
    reg: abi::Reg,
    key: abi::Str,
    validate: abi::ActorLeashShearFn,
) -> i32 {
    if key.ptr.is_null() {
        return abi::code::INVALID_DEFINITION;
    }
    let Some(key) = crate::entities::data_key(key) else {
        return abi::code::INVALID_DEFINITION;
    };
    // SAFETY: reg is borrowed from the active mod registration.
    let Some(actor) = (unsafe { crate::native::staging(reg) })
        .native_actor
        .as_mut()
    else {
        return abi::code::INVALID_DEFINITION;
    };
    if actor.shear.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    static INSTALLED: OnceLock<bool> = OnceLock::new();
    if !*INSTALLED.get_or_init(|| {
        install_interaction_leash_shear_commit(crate::native_entity::commit_sheared_leash)
    }) {
        return abi::code::INVALID_DEFINITION;
    }
    actor.shear = Some(Arc::new(ShearCommit {
        key: key.into(),
        validate,
    }));
    abi::code::OK
}

pub fn actor(base: &dyn EntityBase) -> Option<&InteractionEntity> {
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
    let world = carrier.entity.world.load();
    world.get_entity_by_id(holder).is_some_and(|target| {
        let entity = target.get_entity();
        if entity.entity_type == &EntityType::LEASH_KNOT {
            return attach_at_fence(
                carrier,
                expected,
                entity.block_pos.load(),
                Some(holder),
                || true,
            )
            .is_some();
        }
        connect(carrier, expected, &target)
    })
}

unsafe extern "C" fn attach_fence(raw: EntityRef, expected: i32, pos: Pos) -> bool {
    // SAFETY: the entity is borrowed for the call.
    unsafe {
        attach_fence_exact(
            raw,
            expected,
            pos,
            abi::LEASH_NONE,
            abi::Str::EMPTY,
            abi::Str::EMPTY,
        ) > 0
    }
}

unsafe extern "C" fn attach_fence_exact(
    raw: EntityRef,
    expected: i32,
    pos: Pos,
    knot: i32,
    key: abi::Str,
    data: abi::Str,
) -> i32 {
    // SAFETY: the entity is borrowed for the call.
    let Some(carrier) = (unsafe { crate::content::entity(raw) }).and_then(actor) else {
        return abi::LEASH_INVALID;
    };
    if knot < 0 || (key.len == 0 && data.len != 0) {
        return abi::LEASH_INVALID;
    }
    attach_at_fence(
        carrier,
        expected,
        crate::content::block_pos(pos),
        (knot > 0).then_some(knot),
        || {
            // SAFETY: the actor, key and data stay borrowed until this ABI call returns.
            key.len == 0 || unsafe { crate::entities::set_data(raw, key, data) }
        },
    )
    .unwrap_or(abi::LEASH_INVALID)
}

fn attach_at_fence(
    carrier: &InteractionEntity,
    expected: i32,
    pos: BlockPos,
    knot: Option<i32>,
    commit: impl FnOnce() -> bool,
) -> Option<i32> {
    if expected < 0 || knot == Some(expected) || holder_id(carrier) != expected {
        return None;
    }
    let world = carrier.entity.world.load();
    if (carrier.entity.pos.load() - pos.to_centered_f64()).length() > MAX_FENCE_REACH {
        return None;
    }
    LeashKnotEntity::with_knot(&world, pos, knot, |knot| {
        can_have_a_leash_attached_to(carrier, knot.entity())
            && knot.attach_with(&carrier.entity, (expected > 0).then_some(expected), commit)
    })
}

fn is_loaded_fence(world: &World, pos: BlockPos) -> bool {
    world
        .get_block_state_id_if_loaded(&pos)
        .is_some_and(|state| state.to_block().has_tag(&tag::Block::MINECRAFT_FENCES))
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

unsafe extern "C" fn fence_actors(raw: EntityRef, pos: Pos, reach: f64, sink: abi::Sink) -> i32 {
    // SAFETY: the entity and sink are borrowed for the call.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return abi::LEASH_INVALID;
    };
    let world = player.world();
    let pos = crate::content::block_pos(pos);
    if !(0.0..=MAX_FENCE_REACH).contains(&reach) || !is_loaded_fence(&world, pos) {
        return abi::LEASH_INVALID;
    }
    let knot = LeashKnotEntity::get_knot(&world, pos)
        .map_or(abi::LEASH_NONE, |knot| knot.get_entity().entity_id);
    let bounds = BoundingBox::from_block(&pos).expand_all(reach);
    for entity in
        world.get_entities_of_type_at_box(&bounds, |kind| kind == &EntityType::INTERACTION)
    {
        if let Some(carrier) = actor(entity.as_ref()) {
            let held = holder_id(carrier);
            if held == player.entity_id() || (knot > 0 && held == knot) {
                // SAFETY: the actor ID is the key, with no payload.
                unsafe { (sink.put)(sink.ctx, carrier.entity.entity_id as u64, abi::Str::EMPTY) };
            }
        }
    }
    knot
}

unsafe extern "C" fn bind_fence_mobs(raw: EntityRef, pos: Pos, knot: i32) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    if knot < 0 {
        return false;
    }
    let pos = crate::content::block_pos(pos);
    crate::interaction::skip_native_fence_fallback(player, pos);
    LeadItem::bind_player_mobs_at_fence(player, pos, (knot > 0).then_some(knot))
}
