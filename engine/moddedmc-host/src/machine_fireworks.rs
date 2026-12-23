//! One exact native rocket paid by an owned station or mounted inventory.
use moddedmc_api::abi::{self, Pos, Str, Vec3, WorldRef};
use pumpkin_core::{
    entity::{
        Entity, EntityBase,
        projectile::firework_rocket::{DURABLE_MACHINE_FIREWORK_MARKER, FireworkRocketEntity},
    },
    plugin::api::events::entity::entity_spawn::EntitySpawnEvent,
    world::{DURABLE_ENTITY_MARKER, World},
};
use pumpkin_data::{
    BlockDirection, content as registry, entity::EntityType, item::Item, item_stack::ItemStack,
};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};

use crate::{
    block_output::{archive_edit, commit_archive_drop},
    content::{self, block_pos},
    menu_checkpoint::{
        DropPlan, dimension_key,
        transfer::{
            Edit, Target,
            block::{decode_participant, settle_content_entities_with_output},
        },
    },
    player_transactions::publication,
    saved_data,
    stacks::read_exact_stack,
};

pub static TABLE: abi::MachineFireworksV1 = abi::MachineFireworksV1 {
    size: size_of::<abi::MachineFireworksV1>(),
    place,
    mounted,
};

fn rocket_unit(encoded: Str) -> Option<ItemStack> {
    read_exact_stack(encoded)
        .filter(|stack| stack.item == &Item::FIREWORK_ROCKET && stack.item_count == 1)
}

fn stage(
    world: &World,
    position: Vector3<f64>,
    stack: ItemStack,
    face: Option<Vector3<f64>>,
) -> Option<DropPlan> {
    if !can_stage_at(world, position) {
        return None;
    }
    let base = Entity::from_uuid(
        uuid::Uuid::new_v4(),
        content::shared(world)?,
        position,
        &EntityType::FIREWORK_ROCKET,
    );
    let rocket = FireworkRocketEntity::new_with_stack(base, stack);
    if let Some(face) = face {
        rocket.set_shot_at_angle(true);
        rocket.entity.set_velocity(face.x, face.y, face.z, 0.5, 1.0);
    }
    let mut record = NbtCompound::new();
    rocket.write_nbt(&mut record);
    record.put_bool(DURABLE_ENTITY_MARKER, true);
    record.put_bool(DURABLE_MACHINE_FIREWORK_MARKER, true);
    FireworkRocketEntity::is_durable_machine_record(&record).then_some(DropPlan {
        dimension: dimension_key(world)?,
        record,
    })
}

pub fn can_stage_at(world: &World, position: Vector3<f64>) -> bool {
    let block = BlockPos::floored_v(position);
    world.is_in_build_limit(block)
        && world.get_block_state_id_if_loaded(&block).is_some()
        && crate::lock(&world.worldborder).is_within_bounds(position.x, position.z, 0.0)
        && world
            .server
            .upgrade()
            .is_some_and(|server| !server.plugin_manager.has_handlers::<EntitySpawnEvent>())
}

pub fn mounted_archive(
    raw: WorldRef,
    face: Vec3,
    archive: &abi::OutputArchiveEdit,
) -> Option<(Vector3<f64>, Edit)> {
    let direction = Vector3::new(face.0[0], face.0[1], face.0[2]);
    let norm = direction.dot(&direction);
    if !norm.is_finite()
        || (norm - 1.0).abs() > 1.0e-4
        || saved_data::external_checkpoint().is_some()
    {
        return None;
    }
    let archive = archive_edit(archive)?;
    let Target::Archive(key) = &archive.target else {
        return None;
    };
    if archive.before.is_none()
        || key
            .split_once(':')
            .is_none_or(|(owner, _)| !content::in_named_owner_tick(raw, owner))
    {
        return None;
    }
    Some((direction, archive))
}

unsafe extern "C" fn place(
    raw: WorldRef,
    site: *const abi::StationaryRocketSite,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    stack: Str,
) -> bool {
    if cells.is_null()
        || !(2..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the caller lends a live world and bounded initialized descriptors.
    let (Some(world), Some(site), cells) = (unsafe {
        (
            content::world(raw),
            site.as_ref(),
            std::slice::from_raw_parts(cells, count),
        )
    }) else {
        return false;
    };
    let (Some(face), Some(stack), Some(state), Some(cells)) = (
        BlockDirection::from_index(site.face),
        rocket_unit(stack),
        registry::state(site.state),
        cells
            .iter()
            .map(decode_participant)
            .collect::<Option<Vec<_>>>(),
    ) else {
        return false;
    };
    let pos = block_pos(site.position);
    let Some(port) = cells.iter().find(|cell| {
        cell.position == pos
            && cell.expected.state.as_u32() == site.state
            && cell.expected.entity.as_ref() == Some(&cell.replacement)
    }) else {
        return false;
    };
    let Some(owner) = content::owner(port.expected.state) else {
        return false;
    };
    let faces = ["down", "up", "north", "south", "west", "east"];
    if !content::in_owned_tick(raw, owner)
        || state.properties.get("facing") != Some(faces[usize::from(site.face)])
        || cells
            .iter()
            .any(|cell| content::owner(cell.expected.state) != Some(owner))
        || cells
            .iter()
            .all(|cell| cell.expected.entity.as_ref() == Some(&cell.replacement))
    {
        return false;
    }
    let mut position = pos.to_centered_f64() + face.to_offset().to_f64();
    if face == BlockDirection::Up {
        position.y = f64::from(pos.0.y) + 1.0 + 0.45;
    }
    let Some(output) = stage(world, position, stack, None).and_then(|plan| publication(&plan))
    else {
        return false;
    };
    settle_content_entities_with_output(world, &cells, output).is_ok()
}

unsafe extern "C" fn mounted(
    raw: WorldRef,
    activation: Pos,
    face: Vec3,
    archive: *const abi::OutputArchiveEdit,
    stack: Str,
) -> bool {
    // SAFETY: the SDK borrows the world, archive and exact stack for this call.
    let (Some(world), Some(archive), Some(stack)) = (
        unsafe { content::world(raw) },
        unsafe { archive.as_ref() },
        rocket_unit(stack),
    ) else {
        return false;
    };
    let Some((direction, archive)) = mounted_archive(raw, face, archive) else {
        return false;
    };
    let position = block_pos(activation).to_centered_f64() + direction * 0.7;
    let Some(plan) = stage(world, position, stack, Some(direction)) else {
        return false;
    };
    commit_archive_drop(world, archive, &plan).is_some()
}
