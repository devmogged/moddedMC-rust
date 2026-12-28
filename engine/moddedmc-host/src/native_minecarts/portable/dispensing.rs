//! The ordinary native Dispenser can publish the same sealed portable cart
//! with its actual selected slot, rather than fabricating a Player or an item.
use super::{cargo, plan_restore};
use crate::{
    menu_checkpoint::{DropPlan, dimension_key, transfer::Edit},
    player_transactions::{portable_cart, publication},
};
use pumpkin_core::{
    block::blocks::redstone::rails::rails_tag_shape,
    entity::{Entity, EntityBase, item::ItemEntity},
    item::DispenserTransaction,
    plugin::api::events::entity::{entity_spawn::EntitySpawnEvent, item_spawn::ItemSpawnEvent},
    world::{DURABLE_ENTITY_MARKER, World},
};
use pumpkin_data::{
    BlockStateId, FacingExt,
    block_properties::{DispenserLikeProperties, Facing},
    entity::EntityType,
    item::Item,
    item_stack::ItemStack,
};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::{
    math::{position::BlockPos, vector3::Vector3},
    random::{RandomImpl, get_seed, xoroshiro128::Xoroshiro},
};
use std::sync::Arc;
use uuid::Uuid;

pub fn dispenser_transaction(item: u16) -> Option<DispenserTransaction> {
    let key = Item::from_id(item)?.registry_key;
    let owners = cargo::OWNERS.snapshot()?;
    owners
        .iter()
        .any(|owner| {
            owner
                .portable
                .as_ref()
                .is_some_and(|reg| reg.dispense.is_some() && reg.chassis(key).is_some())
        })
        .then_some(dispense)
}

struct Outlet {
    rail: Option<(BlockPos, Vector3<f64>)>,
    required: Vec<(BlockPos, BlockStateId)>,
}

const fn heading(facing: Facing) -> u8 {
    match facing {
        Facing::South => 0,
        Facing::West => 1,
        Facing::North => 2,
        Facing::East | Facing::Up | Facing::Down => 3,
    }
}

fn outlet(world: &World, source: BlockPos, facing: Facing) -> Option<Outlet> {
    let direction = facing.to_block_direction().to_offset();
    let front = source.offset(direction);
    let state = world.get_block_state_id_if_loaded(&front)?;
    let mut required = vec![(front, state)];
    let resolve_rail = |rail, state: BlockStateId, here| {
        let shape = rails_tag_shape(state.to_block(), state)?;
        let lift = if here {
            if shape.is_ascending() { 0.6 } else { 0.1 }
        } else if facing != Facing::Down && shape.is_ascending() {
            -0.4
        } else {
            -0.9
        };
        let centered = source.to_centered_f64();
        Some((
            rail,
            Vector3::new(
                f64::from(direction.x).mul_add(1.125, centered.x),
                f64::from(front.0.y) + lift,
                f64::from(direction.z).mul_add(1.125, centered.z),
            ),
        ))
    };
    let rail = if state.to_state().is_air() {
        let below = front.down();
        let state = world.get_block_state_id_if_loaded(&below)?;
        required.push((below, state));
        resolve_rail(below, state, false)
    } else {
        resolve_rail(front, state, true)
    };
    Some(Outlet { rail, required })
}

fn loose_item(
    world: &Arc<World>,
    source: BlockPos,
    facing: Facing,
    stack: &ItemStack,
) -> Option<Edit> {
    let server = world.server.upgrade()?;
    if server.plugin_manager.has_handlers::<ItemSpawnEvent>() {
        return None;
    }
    // Use the ordinary Dispenser nozzle and ejection distribution, with the
    // item publication delayed until the selected-slot debit really commits.
    let normal = facing.to_block_direction().to_offset();
    let mut at = source.to_centered_f64();
    at.x = f64::from(normal.x).mul_add(0.7, at.x);
    at.y = f64::from(normal.y).mul_add(0.7, at.y);
    at.z = f64::from(normal.z).mul_add(0.7, at.z);
    at.y -= if normal.y == 0 { 0.15625 } else { 0.125 };
    let mut rng = Xoroshiro::from_seed(get_seed());
    let speed = rng.next_f64().mul_add(0.1, 0.2);
    let mut triangle = |base| (rng.next_f64() - rng.next_f64()).mul_add(0.017_227_5 * 6.0, base);
    let velocity = Vector3::new(
        triangle(f64::from(normal.x) * speed),
        triangle(0.2),
        triangle(f64::from(normal.z) * speed),
    );
    let entity = Entity::from_uuid(Uuid::new_v4(), world.clone(), at, &EntityType::ITEM);
    let drop = ItemEntity::new_with_velocity(entity, stack.copy_with_count(1), velocity, 40);
    let mut record = NbtCompound::new();
    drop.write_nbt(&mut record);
    record.put_bool(DURABLE_ENTITY_MARKER, true);
    publication(&DropPlan {
        dimension: dimension_key(world)?,
        record,
    })
}

fn dispense(
    world: &Arc<World>,
    source: &BlockPos,
    facing: Facing,
    slot: usize,
    stack: &ItemStack,
) -> bool {
    try_dispense(world, *source, facing, slot, stack).is_some()
}

fn try_dispense(
    world: &Arc<World>,
    source: BlockPos,
    facing: Facing,
    slot: usize,
    stack: &ItemStack,
) -> Option<()> {
    let owners = cargo::OWNERS.snapshot()?;
    let (owner, chassis, placed) = owners.iter().find_map(|owner| {
        let reg = owner.portable.as_ref()?;
        Some((owner, reg.chassis(stack.item.registry_key)?, reg.dispense?))
    })?;
    let server = world.server.upgrade()?;
    if stack.is_empty()
        || stack.item_count > stack.get_max_stack_size()
        || server.plugin_manager.has_handlers::<EntitySpawnEvent>()
    {
        return None;
    }
    let source_state = world.get_block_state_id_if_loaded(&source)?;
    if DispenserLikeProperties::from_state_id(source_state).facing != facing {
        return None;
    }
    let outlet = outlet(world, source, facing)?;
    let placed_cart = outlet.rail.is_some();
    let outputs = if let Some((rail, at)) = outlet.rail {
        if !crate::lock(&world.worldborder).contains_block(rail.0.x, rail.0.z) {
            return None;
        }
        Vec::from(plan_restore(
            owner,
            world,
            stack,
            chassis,
            rail,
            at,
            (heading(facing), false),
        )?)
    } else {
        vec![loose_item(world, source, facing, stack)?]
    };
    portable_cart::dispense(
        world,
        (
            crate::native::pos(source),
            source_state,
            u32::try_from(slot).ok()?,
        ),
        stack.clone(),
        &outlet.required,
        &outputs,
    )?;
    if placed_cart {
        // SAFETY: the registering owner receives this borrowed world after the paid publication.
        unsafe { placed(Arc::as_ptr(world).cast()) };
    }
    Some(())
}
