//! One ordinary native bucket cell and one privately funded registered archive.
use crate::{block_output::archive_edit, content};
use moddedmc_api::abi::{self, Pos, Str, WorldRef};
use pumpkin_core::item::items::bucket::bucket_waterlogging;
use pumpkin_data::{
    Block, BlockStateId, Property, block_properties::SlabType, fluid::Fluid, item::Item,
    item_stack::ItemStack,
};

pub static TABLE: abi::ArchiveBucketV2 = abi::ArchiveBucketV2 {
    v1: abi::ArchiveBucketV1 {
        size: size_of::<abi::ArchiveBucketV2>(),
        compare,
    },
    compare_source,
};

/// This first adopter uses native single slabs, not arbitrary blocks that
/// happen to serialize a waterlogged property. No block entity is moved.
fn single_slab(state: BlockStateId) -> bool {
    state.is_vanilla()
        && state.to_block().properties(state).is_some_and(|values| {
            values.to_props().iter().any(|property| {
                matches!(
                    property,
                    Property::SlabType(SlabType::Top | SlabType::Bottom)
                )
            })
        })
}

fn destination(before: BlockStateId, action: u8) -> Option<BlockStateId> {
    let water = Block::WATER.default_state.id;
    let lava = Block::LAVA.default_state.id;
    let air = BlockStateId::AIR;
    match action {
        0 if before == air => Some(water),
        1 if before == air => Some(lava),
        2 if before == water => Some(air),
        3 if before == lava => Some(air),
        0 if single_slab(before) && !before.is_waterlogged() => bucket_waterlogging(before)
            .map(|fill| fill.state)
            .filter(|after| after.is_waterlogged() && after.to_block() == before.to_block()),
        2 if single_slab(before) && before.is_waterlogged() => before
            .to_block()
            .set_waterlogged(before, false)
            .filter(|after| !after.is_waterlogged() && after.to_block() == before.to_block()),
        _ => None,
    }
}

fn registered_source(id: &str) -> Option<BlockStateId> {
    Some(
        content::plain_registered_bucket_source(id)?
            .default_state()
            .block_state_id,
    )
}

fn ordinary_registered_source(state: BlockStateId) -> bool {
    let (fluid, contents) = Fluid::fluid_state_of(state);
    state.to_state().is_liquid()
        && contents.is_source
        && registered_source(fluid.name) == Some(state)
}

/// Only a supported pickup may publish one freshly filled return.
pub fn pickup_result(before: BlockStateId, after: BlockStateId) -> Option<&'static Item> {
    if destination(before, 2) == Some(after) {
        Some(&Item::WATER_BUCKET)
    } else if destination(before, 3) == Some(after) {
        Some(&Item::LAVA_BUCKET)
    } else if after == BlockStateId::AIR && ordinary_registered_source(before) {
        content::filled_source_bucket(Fluid::of_block_state(before).name)
    } else {
        None
    }
}

/// Live and cold both derive the same permitted postimage. Vaporization is a
/// live eligibility condition, never a reason to undo a committed receipt.
pub fn admitted(before: BlockStateId, after: BlockStateId) -> bool {
    (0..4).any(|action| destination(before, action) == Some(after))
        || (before == BlockStateId::AIR && ordinary_registered_source(after))
        || (after == BlockStateId::AIR && ordinary_registered_source(before))
}

unsafe extern "C" fn compare(
    raw: WorldRef,
    position: Pos,
    state: u32,
    action: u8,
    edit: *const abi::OutputArchiveEdit,
) -> bool {
    if raw.is_null() || edit.is_null() {
        return false;
    }
    // SAFETY: both handles are borrowed only for this synchronous call.
    let (Some(world), Some(archive)) = (unsafe { content::world(raw) }, unsafe {
        archive_edit(&*edit)
    }) else {
        return false;
    };
    let pos = content::block_pos(position);
    let Some(before) = BlockStateId::from_runtime_id(state) else {
        return false;
    };
    if archive.before.as_ref().is_none_or(Vec::is_empty)
        || archive.after.as_ref().is_none_or(Vec::is_empty)
        || world.get_block_state_id_if_loaded(&pos) != Some(before)
        || (action == 0 && world.water_evaporates(&pos))
    {
        return false;
    }
    let Some(after) = destination(before, action) else {
        return false;
    };
    settle(world, pos, before, after, archive, None)
}

unsafe extern "C" fn compare_source(
    raw: WorldRef,
    position: Pos,
    state: u32,
    source: Str,
    place: bool,
    overflow: *const abi::ArchiveBucketOverflow,
    edit: *const abi::OutputArchiveEdit,
) -> bool {
    if raw.is_null() || edit.is_null() || source.ptr.is_null() {
        return false;
    }
    // SAFETY: the world and bounded archive and resource key are borrowed for this call.
    let (Some(world), Some(archive)) = (unsafe { content::world(raw) }, unsafe {
        archive_edit(&*edit)
    }) else {
        return false;
    };
    let Some(before) = BlockStateId::from_runtime_id(state) else {
        return false;
    };
    // SAFETY: the canonical source id and optional overflow location are borrowed for this call.
    let source = unsafe { source.str() };
    let Some(after) = (match (source, place) {
        ("minecraft:water", true) => destination(before, 0),
        ("minecraft:lava", true) => destination(before, 1),
        ("minecraft:water", false) => destination(before, 2),
        ("minecraft:lava", false) => destination(before, 3),
        (source, true) if before == BlockStateId::AIR => registered_source(source),
        (source, false) if registered_source(source) == Some(before) => Some(BlockStateId::AIR),
        _ => None,
    }) else {
        return false;
    };
    // SAFETY: the caller lends this optional outlet through the synchronous call.
    let overflow = if let Some(output) = unsafe { overflow.as_ref() } {
        let Some(item) = pickup_result(before, after).filter(|_| !place) else {
            return false;
        };
        let Some(plan) = crate::stacks::item_publication(
            world,
            output.position,
            output.velocity,
            ItemStack::new(1, item),
        ) else {
            return false;
        };
        Some(plan)
    } else {
        None
    };
    settle(
        world,
        content::block_pos(position),
        before,
        after,
        archive,
        overflow,
    )
}

fn settle(
    world: &pumpkin_core::world::World,
    pos: pumpkin_util::math::position::BlockPos,
    before: BlockStateId,
    after: BlockStateId,
    archive: crate::menu_checkpoint::transfer::Edit,
    overflow: Option<crate::menu_checkpoint::DropPlan>,
) -> bool {
    let Ok(changes) = crate::menu_checkpoint::transfer::block::settle_archive_bucket(
        world, pos, before, after, archive, overflow,
    ) else {
        return false;
    };
    if after != BlockStateId::AIR {
        world
            .level
            .chunks_with_scheduled_ticks
            .insert(pos.chunk_position());
    }
    for change in changes {
        change.publish(world);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_slab_bucket_exchange_round_trips_one_state_and_refuses_other_cells()
    -> Result<(), &'static str> {
        let block = &Block::OAK_SLAB;
        for kind in [SlabType::Top, SlabType::Bottom] {
            let dry = block
                .with_property(block.default_state.id, Property::SlabType(kind))
                .ok_or("vanilla top or bottom slab state")?;
            let wet = block
                .set_waterlogged(dry, true)
                .ok_or("vanilla wet slab state")?;
            assert_eq!(destination(dry, 0), Some(wet));
            assert_eq!(destination(wet, 2), Some(dry));
            for (state, action) in [(wet, 0), (dry, 2), (dry, 1), (wet, 3)] {
                assert_eq!(destination(state, action), None);
            }
        }
        let double = block
            .with_property(block.default_state.id, Property::SlabType(SlabType::Double))
            .ok_or("vanilla double slab state")?;
        for unsupported in [
            double,
            Block::CHEST.default_state.id,
            Block::OAK_STAIRS.default_state.id,
        ] {
            for action in 0..4 {
                assert_eq!(destination(unsupported, action), None);
            }
        }
        let mut flow = pumpkin_data::block_properties::WaterLikeProperties::default(&Block::WATER);
        flow.level = 1;
        let flow = flow.to_state_id(&Block::WATER);
        assert_eq!(destination(flow, 2), None);
        let air = BlockStateId::AIR;
        for (put, take, source) in [
            (0, 2, Block::WATER.default_state.id),
            (1, 3, Block::LAVA.default_state.id),
        ] {
            assert_eq!(destination(air, put), Some(source));
            assert_eq!(destination(source, take), Some(air));
            assert_eq!(destination(source, put), None);
            assert!(admitted(air, source) && admitted(source, air));
        }
        assert!(!admitted(air, Block::DIAMOND_BLOCK.default_state.id));
        assert_eq!(destination(air, 4), None);
        Ok(())
    }
}
