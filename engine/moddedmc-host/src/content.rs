use std::{
    borrow::Cow,
    cell::Cell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, hash_map::Entry},
    ffi::c_void,
    io,
    path::Path,
    ptr,
    sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError, atomic::Ordering},
};

use moddedmc_api::abi::{self, BlockUpdate, ContentEvent, Pos, Reg, Sink, Str, WorldRef, code};
use pumpkin_config::AdvancedConfiguration;
use pumpkin_core::{
    block::{
        BlockBehaviour, BlockHitResult, BlockIsReplacing, BrokenArgs, CanPlaceAtArgs,
        CanUpdateAtArgs, EmitsRedstonePowerArgs, ExplodeArgs, GetComparatorOutputArgs,
        GetRedstonePowerArgs, GetScreenHandlerFactoryArgs, GetStateForNeighborUpdateArgs,
        ItemInputArgs, ItemOutputArgs, ItemOutputCandidatesArgs, NormalUseArgs,
        OnEntityCollisionArgs, OnEntityStepArgs, OnLandedUponArgs, OnNeighborUpdateArgs,
        OnPlaceArgs, OnProjectileHitArgs, OnScheduledTickArgs, OnSyncedBlockEventArgs,
        PathComputationType, PlacedArgs, PlayerPlacedArgs, PlayerWillDestroyArgs, RandomTickArgs,
        UseWithItemArgs,
        blocks::{
            candles::CandleBlock,
            chests::{ChestBlock, TrappedChestBlock, registered_chest_template},
            falling::FallingBlock,
            fence_gates::{FenceGateBlock, has_gate_properties},
            fences::FenceBlock,
            flower_pots::FlowerPotBlock,
            furnace::{FurnaceBlock, is_registered_furnace},
            iron_bars::IronBarsBlock,
            leaves::LeavesBlock,
            plant::sapling::SaplingBlock,
            redstone::{
                block_receives_redstone_power, get_redstone_power, redstone_lamp::RedstoneLamp,
            },
            signs::SignBlock,
            slabs::SlabBlock,
            stairs::StairBlock,
            walls::WallBlock,
            weathering_copper::change_over_time,
        },
        entities::{
            BlockEntity,
            content::{self as engine, Change, ContentBlockEntity},
            sign::SignEntityRef,
        },
        registry::{BlockActionResult, install_content_behaviour, install_native_upper_placement},
    },
    command::context::CommandContext,
    entity::{
        Entity, EntityBase,
        decoration::display::ItemDisplayEntity,
        player::Player,
        projectile::arrow::{CustomArrowAmmo, install_custom_arrow_ammo},
    },
    item::items::bucket::{CustomFishBuckets, install_custom_fish_buckets},
    item::items::spawn_egg::{CustomEggTarget, CustomSpawnEggs, install_custom_spawn_eggs},
    plugin::{
        BoxFuture, EventPriority, EventRwHandler,
        server::{server_tick_end::ServerTickEndEvent, server_tick_start::ServerTickStartEvent},
    },
    server::Server,
    world::{World, container_conversion, install_entity_added_hook, loot::LootContextParameters},
};
use pumpkin_data::{
    Block, BlockDirection, BlockId, BlockState, BlockStateId, Mirror, Property, Rotation,
    block_properties::SlabProperties,
    content::{self, BlockDefinition, BlockMaterial, ItemDefinition, StateDefinition},
    data_component::DataComponent,
    data_component_impl::{
        ConsumableImpl, ConsumeAnimation, CustomDataImpl, CustomModelDataImpl, DamageImpl,
        DataComponentImpl, EquipmentSlot, IdOr, ItemModelImpl, MaxDamageImpl, MaxStackSizeImpl,
    },
    dimension::Dimension,
    dye_color::DyeColor,
    entity::EntityType,
    fluid::Fluid,
    item::Item,
    item_stack::ItemStack,
    map_color::MapColor,
    sound::Sound,
    tag::{self, Taggable},
};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_protocol::java::server::play::SUseItemOn;
use pumpkin_util::{
    Hand,
    math::{position::BlockPos, vector2::Vector2, vector3::Vector3},
};
use pumpkin_world::{tick::TickPriority, world::BlockFlags};
use uuid::Uuid;

use crate::{
    MAX_STATE_BYTES, content_doors, content_pack, content_panes, content_walls, interaction,
    load_mods, lock, native,
};

pub mod hopper_snapshots;
#[cfg(test)]
mod seeded_biome_tests;

const MAX_STATES_PER_BLOCK: usize = 16_384;
const FIXED_DISPLAY_CONTEXT: u8 = 8;

pub static WEATHERING_COPPER: abi::WeatheringCopperV1 = abi::WeatheringCopperV1 {
    size: size_of::<abi::WeatheringCopperV1>(),
    register: register_copper_family,
};

pub static CONTENT: abi::ContentV1 = abi::ContentV1 {
    size: size_of::<abi::ContentV1>(),
    add_block,
    state,
    on_tick,
    on_replaced,
    set_comparator_output,
    on_random_tick,
    set_block_material,
    trigger_bred_animals,
    set_beacon_color,
    on_native_block_loot,
    on_neighbor_shape,
    set_model_tint,
    set_glass_render,
    on_can_survive,
    set_state_shapes,
    set_block_itemless,
    allow_sneak_use,
    on_comparator_output,
    set_model_position_noise_tint,
    on_tick_with_external_nbt,
    on_clone_item,
    set_block_entityless,
    set_potted_plant,
    set_state_map_color,
    set_axe_stripped,
    set_sign_pair,
    on_content_block_loot,
    on_active_entity_tick_end,
    set_multipart_model,
    trigger_bred_entities,
    set_collision_envelope,
    set_sign_text_color,
    skip_tick_events,
    set_client_player_collision,
};
pub static ITEMS: abi::ItemsV1 = abi::ItemsV1 {
    size: size_of::<abi::ItemsV1>(),
    add_item,
    item_durability,
    crafting_remainder,
    ranged_profile,
    item_gauge,
    item_wear_gauge,
    hide_from_creative,
    item_energy_gauge,
};
pub static ITEM_DEFAULTS: abi::ItemDefaultsV1FixedPotion = abi::ItemDefaultsV1FixedPotion {
    base: abi::ItemDefaultsV1Removals {
        base: abi::ItemDefaultsV1Block {
            base: abi::ItemDefaultsV1 {
                size: size_of::<abi::ItemDefaultsV1FixedPotion>(),
                add_item: add_item_defaults,
            },
            set_block: set_block_item_defaults,
        },
        add_item_with_removals: add_item_defaults_with_removals,
    },
    fixed_potion: register_fixed_potion_finish,
};

pub static STUCK_MOVEMENT: abi::StuckMovementV1 = abi::StuckMovementV1 {
    size: size_of::<abi::StuckMovementV1>(),
    apply: apply_stuck_movement,
};

unsafe extern "C" fn apply_stuck_movement(
    raw: abi::EntityRef,
    state: u32,
    abi::Vec3([x, y, z]): abi::Vec3,
) -> bool {
    if ![x, y, z].iter().all(|v| v.is_finite() && *v >= 0.0) || [x, y, z] == [0.0; 3] {
        return false;
    }
    let Some(state) = BlockStateId::from_runtime_id(state) else {
        return false;
    };
    // SAFETY: borrowed entity remains live during this call.
    let Some(entity) = (unsafe { entity(raw) }) else {
        return false;
    };
    entity
        .get_entity()
        .slow_movement(state.to_state(), Vector3::new(x, y, z));
    true
}
pub static ARROW_AMMO: abi::ArrowAmmoV1 = abi::ArrowAmmoV1 {
    size: size_of::<abi::ArrowAmmoV1>(),
    bind: bind_arrow_ammo,
    bind_post_hit: bind_arrow_post_hit,
};
pub static FISH_BUCKETS: abi::FishBucketsV1 = abi::FishBucketsV1 {
    size: size_of::<abi::FishBucketsV1>(),
    bind: bind_fish_bucket,
    bind_lava: bind_lava_fish_bucket,
    preserve_data: preserve_fish_bucket_data,
    retain_main_hand: retain_fish_bucket_main_hand,
};
pub static NATIVE_FISH_BUCKETS: abi::FishBucketsV2 = abi::FishBucketsV2 {
    size: size_of::<abi::FishBucketsV2>(),
    bind_native: bind_native_fish_bucket,
    air_supply: crate::mobs::configure_fish_air,
};
pub static SPAWN_EGGS: abi::SpawnEggsV1 = abi::SpawnEggsV1 {
    size: size_of::<abi::SpawnEggsV1>(),
    bind: bind_spawn_egg,
    spawn: spawn_egg,
};
pub static BLOCK_SELECTION_SHAPE: abi::BlockSelectionShapeV1 = abi::BlockSelectionShapeV1 {
    size: size_of::<abi::BlockSelectionShapeV1>(),
    read: selection_shape,
};

pub static WORLD: abi::BlockWorldV1 = abi::BlockWorldV1 {
    size: size_of::<abi::BlockWorldV1>(),
    read,
    write,
    command_world,
    read_entity,
    write_entity,
    rotate,
    has_neighbor_signal,
    destroy,
    face_sturdy,
    collision_shape,
    describe_state,
    fluid_id,
    read_block_entity,
    restore_block_entity,
    block_drops,
    day_time,
    destroy_speed,
    can_survive,
    block_item,
    dimension_id,
    is_thundering,
    best_neighbor_signal,
    raw_brightness,
    apply_block_transformer,
    redstone_conductor,
    block_drops_with_player_actor,
    chest_blocked,
    content_entity_snapshot,
    compare_content_entity,
    game_time,
    compare_replace_content_entity,
    write_with_neighbor_shapes: write,
    in_biome,
    surface_height,
    can_see_sky,
    set_weather,
    raycast,
    weather_state,
    set_weather_state,
    signal,
    update_neighbors,
    compare_state,
    lightning_interact,
    block_solid,
    monster_spawn_dark,
    playing_jukebox_nearby,
    set_door_open,
    block_movement_properties,
    sky_light,
    sky_darken,
    blast_resistance,
    tnt_explosion,
    fall_block,
    filtered_outline,
    biome_water_color,
    mob_explosion_from,
    bonemeal,
    has_structure_piece_at,
    set_biome_section,
    safe_landing_y,
    block_solid_render,
    break_block_as_entity,
    write_entity_archive,
    difficulty: world_difficulty,
    sea_level,
    block_can_occlude,
    compare_replace_content_entity_archive,
    compare_content_entity_archive,
    has_named_structure_piece_at,
    safe_landing_y_loaded,
    lectern_book_snapshot,
    compare_lectern_book,
    structure_bounds_at,
    compare_transition,
    update_comparator_output,
    outline,
    native_block_metadata_snapshot,
    compare_native_block_metadata,
    native_sign_line_snapshot,
    compare_native_sign_line,
    place_block_item,
    place_block_item_journaled,
    place_block_item_plan_journaled,
    min_y,
    safe_landing_near_loaded,
    random_int,
    random_double,
    can_transform_block,
    support_face_shape,
    center_support,
    can_support_center,
    harvest_replant,
    random_float,
    random_gaussian,
    outline_with_fluids,
    raining_at,
    fall_block_upward,
    clip_colliders,
    harvest_beehive,
    noise_column_top,
    generation_seed,
    surface_map_colors,
    replace_for_entity,
    snowing_at,
    ring_bell,
    entity_ticking,
    state_light_emission,
    bottle_full_beehive,
};

unsafe extern "C" fn random_int(raw: WorldRef, bound: i32) -> i32 {
    // SAFETY: the caller borrows the world for this call.
    unsafe { world(raw) }
        .and_then(|world| world.next_gameplay_int(bound))
        .unwrap_or(-1)
}

unsafe extern "C" fn random_double(raw: WorldRef) -> f64 {
    // SAFETY: the caller borrows the world for this call.
    unsafe { world(raw) }.map_or(f64::NAN, World::next_gameplay_double)
}

unsafe extern "C" fn random_float(raw: WorldRef) -> f32 {
    // SAFETY: the caller borrows the world for this call.
    unsafe { world(raw) }.map_or(f32::NAN, World::next_gameplay_float)
}

unsafe extern "C" fn random_gaussian(raw: WorldRef) -> f64 {
    // SAFETY: the caller borrows the world for this call.
    unsafe { world(raw) }.map_or(f64::NAN, World::next_gameplay_gaussian)
}

unsafe extern "C" fn can_transform_block(raw: WorldRef, pos: Pos, face: u8, stack: Str) -> i32 {
    use pumpkin_data::data_component_impl::BlockTransformerImpl;
    // SAFETY: the caller borrows the world for this synchronous observation.
    let (Some(world), Some(face), Some(stack)) = (
        unsafe { world(raw) },
        BlockDirection::all().get(usize::from(face)).copied(),
        crate::stacks::read_stack(stack),
    ) else {
        return -1;
    };
    let pos = block_pos(pos);
    let Some(state) = world.get_block_state_id_if_loaded(&pos) else {
        return -1;
    };
    let Some(transformer) = stack
        .get_data_component::<BlockTransformerImpl>()
        .and_then(BlockTransformerImpl::get_transformer)
    else {
        return 0;
    };
    let unavailable = std::cell::Cell::new(false);
    let get_block = |dx: i8, dy: i8, dz: i8| {
        let offset = BlockPos(pos.0 + Vector3::new(i32::from(dx), i32::from(dy), i32::from(dz)));
        world.get_block_state_id_if_loaded(&offset).map_or_else(
            || {
                unavailable.set(true);
                state.to_block()
            },
            |state| state.to_block(),
        )
    };
    let matches = transformer
        .transform(state.to_block(), state, face, &get_block)
        .is_some();
    if unavailable.get() {
        -1
    } else {
        i32::from(matches)
    }
}

unsafe extern "C" fn min_y(raw: WorldRef) -> i32 {
    // SAFETY: the caller borrows the world for this call.
    unsafe { world(raw) }.map_or(i32::MIN, |world| world.dimension.min_y)
}

unsafe extern "C" fn place_block_item(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    hit: abi::Vec3,
    yaw: f32,
    pitch: f32,
    stack: Str,
) -> bool {
    place_block_item_inner(raw, pos, face, hit, yaw, pitch, stack, None, false)
}

unsafe extern "C" fn place_block_item_journaled(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    hit: abi::Vec3,
    yaw: f32,
    pitch: f32,
    stack: Str,
    edits: *const abi::ContentEntityEdit,
    count: usize,
) -> bool {
    // SAFETY: the descriptors are borrowed for the duration of this call.
    unsafe { place_block_item_settle(raw, pos, face, hit, yaw, pitch, stack, edits, count, false) }
}

unsafe extern "C" fn place_block_item_plan_journaled(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    hit: abi::Vec3,
    yaw: f32,
    pitch: f32,
    stack: Str,
    edits: *const abi::ContentEntityEdit,
    count: usize,
) -> bool {
    // SAFETY: the descriptors are borrowed for the duration of this call.
    unsafe { place_block_item_settle(raw, pos, face, hit, yaw, pitch, stack, edits, count, true) }
}

#[allow(clippy::too_many_arguments)]
unsafe fn place_block_item_settle(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    hit: abi::Vec3,
    yaw: f32,
    pitch: f32,
    stack: Str,
    edits: *const abi::ContentEntityEdit,
    count: usize,
    complex: bool,
) -> bool {
    use crate::menu_checkpoint::transfer::block::decode_participant;
    if edits.is_null() || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count) {
        return false;
    }
    // SAFETY: the caller supplies count initialized descriptors for this call.
    let Some(cells) = unsafe { std::slice::from_raw_parts(edits, count) }
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    place_block_item_inner(
        raw,
        pos,
        face,
        hit,
        yaw,
        pitch,
        stack,
        Some(&cells),
        complex,
    )
}

#[allow(clippy::too_many_arguments)]
fn place_block_item_inner(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    hit: abi::Vec3,
    yaw: f32,
    pitch: f32,
    stack: Str,
    cells: Option<&[crate::menu_checkpoint::transfer::block::ContentEntitySettlement]>,
    complex: bool,
) -> bool {
    if !yaw.is_finite()
        || !pitch.is_finite()
        || !(-90.0..=90.0).contains(&pitch)
        || hit.0.iter().any(|value| !(0.0..=1.0).contains(value))
    {
        return false;
    }
    let (Some(world), Some(face), Some(stack)) = (
        // SAFETY: the ABI caller supplies a borrowed live world for this call.
        unsafe { world(raw) }.and_then(shared),
        BlockDirection::all().get(usize::from(face)).copied(),
        crate::stacks::read_stack(stack),
    ) else {
        return false;
    };
    if stack.item_count != 1 || stack.is_empty() {
        return false;
    }
    let packet = SUseItemOn {
        hand: pumpkin_protocol::codec::var_int::VarInt(0),
        position: block_pos(pos),
        face: pumpkin_protocol::codec::var_int::VarInt(i32::from(face.to_index())),
        cursor_pos: Vector3::new(hit.0[0] as f32, hit.0[1] as f32, hit.0[2] as f32),
        inside_block: false,
        is_against_world_border: false,
        sequence: pumpkin_protocol::codec::var_int::VarInt(0),
    };
    if let Some(cells) = cells {
        // Legacy stand-in items may be adopted into a custom block by the
        // post-placement hook. That mutation is not represented in the
        // plain-cell journal, so do not settle its source here.
        if stack
            .get_custom_data(crate::NAMESPACE, crate::ITEM_BLOCK_KEY)
            .is_some()
        {
            return false;
        }
        if complex {
            return world.block_registry.place_block_at_plan_journaled(
                &world,
                &stack,
                &packet,
                face,
                yaw,
                pitch,
                &mut |plan| {
                    let Ok(changes) =
                        crate::menu_checkpoint::transfer::block::settle_placement_plan(
                            &world, cells, plan,
                        )
                    else {
                        return false;
                    };
                    for change in changes {
                        change.publish(&world);
                    }
                    true
                },
            );
        }
        world.block_registry.place_block_at_journaled(
            &world,
            &stack,
            &packet,
            face,
            yaw,
            pitch,
            &mut |position, before, after| {
                let Ok(changes) = crate::menu_checkpoint::transfer::block::settle_placement(
                    &world, cells, position, before, after,
                ) else {
                    return false;
                };
                for change in changes {
                    change.publish(&world);
                }
                true
            },
        )
    } else {
        world
            .block_registry
            .place_block_at(&world, &stack, &packet, face, yaw, pitch)
    }
}

fn biome_palette(ids: &[u8; 64]) -> pumpkin_world::chunk::palette::BiomePalette {
    use pumpkin_world::chunk::palette::BiomePalette;
    let mut palette = BiomePalette::Homogeneous(ids[0]);
    for (index, &id) in ids.iter().enumerate() {
        palette.set(index % 4, index / 16, index / 4 % 4, id);
    }
    palette
}

fn replace_section_biomes(
    sections: &pumpkin_world::chunk::ChunkSections,
    y: i32,
    ids: &[u8; 64],
) -> bool {
    let mut palettes = sections
        .biome_sections
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(last) = palettes.len().checked_sub(1) else {
        return false;
    };
    let index = (i64::from(y) - i64::from(sections.min_y))
        .div_euclid(16)
        .clamp(0, last as i64) as usize;
    palettes[index] = biome_palette(ids);
    true
}

fn send_biome_sections(
    world: &World,
    chunk: &pumpkin_world::chunk::ChunkData,
) -> Result<(), pumpkin_protocol::ser::WritingError> {
    use pumpkin_protocol::{
        java::client::play::{CChunksBiomes, ChunkBiomeEntry},
        ser::NetworkWriteExt,
    };
    use pumpkin_world::chunk::palette::NetworkPalette;
    let mut payload = Vec::new();
    {
        let sections = chunk
            .section
            .biome_sections
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for section in sections.iter() {
            let network = section.convert_network();
            payload.write_u8(network.bits_per_entry)?;
            match network.palette {
                NetworkPalette::Single(id) => payload.write_var_int(&i32::from(id).into())?,
                NetworkPalette::Indirect(ids) => {
                    payload.write_var_int(&(ids.len() as i32).into())?;
                    for id in ids {
                        payload.write_var_int(&i32::from(id).into())?;
                    }
                }
                NetworkPalette::Direct => {}
            }
            for word in network.packed_data {
                payload.write_i64_be(word)?;
            }
        }
    }
    let entries = [ChunkBiomeEntry {
        chunk_x: chunk.x,
        chunk_z: chunk.z,
        data: &payload,
    }];
    world.broadcast_to_chunk(
        BlockPos::new(chunk.x * 16, 0, chunk.z * 16).chunk_position(),
        &CChunksBiomes::new(&entries),
    );
    Ok(())
}

unsafe extern "C" fn set_biome_section(
    raw: WorldRef,
    pos: Pos,
    ids: *const Str,
    count: usize,
) -> bool {
    use pumpkin_data::biome::Biome;
    if count != 64 || ids.is_null() {
        return false;
    }
    // SAFETY: the world and identifier array are borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    // SAFETY: the caller provides count readable identifiers for this call.
    let names = unsafe { std::slice::from_raw_parts(ids, count) };
    let mut values = [0; 64];
    for (value, name) in values.iter_mut().zip(names) {
        // SAFETY: identifier bytes are borrowed for the duration of the call.
        let Some(biome) = Biome::from_name(unsafe { name.str() }) else {
            return false;
        };
        *value = biome.id;
    }
    let Some(chunk) = world
        .level
        .loaded_chunks
        .get(&block_pos(pos).chunk_position())
        .map(|chunk| Arc::clone(chunk.value()))
    else {
        return false;
    };
    if !replace_section_biomes(&chunk.section, pos.y, &values) {
        return false;
    }
    chunk.dirty.store(true, Ordering::Relaxed);
    if let Err(error) = send_biome_sections(world, &chunk) {
        tracing::warn!("Failed to send biome section update: {error}");
    }
    true
}

unsafe extern "C" fn has_structure_piece_at(raw: WorldRef, pos: Pos) -> i32 {
    use pumpkin_data::structures::StructureKeys;

    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return -1;
    }
    let wanted: Vec<_> = StructureKeys::all_names()
        .iter()
        .filter_map(|name| StructureKeys::from_name(name))
        .collect();
    i32::from(world.level.world_gen().has_structure_piece_at(pos, &wanted))
}

unsafe extern "C" fn has_named_structure_piece_at(raw: WorldRef, pos: Pos, name: Str) -> i32 {
    use pumpkin_data::structures::StructureKeys;

    // SAFETY: the world and name are borrowed for this call.
    let (Some(world), Some(key)) = (unsafe { (world(raw), StructureKeys::from_name(name.str())) })
    else {
        return -1;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return -1;
    }
    i32::from(world.level.world_gen().has_structure_piece_at(pos, &[key]))
}

unsafe extern "C" fn structure_bounds_at(
    raw: WorldRef,
    pos: Pos,
    name: Str,
    index: usize,
    start: *mut abi::StructureBounds,
    pieces: *mut abi::StructureBounds,
    capacity: usize,
) -> i32 {
    use pumpkin_data::structures::StructureKeys;
    use pumpkin_world::generation::generator::WorldGenerator;

    // SAFETY: the world and name are borrowed for this call.
    let (Some(world), Some(key)) = (unsafe { (world(raw), StructureKeys::from_name(name.str())) })
    else {
        return -1;
    };
    let pos = block_pos(pos);
    if start.is_null() || (capacity != 0 && pieces.is_null()) || !world.is_in_build_limit(pos) {
        return -1;
    }
    if capacity > isize::MAX as usize / size_of::<abi::StructureBounds>() {
        return -1;
    }
    world
        .level
        .read_chunk_sync(&pos.chunk_position(), |chunk| {
            match world.level.world_gen().as_ref() {
                WorldGenerator::Noise(generator) if generator.enabled_structure_sets.is_empty() => {
                    return -2;
                }
                WorldGenerator::Flat(_) => return -2,
                WorldGenerator::Custom(_) => return -1,
                WorldGenerator::Noise(_) => {}
            }
            let tags = chunk
                .preserved_tags
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            // SAFETY: the caller provides a writable start and a non-overlapping piece buffer
            // of capacity elements; zero capacity does not require a non-null pointer.
            let (start, pieces) = unsafe {
                (
                    &mut *start,
                    if capacity == 0 {
                        &mut []
                    } else {
                        std::slice::from_raw_parts_mut(pieces, capacity)
                    },
                )
            };
            read_structure_bounds(&tags, key.to_name(), index, start, pieces)
        })
        .unwrap_or(-1)
}

fn read_structure_bounds(
    tags: &NbtCompound,
    name: &str,
    index: usize,
    start: &mut abi::StructureBounds,
    pieces: &mut [abi::StructureBounds],
) -> i32 {
    use pumpkin_nbt::tag::NbtTag;
    let Some(entries) = tags.get_list(pumpkin_world::chunk::STRUCTURE_BOUNDS_TAG) else {
        return -1;
    };
    let Some(entry) = entries
        .iter()
        .filter_map(|tag| match tag {
            NbtTag::Compound(entry) if entry.get_string("id") == Some(name) => Some(entry),
            _ => None,
        })
        .nth(index)
    else {
        return -3;
    };
    let Some(boxes) = entry.get_int_array("boxes") else {
        return -1;
    };
    if boxes.len() < 6 || !boxes.len().is_multiple_of(6) {
        return -1;
    }
    let mut boxes = boxes.as_chunks::<6>().0.iter();
    let Some(overall) = boxes.next() else {
        return -1;
    };
    let Ok(count) = i32::try_from(boxes.len()) else {
        return -1;
    };
    *start = decode_structure_bounds(overall);
    for (output, coordinates) in pieces.iter_mut().zip(boxes) {
        *output = decode_structure_bounds(coordinates);
    }
    count
}

const fn decode_structure_bounds(coordinates: &[i32; 6]) -> abi::StructureBounds {
    abi::StructureBounds {
        min: Pos {
            x: coordinates[0],
            y: coordinates[1],
            z: coordinates[2],
        },
        max: Pos {
            x: coordinates[3],
            y: coordinates[4],
            z: coordinates[5],
        },
    }
}

unsafe extern "C" fn biome_water_color(raw: WorldRef, pos: Pos) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    world
        .get_biome_if_loaded(&block_pos(pos))
        .and_then(|biome| biome.water_color)
        .and_then(|rgb| i32::try_from(rgb).ok())
        .unwrap_or(-1)
}

unsafe extern "C" fn bonemeal(raw: WorldRef, pos: Pos, expected: u32) -> bool {
    // SAFETY: the world is borrowed for the call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    let pos = block_pos(pos);
    let Some(state) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    if state.as_u32() != expected {
        return false;
    }
    world
        .block_registry
        .bone_meal(state.to_block(), &world, &pos, state)
}

unsafe extern "C" fn set_door_open(raw: WorldRef, pos: Pos, open: bool) -> bool {
    use pumpkin_core::block::blocks::doors::DoorBlock;
    use pumpkin_data::tag::{self, Taggable};

    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    let pos = block_pos(pos);
    if !world
        .get_block_state_id_if_loaded(&pos)
        .is_some_and(|state| state.to_block().has_tag(&tag::Block::MINECRAFT_DOORS))
    {
        return false;
    }
    DoorBlock::set_open(&world, &pos, open);
    true
}

unsafe extern "C" fn playing_jukebox_nearby(raw: WorldRef, center: Pos, radius: i32) -> bool {
    use pumpkin_core::block::entities::jukebox::JukeboxBlockEntity;
    // SAFETY: the world handle is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    if !(0..=32).contains(&radius) {
        return false;
    }
    let min = [
        center.x.saturating_sub(radius),
        center.y.saturating_sub(radius),
        center.z.saturating_sub(radius),
    ];
    let max = [
        center.x.saturating_add(radius),
        center.y.saturating_add(radius),
        center.z.saturating_add(radius),
    ];
    let contains = |pos: &BlockPos| {
        (min[0]..=max[0]).contains(&pos.0.x)
            && (min[1]..=max[1]).contains(&pos.0.y)
            && (min[2]..=max[2]).contains(&pos.0.z)
    };
    for x in min[0].div_euclid(16)..=max[0].div_euclid(16) {
        for z in min[2].div_euclid(16)..=max[2].div_euclid(16) {
            let chunk = block_pos(Pos {
                x: x * 16,
                y: 0,
                z: z * 16,
            })
            .chunk_position();
            // Pending NBT can still exist after a chunk has loaded; gather those
            // positions without holding the chunk lock while publishing an entity.
            let Some(pending) = world.level.read_chunk_sync(&chunk, |chunk| {
                lock(&chunk.pending_block_entities)
                    .iter()
                    .filter(|(pos, nbt)| {
                        contains(pos) && nbt.get_string("id") == Some("minecraft:jukebox")
                    })
                    .map(|(pos, _)| *pos)
                    .collect::<Vec<_>>()
            }) else {
                continue;
            };
            if let Some(live) = world.block_entities.get(&chunk)
                && live.iter().any(|(pos, entity)| {
                    contains(pos)
                        && entity
                            .as_any()
                            .downcast_ref::<JukeboxBlockEntity>()
                            .is_some_and(JukeboxBlockEntity::is_playing)
                })
            {
                return true;
            }
            if pending.iter().any(|pos| {
                world.get_block_entity(pos).is_some_and(|entity| {
                    entity
                        .as_any()
                        .downcast_ref::<JukeboxBlockEntity>()
                        .is_some_and(JukeboxBlockEntity::is_playing)
                })
            }) {
                return true;
            }
        }
    }
    false
}

unsafe extern "C" fn monster_spawn_dark(raw: WorldRef, pos: Pos) -> bool {
    // SAFETY: the world handle is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(pos);
    world.get_block_state_id_if_loaded(&pos).is_some()
        && world.level_info.load().difficulty != pumpkin_util::Difficulty::Peaceful
        && pumpkin_core::entity::mob::MobEntity::is_dark_enough_to_spawn(
            world,
            &pos,
            world.is_thundering(),
        )
}

unsafe extern "C" fn block_path(raw: WorldRef, pos: Pos, mode: u8) -> i32 {
    use abi::block_path::{AIR, LAND, PATHFINDABLE, WATER, WATER_FLUID};
    let path = match mode {
        LAND => PathComputationType::Land,
        WATER => PathComputationType::Water,
        AIR => PathComputationType::Air,
        _ => return -1,
    };
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let Some(id) = world.get_block_state_id_if_loaded(&block_pos(pos)) else {
        return -1;
    };
    let passable = world.block_registry.is_pathfindable(
        Block::from_state_id(id),
        BlockState::from_id(id),
        path,
    );
    let water = Fluid::of_block_state(id).has_tag(&tag::Fluid::MINECRAFT_WATER);
    (i32::from(passable) * PATHFINDABLE) | (i32::from(water) * WATER_FLUID)
}

unsafe extern "C" fn block_solid(raw: WorldRef, pos: Pos) -> i32 {
    // SAFETY: the world handle is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    world
        .get_block_state_id_if_loaded(&block_pos(pos))
        .map_or(-1, |id| i32::from(BlockState::from_id(id).is_solid()))
}

unsafe extern "C" fn block_solid_render(raw: WorldRef, pos: Pos) -> i32 {
    // SAFETY: the world handle is borrowed for this call.
    unsafe { world(raw) }
        .and_then(|world| world.get_block_state_id_if_loaded(&block_pos(pos)))
        .map_or(-1, |id| i32::from(id.is_solid_render()))
}

unsafe extern "C" fn world_difficulty(raw: WorldRef) -> i32 {
    // SAFETY: the world handle is borrowed for this call.
    unsafe { world(raw) }.map_or(-1, |world| {
        i32::from(world.level_info.load().difficulty as u8)
    })
}

unsafe extern "C" fn sea_level(raw: WorldRef) -> i32 {
    // SAFETY: the world handle is borrowed for this call.
    unsafe { world(raw) }.map_or(i32::MIN, |world| world.sea_level)
}

unsafe extern "C" fn block_can_occlude(raw: WorldRef, pos: Pos) -> i32 {
    // SAFETY: the world handle is borrowed for this call.
    unsafe { world(raw) }
        .and_then(|world| world.get_block_state_id_if_loaded(&block_pos(pos)))
        .map_or(-1, |id| i32::from(id.can_occlude()))
}

unsafe extern "C" fn block_movement_properties(
    raw: WorldRef,
    pos: Pos,
    out: *mut abi::BlockMovementProperties,
) -> bool {
    use pumpkin_data::block_state::PistonBehavior;

    // SAFETY: the world and output are borrowed for this call.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let Some(id) = world.get_block_state_id_if_loaded(&block_pos(pos)) else {
        return false;
    };
    let state = BlockState::from_id(id);
    *out = abi::BlockMovementProperties {
        piston_reaction: match state.piston_behavior {
            PistonBehavior::Normal => abi::PISTON_REACTION_NORMAL,
            PistonBehavior::Destroy => abi::PISTON_REACTION_DESTROY,
            PistonBehavior::Block => abi::PISTON_REACTION_BLOCK,
            PistonBehavior::Ignore => abi::PISTON_REACTION_IGNORE,
            PistonBehavior::PushOnly => abi::PISTON_REACTION_PUSH_ONLY,
        },
        replaceable: state.replaceable(),
        has_block_entity: state.has_block_entity(),
    };
    true
}

unsafe extern "C" fn lightning_interact(
    raw: WorldRef,
    positions: *const Pos,
    count: usize,
) -> usize {
    use pumpkin_core::block::blocks::{
        redstone::{buttons::ButtonBlock, lever::LeverBlock, lightning_rod::LightningRodBlock},
        weathering_copper::get_first,
    };
    use pumpkin_data::{
        block_properties::{LeverLikeProperties, LightningRodLikeProperties},
        block_transformer::{get_unwaxed, get_waxed},
        tag::Taggable,
        world::WorldEvent,
    };
    // SAFETY: the caller borrows a world and a slice of positions for the call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return 0;
    };
    if positions.is_null() || count > 8192 {
        return 0;
    }
    // SAFETY: the validated count and borrowed non-null slice are supplied by the SDK.
    let positions = unsafe { std::slice::from_raw_parts(positions, count) };
    let mut changed = 0;
    for &pos in positions {
        let pos = block_pos(pos);
        let Some(mut state) = world.get_block_state_id_if_loaded(&pos) else {
            continue;
        };
        let mut block = Block::from_state_id(state);
        let unwaxed = get_unwaxed(block.id);
        let copper = unwaxed.map_or(block, |id| id.to_block());
        let mut touched = get_first(copper)
            .filter(|first| *first != copper)
            .is_some_and(|first| {
                let cleaned = if unwaxed.is_some() {
                    get_waxed(first.id).map_or(first, |id| id.to_block())
                } else {
                    first
                };
                state = cleaned.with_properties_of(block, state);
                world.set_block_state(&pos, state, BlockFlags::NOTIFY_ALL);
                world.sync_world_event(WorldEvent::ParticlesScrape, pos, 0);
                block = cleaned;
                true
            });
        if block.has_tag(&pumpkin_data::tag::Block::MINECRAFT_BUTTONS) {
            touched |= ButtonBlock::press(&world, &pos);
        } else if block == &Block::LEVER && !LeverLikeProperties::from_state_id(state).powered {
            LeverBlock::pull(&world, &pos);
            touched = true;
        } else if block.has_tag(&pumpkin_data::tag::Block::MINECRAFT_LIGHTNING_RODS)
            && !LightningRodLikeProperties::from_state_id(state).powered
        {
            LightningRodBlock::trigger(&world, &pos);
            touched = true;
        }
        changed += usize::from(touched);
    }
    changed
}

unsafe extern "C" fn replace_for_entity(
    raw: WorldRef,
    source: abi::EntityRef,
    pos: Pos,
    expected: u32,
    next: u32,
    allow_same_block: bool,
) -> bool {
    // SAFETY: the world and source are borrowed only for this call.
    let (Some(borrowed), Some(source)) = (unsafe { (world(raw), entity(source)) }) else {
        return false;
    };
    let source_entity = source.get_entity();
    let world = source_entity.world.load_full();
    if source.get_player().is_some()
        || source_entity.is_removed()
        || !ptr::eq(borrowed, world.as_ref())
    {
        return false;
    }
    let (Some(expected), Some(next)) = (
        BlockStateId::from_runtime_id(expected),
        BlockStateId::from_runtime_id(next),
    ) else {
        return false;
    };
    let pos = block_pos(pos);
    let state = BlockState::from_id(expected);
    if expected == next
        || state.has_block_entity()
        || !(state.replaceable()
            || allow_same_block && expected.to_block().id == next.to_block().id)
        || world.get_block_state_id_if_loaded(&pos) != Some(expected)
        || !pumpkin_core::block::registry::entity_block_placement_allowed(
            &world,
            Some(source),
            pos,
            next,
        )
    {
        return false;
    }
    world
        .set_block_state_if(&pos, next, BlockFlags::NOTIFY_ALL, |current| {
            current == expected
        })
        .is_some()
}

unsafe extern "C" fn compare_state(raw: WorldRef, pos: Pos, expected: u32, next: u32) -> bool {
    // SAFETY: the callback borrows the world for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    let (Some(expected), Some(next)) = (
        BlockStateId::from_runtime_id(expected),
        BlockStateId::from_runtime_id(next),
    ) else {
        return false;
    };
    if expected == next || Block::from_state_id(expected).id != Block::from_state_id(next).id {
        return false;
    }
    world
        .set_block_state_if(
            &block_pos(pos),
            next,
            BlockFlags::NOTIFY_LISTENERS | BlockFlags::NOTIFY_NEIGHBORS,
            |current| current == expected,
        )
        .is_some()
}

unsafe extern "C" fn compare_transition(
    raw: WorldRef,
    update: BlockUpdate,
    expected: u32,
    event: Str,
    position: abi::Vec3,
    source: i32,
) -> bool {
    // SAFETY: the world handle is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    // SAFETY: the event bytes are borrowed for this call.
    let Ok(event) = std::str::from_utf8(unsafe { event.bytes() }) else {
        return false;
    };
    compare_transition_in_world(&world, update, expected, event, position, source)
}

pub fn compare_transition_in_world(
    world: &Arc<World>,
    update: BlockUpdate,
    expected: u32,
    event: &str,
    abi::Vec3([x, y, z]): abi::Vec3,
    source: i32,
) -> bool {
    use pumpkin_core::world::game_event::GameEventContext;
    use pumpkin_data::game_event::GameEvent;

    let (Some(expected), Some(next), Some(flags)) = (
        BlockStateId::from_runtime_id(expected),
        BlockStateId::from_runtime_id(update.state),
        native_write_flags(update.flags),
    ) else {
        return false;
    };
    if expected == next {
        return false;
    }
    let event = if event.is_empty() {
        None
    } else {
        let Some(kind) = GameEvent::from_name(event) else {
            return false;
        };
        if ![x, y, z].into_iter().all(f64::is_finite) {
            return false;
        }
        let source = if source == -1 {
            None
        } else {
            let Some(entity) = world.get_entity_by_id(source) else {
                return false;
            };
            Some(entity)
        };
        Some((kind, source))
    };
    if world
        .set_block_state_if(&block_pos(update.position), next, flags, |current| {
            current == expected
        })
        .is_none()
    {
        return false;
    }
    if let Some((kind, source)) = event {
        world.emit_game_event_with_context(
            kind.name(),
            Vector3::new(x, y, z),
            &GameEventContext {
                source_entity: source.as_deref(),
            },
        );
    }
    true
}

unsafe extern "C" fn dimension_id(raw: WorldRef) -> Str {
    // SAFETY: the world handle is borrowed for the synchronous callback.
    unsafe { world(raw) }.map_or(Str::EMPTY, |world| {
        Str::from(world.dimension.minecraft_name)
    })
}

unsafe extern "C" fn is_thundering(raw: WorldRef) -> bool {
    // SAFETY: the world is borrowed for this call.
    unsafe { world(raw) }.is_some_and(World::is_thundering)
}

unsafe extern "C" fn set_weather(raw: WorldRef, mode: u8, ticks: i32) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    if ticks <= 0 || mode > 2 {
        return false;
    }
    let (clear, rain) = if mode == 0 { (ticks, 0) } else { (0, ticks) };
    world
        .weather
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .set_weather_parameters(world, clear, rain, mode != 0, mode == 2);
    true
}

unsafe extern "C" fn weather_state(raw: WorldRef, out: *mut abi::WeatherState) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    if out.is_null() {
        return false;
    }
    let weather = world
        .weather
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let state = abi::WeatherState {
        clear_time: weather.clear_weather_time,
        rain_time: weather.rain_time,
        thunder_time: weather.thunder_time,
        raining: weather.raining,
        thundering: weather.thundering,
        cycle_enabled: world.level_info.load().game_rules.advance_weather,
    };
    // SAFETY: caller supplies a writable output for this call.
    unsafe { out.write(state) };
    true
}

unsafe extern "C" fn set_weather_state(raw: WorldRef, state: abi::WeatherState) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    if state.clear_time < 0 || state.rain_time < 0 || state.thunder_time < 0 {
        return false;
    }
    let mut weather = world
        .weather
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    weather.set_weather_parameters(
        world,
        state.clear_time,
        state.rain_time,
        state.raining,
        state.thundering,
    );
    weather.thunder_time = state.thunder_time;
    true
}

unsafe extern "C" fn raycast(
    raw: WorldRef,
    from: abi::Vec3,
    to: abi::Vec3,
    except: i32,
    block: *mut Pos,
    entity: *mut i32,
) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let Some((from, hit)) = trace_colliders(world, from, to) else {
        return -1;
    };
    let id = world
        .ray_trace_entities(from, hit.location)
        .into_iter()
        .find(|(candidate, _, _)| {
            candidate.get_entity().entity_id != except && candidate.can_be_hit_by_projectile()
        })
        .map_or(-1, |(candidate, _, _)| candidate.get_entity().entity_id);
    // SAFETY: non-null output pointers are writable for the call.
    if let Some(out) = unsafe { entity.as_mut() } {
        *out = id;
    }
    if hit.is_miss {
        return 0;
    }
    // SAFETY: non-null output pointers are writable for the call.
    if let Some(out) = unsafe { block.as_mut() } {
        *out = crate::native::pos(hit.block_pos);
    }
    1
}

fn trace_colliders(
    world: &World,
    from: abi::Vec3,
    to: abi::Vec3,
) -> Option<(Vector3<f64>, pumpkin_world::clip::BlockHitResult)> {
    use pumpkin_world::clip::{ClipBlock, ClipContext, ClipFluid};
    let [x, y, z] = from.0;
    let [a, b, c] = to.0;
    if ![x, y, z, a, b, c]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 30_000_000.0)
    {
        return None;
    }
    let from = Vector3::new(x, y, z);
    let to = Vector3::new(a, b, c);
    if (to - from).length() > 256.0 {
        return None;
    }
    Some((
        from,
        world.clip(&ClipContext::new(
            from,
            to,
            ClipBlock::Collider,
            ClipFluid::None,
        )),
    ))
}

unsafe extern "C" fn clip_colliders(
    raw: WorldRef,
    from: abi::Vec3,
    to: abi::Vec3,
    out: *mut abi::OutlineHit,
) -> bool {
    // SAFETY: the world and output pointer are borrowed for this call.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let Some((_, hit)) = trace_colliders(world, from, to) else {
        return false;
    };
    *out = abi::OutlineHit {
        location: abi::Vec3([hit.location.x, hit.location.y, hit.location.z]),
        block: crate::native::pos(hit.block_pos),
        face: hit.direction as u8,
        hit: !hit.is_miss,
        inside: hit.is_inside,
        tagged: false,
    };
    true
}

unsafe extern "C" fn filtered_outline(
    raw: WorldRef,
    from: abi::Vec3,
    to: abi::Vec3,
    tag: Str,
    out: *mut abi::OutlineHit,
) -> bool {
    let Some(members) = crate::tags::resolve(Str::from("block"), tag) else {
        return false;
    };
    let members: HashSet<_> = members
        .iter()
        .filter_map(|id| Block::from_registry_key(id))
        .map(|b| b.id)
        .collect();
    // SAFETY: forwarded borrowed world and output pointer.
    unsafe {
        outline_impl(
            raw,
            from,
            to,
            Some(&|block| members.contains(&block.id)),
            OutlineFluids::None,
            out,
        )
    }
}

pub unsafe extern "C" fn outline(
    raw: WorldRef,
    from: abi::Vec3,
    to: abi::Vec3,
    out: *mut abi::OutlineHit,
) -> bool {
    // SAFETY: forwarded borrowed world and output pointer.
    unsafe { outline_impl(raw, from, to, None, OutlineFluids::None, out) }
}

pub unsafe extern "C" fn source_outline(
    raw: WorldRef,
    from: abi::Vec3,
    to: abi::Vec3,
    out: *mut abi::OutlineHit,
) -> bool {
    // SAFETY: forwarded borrowed world and output pointer.
    unsafe { outline_impl(raw, from, to, None, OutlineFluids::Source, out) }
}

unsafe extern "C" fn outline_with_fluids(
    raw: WorldRef,
    from: abi::Vec3,
    to: abi::Vec3,
    out: *mut abi::OutlineHit,
) -> bool {
    // SAFETY: forwarded borrowed world and output pointer.
    unsafe { outline_impl(raw, from, to, None, OutlineFluids::Any, out) }
}

#[derive(Clone, Copy)]
enum OutlineFluids {
    None,
    Source,
    Any,
}

unsafe fn outline_impl(
    raw: WorldRef,
    from: abi::Vec3,
    to: abi::Vec3,
    filter: Option<&dyn Fn(&Block) -> bool>,
    fluids: OutlineFluids,
    out: *mut abi::OutlineHit,
) -> bool {
    use pumpkin_world::clip::{
        BlockHitResult, clip_outline_with_interaction_override, traverse_blocks,
    };
    // SAFETY: borrowed world and writable output for this call.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    if !from
        .0
        .iter()
        .chain(&to.0)
        .all(|v| v.is_finite() && v.abs() < 30_000_000.0)
    {
        return false;
    }
    let [x, y, z] = from.0;
    let from = Vector3::new(x, y, z);
    let [x, y, z] = to.0;
    let to = Vector3::new(x, y, z);
    if (to - from).length_squared() > 256.0 * 256.0 {
        return false;
    }
    let read = |pos: &BlockPos| {
        if world.is_in_height_limit(pos.0.y) {
            world.get_block_state_if_loaded(pos)
        } else {
            Some(Block::AIR.default_state)
        }
    };
    let mut unavailable = false;
    let hit = traverse_blocks(from, to, |pos| {
        let Some(state) = read(pos) else {
            unavailable = true;
            // Stop the traversal immediately; the caller receives failure.
            return Some(BlockHitResult::miss(to, BlockDirection::Up, *pos));
        };
        let block_hit = filter
            .is_none_or(|matches| matches(state.id.to_block()))
            .then(|| clip_outline_with_interaction_override(state, pos, from, to))
            .flatten();
        let fluid_hit = match fluids {
            OutlineFluids::None => None,
            OutlineFluids::Source => {
                crate::fluid_world::clip_source(world, pos, state.id, from, to)
            }
            OutlineFluids::Any => crate::fluid_world::outline_hit(world, pos, state.id, from, to),
        };
        if let Some(fluid_hit) = fluid_hit
            && block_hit.is_none_or(|hit| {
                (fluid_hit.location - from).length_squared()
                    < (hit.location - from).length_squared()
            })
        {
            return Some(fluid_hit);
        }
        block_hit
    });
    if unavailable {
        return false;
    }
    let delta = from - to;
    let hit = hit.unwrap_or_else(|| {
        BlockHitResult::miss(
            to,
            BlockDirection::get_nearest(delta.x, delta.y, delta.z),
            BlockPos::floored_v(to),
        )
    });
    let Some(state) = read(&hit.block_pos) else {
        return false;
    };
    *out = abi::OutlineHit {
        location: abi::Vec3([hit.location.x, hit.location.y, hit.location.z]),
        block: crate::native::pos(hit.block_pos),
        face: hit.direction as u8,
        hit: !hit.is_miss,
        inside: hit.is_inside,
        tagged: filter.is_some_and(|matches| matches(state.id.to_block())),
    };
    true
}

unsafe extern "C" fn in_biome(raw: WorldRef, pos: Pos, biomes: Str) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    // SAFETY: the string is borrowed for this call.
    let biomes = unsafe { biomes.str() };
    let pos = block_pos(pos);
    if !world
        .level
        .loaded_chunks
        .contains_key(&pos.chunk_position())
    {
        return -1;
    }
    i32::from(crate::mobs::in_biomes(biomes, world.get_biome(&pos)))
}

pub static SEEDED_BLOCK_BIOME: abi::SeededBlockBiomeV1 = abi::SeededBlockBiomeV1 {
    size: size_of::<abi::SeededBlockBiomeV1>(),
    contains: in_seeded_biome,
};

unsafe extern "C" fn in_seeded_biome(raw: WorldRef, pos: Pos, biomes: Str) -> i32 {
    // SAFETY: the world is borrowed only for this callback.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    if biomes.len != 0 && biomes.ptr.is_null() {
        return -1;
    }
    // SAFETY: the caller lends the selector bytes for the duration of this callback.
    let Ok(selector) = std::str::from_utf8(unsafe { biomes.bytes() }) else {
        return -1;
    };
    world
        .get_biome_if_loaded(&block_pos(pos))
        .map_or(-1, |biome| {
            i32::from(crate::mobs::in_biomes(selector, biome))
        })
}

unsafe extern "C" fn surface_height(raw: WorldRef, x: i32, z: i32, heightmap: u8) -> i32 {
    use pumpkin_world::chunk::ChunkHeightmapType;
    let kind = match heightmap {
        abi::heightmap::WORLD_SURFACE => ChunkHeightmapType::WorldSurface,
        abi::heightmap::MOTION_BLOCKING => ChunkHeightmapType::MotionBlocking,
        abi::heightmap::MOTION_BLOCKING_NO_LEAVES => ChunkHeightmapType::MotionBlockingNoLeaves,
        _ => return i32::MIN,
    };
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return i32::MIN;
    };
    let chunk = BlockPos::new(x, 0, z).chunk_position();
    if !world.level.loaded_chunks.contains_key(&chunk) {
        return i32::MIN;
    }
    // Pumpkin keeps the top block's y; vanilla answers the free y above it.
    world.get_heightmap_height(kind, x, z) + 1
}

unsafe extern "C" fn surface_map_colors(
    raw: WorldRef,
    columns: *const [i32; 2],
    colors: *mut i32,
    count: usize,
) -> bool {
    // SAFETY: the world is borrowed for the call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    if count > abi::MAX_SURFACE_MAP_COLORS || columns.is_null() || colors.is_null() {
        return false;
    }
    // SAFETY: the ABI caller supplies disjoint buffers covering count elements.
    let (columns, colors) = unsafe {
        (
            std::slice::from_raw_parts(columns, count),
            std::slice::from_raw_parts_mut(colors, count),
        )
    };
    for (&[x, z], color) in columns.iter().zip(colors) {
        *color = -1;
        if !(-30_000_000..30_000_000).contains(&x)
            || !(-30_000_000..30_000_000).contains(&z)
            || !world
                .level
                .loaded_chunks
                .contains_key(&BlockPos::new(x, 0, z).chunk_position())
        {
            continue;
        }
        let y = world.get_top_block(Vector2::new(x, z));
        if let Some(state) = world.get_block_state_id_if_loaded(&BlockPos::new(x, y, z)) {
            let id = pumpkin_data::content::state_map_color(state)
                .unwrap_or_else(|| state.to_block().map_color);
            if let Some(map_color) = MapColor::from_id(id).filter(|color| color.id != 0) {
                *color = map_color.col as i32;
            }
        }
    }
    true
}

// At most one outstanding locator chunk fetch across the host. A timed-out
// caller does not cancel Pumpkin's fetch: it must finish to release its ticket.
static LANDING_FETCH: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

fn landing_hazard(id: BlockStateId) -> bool {
    matches!(
        id.to_block().id,
        BlockId::FIRE
            | BlockId::SOUL_FIRE
            | BlockId::MAGMA_BLOCK
            | BlockId::CAMPFIRE
            | BlockId::SOUL_CAMPFIRE
            | BlockId::CACTUS
            | BlockId::SWEET_BERRY_BUSH
            | BlockId::WITHER_ROSE
            | BlockId::POWDER_SNOW
            | BlockId::POINTED_DRIPSTONE
            | BlockId::NETHER_PORTAL
            | BlockId::END_PORTAL
            | BlockId::END_GATEWAY
            | BlockId::VOID_AIR
    ) || Fluid::of_block_state(id).id != Fluid::EMPTY.id
}

fn safe_standing_at(y: i32, state_at: &impl Fn(i32) -> Option<BlockStateId>) -> Option<bool> {
    let free = |id: BlockStateId| {
        !landing_hazard(id)
            && BlockState::from_id(id)
                .get_block_collision_shapes()
                .next()
                .is_none()
    };
    let (support, feet, head) = (state_at(y - 1)?, state_at(y)?, state_at(y + 1)?);
    Some(
        !landing_hazard(support)
            && BlockState::from_id(support).is_side_solid(BlockDirection::Up)
            && free(feet)
            && free(head),
    )
}

fn landing_column(
    bottom: i32,
    top: i32,
    surface: i32,
    state_at: impl Fn(i32) -> Option<BlockStateId>,
) -> Option<i32> {
    // Both feet and head must be inside build height, with support below.
    let first = bottom.checked_add(1)?;
    let last = top.checked_sub(1)?.min(surface.saturating_add(1));
    for y in (first..=last).rev() {
        if safe_standing_at(y, &state_at)? {
            return Some(y);
        }
    }
    None
}

fn landing_nearest(
    bottom: i32,
    top: i32,
    hint: i32,
    state_at: impl Fn(i32) -> Option<BlockStateId>,
) -> Option<i32> {
    let lower = bottom.checked_add(1)?;
    let upper = top.checked_sub(1)?;
    if lower > upper {
        return None;
    }
    let hint = hint.clamp(lower, upper);
    let distance = (i64::from(upper) - i64::from(hint)).max(i64::from(hint) - i64::from(lower));
    for offset in 0..=distance {
        for y in [
            Some(i64::from(hint) + offset),
            (offset != 0).then_some(i64::from(hint) - offset),
        ]
        .into_iter()
        .flatten()
        .filter_map(|y| i32::try_from(y).ok())
        .filter(|y| (lower..=upper).contains(y))
        {
            if safe_standing_at(y, &state_at)? {
                return Some(y);
            }
        }
    }
    None
}

unsafe extern "C" fn safe_landing_near_loaded(raw: WorldRef, x: i32, z: i32, hint: i32) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return i32::MIN;
    };
    let pos = BlockPos::new(x, 0, z);
    if !World::is_valid_horizontally(pos)
        || !lock(&world.worldborder).is_within_bounds(f64::from(x) + 0.5, f64::from(z) + 0.5, -0.3)
    {
        return i32::MAX;
    }
    world
        .level
        .read_chunk_sync(&pos.chunk_position(), |chunk| {
            landing_nearest(world.get_bottom_y(), world.get_top_y(), hint, |y| {
                chunk.section.get_block_absolute_y(
                    x.rem_euclid(16) as usize,
                    y,
                    z.rem_euclid(16) as usize,
                )
            })
            .unwrap_or(i32::MAX)
        })
        .unwrap_or(i32::MIN)
}

unsafe extern "C" fn safe_landing_y(raw: WorldRef, x: i32, z: i32) -> i32 {
    // SAFETY: the world is borrowed for the duration of this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return i32::MIN;
    };
    scan_landing_y(world, x, z, true)
}

unsafe extern "C" fn safe_landing_y_loaded(raw: WorldRef, x: i32, z: i32) -> i32 {
    // SAFETY: the world is borrowed for the duration of this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return i32::MIN;
    };
    scan_landing_y(world, x, z, false)
}

fn scan_landing_y(world: &World, x: i32, z: i32, allow_fetch: bool) -> i32 {
    use pumpkin_world::{chunk::ChunkHeightmapType, level::SyncChunk};

    let pos = BlockPos::new(x, 0, z);
    if !World::is_valid_horizontally(pos)
        || !lock(&world.worldborder).is_within_bounds(f64::from(x) + 0.5, f64::from(z) + 0.5, -0.3)
    {
        return i32::MIN;
    }
    let bottom = world.get_bottom_y();
    let top = world.get_top_y();
    let chunk_pos = pos.chunk_position();
    let scan = move |chunk: &SyncChunk| {
        let surface = lock(&chunk.heightmap).get(ChunkHeightmapType::WorldSurface, x, z, bottom);
        landing_column(bottom, top, surface, |y| {
            chunk.section.get_block_absolute_y(
                x.rem_euclid(16) as usize,
                y,
                z.rem_euclid(16) as usize,
            )
        })
    };
    if let Some(y) = world.level.read_chunk_sync(&chunk_pos, scan) {
        return y.unwrap_or(i32::MIN);
    }
    if !allow_fetch {
        return i32::MIN;
    }
    let (Some(server), Ok(permit)) = (world.server.upgrade(), LANDING_FETCH.try_acquire()) else {
        return i32::MIN;
    };
    let level = world.level.clone();
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    // Do not cancel get_or_fetch_chunk on timeout: its native force ticket is
    // released after the fetch completes. The permit caps outstanding work.
    drop(server.runtime.spawn(async move {
        let y = level.get_or_fetch_chunk(chunk_pos, scan).await;
        let _ = send.send(y);
        drop(permit);
    }));
    receive
        .recv_timeout(std::time::Duration::from_secs(1))
        .ok()
        .flatten()
        .unwrap_or(i32::MIN)
}

unsafe extern "C" fn can_see_sky(raw: WorldRef, pos: Pos) -> bool {
    // SAFETY: the world is borrowed for this call.
    unsafe { world(raw) }.is_some_and(|world| world.can_see_sky(&block_pos(pos)))
}

unsafe extern "C" fn raining_at(raw: WorldRef, pos: Pos) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let position = block_pos(pos);
    if world.get_block_state_id_if_loaded(&position).is_none() {
        return -1;
    }
    i32::from(world.is_raining_at(&position))
}

unsafe extern "C" fn snowing_at(raw: WorldRef, pos: Pos) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let position = block_pos(pos);
    if world.get_block_state_id_if_loaded(&position).is_none() {
        return -1;
    }
    i32::from(world.has_precipitation_at(&position) && !world.is_raining_at(&position))
}

unsafe extern "C" fn entity_ticking(raw: WorldRef, pos: Pos) -> bool {
    // SAFETY: the caller lends the world for this synchronous query.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let (chunk, _) = block_pos(pos).chunk_and_chunk_relative_position();
    // Match the active/loaded intersection used by the entity tick.
    let active = crate::read(&world.active_chunks).contains(&chunk);
    active && world.level.is_chunk_loaded(&chunk)
}

unsafe extern "C" fn ring_bell(raw: WorldRef, pos: Pos, expected: u32, direction: u8) -> bool {
    use pumpkin_core::block::blocks::redstone::bell;
    use pumpkin_data::block_properties::HorizontalFacing;

    let direction = match direction {
        2 => HorizontalFacing::North,
        3 => HorizontalFacing::South,
        4 => HorizontalFacing::West,
        5 => HorizontalFacing::East,
        _ => return false,
    };
    // SAFETY: the world is borrowed for this synchronous call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    let pos = block_pos(pos);
    if !world
        .get_block_state_id_if_loaded(&pos)
        .is_some_and(|state| state.as_u32() == expected && state.to_block().id == Block::BELL.id)
    {
        return false;
    }
    bell::ring_bell(pos, &world, Some(direction), None)
}

unsafe extern "C" fn noise_column_top(
    raw: WorldRef,
    x: i32,
    z: i32,
    block: Str,
    output: *mut i32,
) -> bool {
    if !(-30_000_000..=30_000_000).contains(&x)
        || !(-30_000_000..=30_000_000).contains(&z)
        || block.len == 0
        || block.len > 256
        || block.ptr.is_null()
    {
        return false;
    }
    // SAFETY: the world, key and output are borrowed for this synchronous call.
    let (Some(world), Some(output), name) =
        (unsafe { world(raw) }, unsafe { output.as_mut() }, unsafe {
            block.str()
        })
    else {
        return false;
    };
    let Some(block) = name.strip_prefix("minecraft:").and_then(Block::from_name) else {
        return false;
    };
    let Some(height) = world.level.world_gen().noise_column_top(x, z, block) else {
        return false;
    };
    *output = height;
    true
}

unsafe extern "C" fn generation_seed(raw: WorldRef, output: *mut u64) -> bool {
    // SAFETY: the world and output are borrowed for this synchronous call.
    let (Some(world), Some(output)) = (unsafe { world(raw) }, unsafe { output.as_mut() }) else {
        return false;
    };
    *output = world.level.world_gen().seed();
    true
}

unsafe extern "C" fn bottle_full_beehive(
    raw: WorldRef,
    position: Pos,
    expected: u32,
    payment: abi::HiveBottlePayment,
    ctx: *mut std::ffi::c_void,
) -> bool {
    use pumpkin_core::block::entities::beehive::BeehiveBlockEntity;
    use pumpkin_data::block_properties::BeeNestLikeProperties;

    // SAFETY: the synchronous mod visit lends the world and payment context.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    let pos = block_pos(position);
    let Some(state) = world
        .get_block_state_id_if_loaded(&pos)
        .filter(|s| s.as_u32() == expected)
    else {
        return false;
    };
    let block = state.to_block();
    if !world.is_in_build_limit(pos)
        || (block.id != Block::BEEHIVE.id && block.id != Block::BEE_NEST.id)
    {
        return false;
    }
    let mut properties = BeeNestLikeProperties::from_state_id(state);
    if properties.honey_level != 5 {
        return false;
    }
    let Some(native) = world.get_block_entity(&pos) else {
        return false;
    };
    let Some(hive) = native.as_any().downcast_ref::<BeehiveBlockEntity>() else {
        return false;
    };
    properties.honey_level = 0;
    let empty = properties.to_state_id(block);
    if world
        .set_block_state_if(&pos, empty, BlockFlags::NOTIFY_ALL, |live| live == state)
        .is_none()
    {
        return false;
    }
    // The caller can settle storage or a loaded native item output. It cannot
    // alter this hive or keep the callback context. Do not release bees on refusal.
    // SAFETY: the callback borrows the still-live context for this one call.
    let paid = unsafe { payment(ctx) };
    let same_hive = world
        .get_block_entity(&pos)
        .is_some_and(|live| std::sync::Arc::ptr_eq(&native, &live));
    if same_hive {
        if paid {
            if world.get_block_state_id_if_loaded(&pos) == Some(empty) {
                hive.release_neutrally(&world, empty);
            }
            world.update_neighbour_for_output_signal(&pos, block);
        } else {
            // An intervening replacement is not this payment's preimage.
            world.set_block_state_if(&pos, state, BlockFlags::NOTIFY_ALL, |live| live == empty);
        }
    }
    paid
}

unsafe extern "C" fn harvest_beehive(
    raw: WorldRef,
    position: Pos,
    expected: u32,
    raider: abi::EntityRef,
    radius: f64,
    anger_ticks: i32,
    stay_out_ticks: i32,
) -> i32 {
    use pumpkin_core::{
        block::entities::beehive::BeehiveBlockEntity,
        entity::{
            mob::{Mob, neutral::NeutralMob},
            passive::bee::BeeEntity,
        },
        plugin::api::events::entity::entity_target::TargetReason,
    };
    use pumpkin_data::block_properties::BeeNestLikeProperties;
    use pumpkin_util::math::boundingbox::BoundingBox;
    if !(0.0..=32.0).contains(&radius) || anger_ticks < 0 || stay_out_ticks < 0 {
        return -1;
    }
    // SAFETY: both handles are borrowed synchronously from the mod callback.
    let (Some(world), Some(raider)) = ((unsafe { world(raw) }).and_then(shared), unsafe {
        entity(raider)
    }) else {
        return -1;
    };
    if !ptr::eq(raider.get_entity().world.load().as_ref(), world.as_ref())
        || !world.level_info.load().game_rules.mob_griefing
    {
        return -1;
    }
    let position = block_pos(position);
    let Some(state) = world
        .get_block_state_id_if_loaded(&position)
        .filter(|state| state.as_u32() == expected)
    else {
        return -1;
    };
    let block = state.to_block();
    if block.id != Block::BEE_NEST.id && block.id != Block::BEEHIVE.id {
        return -1;
    }
    let mut properties = BeeNestLikeProperties::from_state_id(state);
    let honey = properties.honey_level;
    if honey == 0 {
        return -1;
    }
    let Some(block_entity) = world.get_block_entity(&position) else {
        return -1;
    };
    let Some(hive) = block_entity.as_any().downcast_ref::<BeehiveBlockEntity>() else {
        return -1;
    };
    properties.honey_level = 0;
    let drained = properties.to_state_id(block);
    if world
        .set_block_state_if(&position, drained, BlockFlags::NOTIFY_ALL, |current| {
            current == state
        })
        .is_none()
    {
        return -1;
    }
    hive.release_occupants(&world, drained, true, None);
    world.update_neighbour_for_output_signal(&position, block);
    if let Some(target) = world.get_entity_by_id(raider.get_entity().entity_id) {
        let base = position.to_f64();
        let bounds = BoundingBox::new(
            base.add_raw(-radius, -radius, -radius),
            base.add_raw(radius, radius, radius),
        );
        for actor in
            world.get_entities_of_type_at_box(&bounds, |kind| kind.id == EntityType::BEE.id)
        {
            if let Some(bee) = actor.cast_any().downcast_ref::<BeeEntity>() {
                bee.set_time_to_remain_angry(anger_ticks);
                bee.set_persistent_anger_target(Some(target.get_entity().entity_uuid));
                bee.set_mob_target(Some(target.clone()), TargetReason::Angry);
                bee.cannot_enter_hive_ticks
                    .store(stay_out_ticks, Ordering::Relaxed);
            }
        }
    }
    i32::from(honey)
}

unsafe extern "C" fn raw_brightness(raw: WorldRef, position: Pos, sky_darken: u8) -> i32 {
    // SAFETY: the host owns the borrowed world for the duration of the callback.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let pos = block_pos(position);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return -1;
    }
    i32::from(world.get_raw_brightness(&pos, sky_darken))
}

unsafe extern "C" fn sky_light(raw: WorldRef, position: Pos) -> i32 {
    // SAFETY: the host owns the borrowed world for the duration of the callback.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let pos = block_pos(position);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return -1;
    }
    if !world.dimension.has_skylight {
        return 0;
    }
    i32::from(world.get_sky_light_level(&pos))
}

unsafe extern "C" fn sky_darken(raw: WorldRef) -> i32 {
    // SAFETY: the host owns the borrowed world for the duration of the callback.
    unsafe { world(raw) }.map_or(-1, World::get_sky_darken)
}

const MAX_BATCH: usize = 4096;

pub struct Registration {
    id: String,
    name: String,
    entity: String,
    default_entity: bool,
    item_model: String,
    item_alias: Option<String>,
    potted_plant: bool,
    stripped_to: Option<String>,
    item_components: Option<DefaultComponents>,
    dispense: Option<DispenserAction>,
    item_tick: Option<(f64, abi::GroundItemTickFn)>,
    carried_item_tick: Option<abi::CarriedItemTickFn>,
    nested_wearer: NestedWearerHooks,
    states: Vec<RegisteredState>,
    material: Option<BlockMaterial>,
    falling: bool,
    falling_landing: Option<abi::FallingLandingFn>,
    stateless_falling: Option<StatelessFalling>,
    native_rail_pass: Option<abi::NativeRailPassFn>,
    mining_experience: Option<pumpkin_util::math::experience::Experience>,
    placement: Option<abi::ContentPlacement>,
    native_placement: Option<NativePlacement>,
    sign_wall: Option<String>,
    sign_text_colors: [Option<DyeColor>; 2],
    item_input: Option<abi::ItemInputFn>,
    hopper_transfer: Option<abi::HopperTransferFn>,
    hopper_entity_output: Option<abi::HopperEntityOutputFn>,
    item_insert_plan: Option<abi::ContainerInsertPlanFn>,
    item_extract_plan: Option<abi::ContainerExtractPlanFn>,
    item_snapshot_view: Option<abi::ContainerSnapshotViewFn>,
    item_snapshot_capacity: Option<abi::ContainerSnapshotCapacityFn>,
    item_output: Option<(u32, abi::ItemOutputFn)>,
    item_output_candidates: Option<abi::ItemOutputCandidatesFn>,
    item_output_view: Option<(abi::ItemOutputPageFn, abi::ItemOutputLimitFn)>,
    item_stack_access: Option<(abi::ContentStackInsertFn, abi::ContentStackExtractFn)>,
    dispense_target: Option<abi::DispenseTargetFn>,
    random_tick: Option<abi::ContentRandomTick>,
    active_entity_tick_end: Option<abi::ContentActiveEntityTickEnd>,
    scheduled_tick: Option<ScheduledBlockCallbacks>,
    comparator_output: Option<abi::ContentComparatorOutput>,
    tooltip: Option<moddedmc_api::block_tooltips::Read>,
    physics: Option<content::BlockPhysics>,
    sound_profile: Option<pumpkin_data::block_state::SoundType>,
    landing_damage_multiplier: Option<f32>,
    step: Option<abi::BlockStepFn>,
    land: Option<abi::BlockLandFn>,
    landing_bounce: Option<[f64; 2]>,
    allows_sneak_use: bool,
    skip_tick_events: bool,
    fire: Option<content::BlockFire>,
    copper_stage: Option<usize>,
    copper_ids: Option<[String; 8]>,
    model_tints: std::collections::BTreeMap<u8, content_pack::ModelTint>,
}

pub struct ItemRegistration {
    pub(crate) id: String,
    name: String,
    carrier: &'static Item,
    model: String,
    use_animation: Option<(u16, ConsumeAnimation)>,
    max_damage: Option<u16>,
    components: Vec<(DataComponent, Box<dyn DataComponentImpl>)>,
    removed_components: Vec<DataComponent>,
    fish_bucket: Option<FishBucketBinding>,
    fluid_pair: Option<FluidIdentity>,
    egg_mob: Option<String>,
    arrow: Option<ArrowRegistration>,
    crafting_remainder: Option<String>,
    ranged: Option<pumpkin_core::item::items::ranged_profile::RangedProfile>,
    dispense: Option<DispenserAction>,
    item_tick: Option<(f64, abi::GroundItemTickFn)>,
    carried_item_tick: Option<abi::CarriedItemTickFn>,
    nested_wearer: NestedWearerHooks,
    fixed_potion_finish: bool,
    mining_overflow: Option<u8>,
    gauge: Option<content_pack::ItemGauge>,
    energy_gauge: Option<content_pack::ItemEnergyGauge>,
    hide_from_creative: bool,
}

struct ArrowRegistration {
    velocity_multiplier: f32,
    water_inertia: f64,
    after_hurt: abi::ArrowHurtFn,
    lifecycle: Option<(abi::ArrowTickFn, abi::ArrowImpactFn)>,
    post_hit: Option<abi::ArrowPostHitFn>,
}

struct RetainedSourceDefinition {
    dry: Arc<BTreeMap<String, String>>,
    source: String,
}

pub struct RegisteredState {
    map_color: Option<u8>,
    pub properties: Arc<BTreeMap<String, String>>,
    comparator_output: Option<u8>,
    luminance: Option<u8>,
    face_support: Option<u8>,
    connections: Option<content::ConnectionOverrides>,
    predicates: Option<content::StatePredicates>,
    water_fill: Option<bool>,
    retained_source: Option<RetainedSourceDefinition>,
    pub physical: &'static BlockState,
    pub(crate) shape: Vec<pumpkin_util::math::boundingbox::BoundingBox>,
    outline_shape: Option<Vec<pumpkin_util::math::boundingbox::BoundingBox>>,
    collision_callback: Option<abi::ContentCollisionShape>,
    landing: Option<LandingScales>,
    collision_envelope: Option<pumpkin_util::math::boundingbox::BoundingBox>,
    pub(crate) visual: content_pack::StateAssets,
}

/// Each combination of extra properties must supply every state of the template geometry.
pub fn has_complete_geometry(
    states: &[RegisteredState],
    expected: usize,
    shape: impl Fn(&RegisteredState) -> Option<Vec<pumpkin_data::Property>>,
) -> bool {
    if states.is_empty() || !states.len().is_multiple_of(expected) {
        return false;
    }
    // Common case (most slabs, stairs, and walls): single geometry group with no extra properties.
    if states.len() == expected {
        let mut seen = HashSet::with_capacity(expected);
        let mut expected_extra: Option<Vec<(&str, &str)>> = None;
        for state in states {
            let Some(shape) = shape(state) else {
                return false;
            };
            if shape.iter().any(|property| {
                state
                    .properties
                    .get(property.key_str())
                    .is_none_or(|value| value != property.value_str())
            }) {
                return false;
            }
            if state.properties.len() != shape.len() {
                let extra: Vec<(&str, &str)> = state
                    .properties
                    .iter()
                    .filter(|(key, _)| {
                        !shape
                            .iter()
                            .any(|property| property.key_str() == key.as_str())
                    })
                    .map(|(key, value)| (key.as_str(), value.as_str()))
                    .collect();
                match &expected_extra {
                    None => expected_extra = Some(extra),
                    Some(prev) if prev != &extra => return false,
                    Some(_) => {}
                }
            } else if expected_extra.as_ref().is_some_and(|prev| !prev.is_empty()) {
                return false;
            }
            if !seen.insert(shape) {
                return false;
            }
        }
        return seen.len() == expected;
    }
    let mut groups =
        HashMap::<Vec<(&str, &str)>, HashSet<_>>::with_capacity(states.len() / expected);
    for state in states {
        let Some(shape) = shape(state) else {
            return false;
        };
        if shape.iter().any(|property| {
            state
                .properties
                .get(property.key_str())
                .is_none_or(|value| value != property.value_str())
        }) {
            return false;
        }
        let extra = state
            .properties
            .iter()
            .filter(|(key, _)| {
                !shape
                    .iter()
                    .any(|property| property.key_str() == key.as_str())
            })
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        if !groups.entry(extra).or_default().insert(shape) {
            return false;
        }
    }
    groups.values().all(|group| group.len() == expected)
}

const STAIR_GEOMETRY_PROPERTIES: usize = 4;
const WALL_GEOMETRY_PROPERTIES: usize = 6;

fn shape_template(block: &RuntimeBlock) -> Option<(&'static dyn BlockBehaviour, usize)> {
    if block.stairs() {
        Some((&StairBlock, STAIR_GEOMETRY_PROPERTIES))
    } else if block.wall() {
        Some((&WallBlock, WALL_GEOMETRY_PROPERTIES))
    } else {
        None
    }
}

fn apply_shape_template(
    block: &Block,
    state: BlockStateId,
    geometry_properties: usize,
    update: impl FnOnce(&Block, BlockStateId) -> BlockStateId,
) -> BlockStateId {
    let Some(template) = content::state(state.as_u32())
        .filter(|entry| entry.properties.len() > geometry_properties)
        .map(|entry| entry.physical_state)
    else {
        return update(block, state);
    };
    let shaped = update(template.to_block(), template);
    shaped
        .to_block()
        .property_values(shaped)
        .fold(state, |current, property| {
            block.with_property(current, property).unwrap_or(current)
        })
}

struct RuntimeBlockCallbacks {
    falling_landing: Option<abi::FallingLandingFn>,
    stateless_falling: Option<StatelessFalling>,
    native_rail_pass: Option<abi::NativeRailPassFn>,
    placement: Option<abi::ContentPlacement>,
    native_placement: Option<NativePlacement>,
    sign_wall: Option<Box<str>>,
    sign_text_colors: [Option<DyeColor>; 2],
    random_tick: Option<abi::ContentRandomTick>,
    active_entity_tick_end: Option<abi::ContentActiveEntityTickEnd>,
    scheduled_tick: Option<ScheduledBlockCallbacks>,
    comparator_output: Option<abi::ContentComparatorOutput>,
    tooltip: Option<moddedmc_api::block_tooltips::Read>,
    item_input: Option<abi::ItemInputFn>,
    hopper_transfer: Option<abi::HopperTransferFn>,
    hopper_entity_output: Option<abi::HopperEntityOutputFn>,
    item_insert_plan: Option<abi::ContainerInsertPlanFn>,
    item_extract_plan: Option<abi::ContainerExtractPlanFn>,
    item_snapshot_view: Option<abi::ContainerSnapshotViewFn>,
    item_snapshot_capacity: Option<abi::ContainerSnapshotCapacityFn>,
    item_output: Option<(u32, abi::ItemOutputFn)>,
    item_output_candidates: Option<abi::ItemOutputCandidatesFn>,
    item_output_view: Option<(abi::ItemOutputPageFn, abi::ItemOutputLimitFn)>,
    item_stack_access: Option<(abi::ContentStackInsertFn, abi::ContentStackExtractFn)>,
    dispense_target: Option<abi::DispenseTargetFn>,
    landing_damage_multiplier: Option<f32>,
    step: Option<abi::BlockStepFn>,
    land: Option<abi::BlockLandFn>,
    landing_bounce: Option<[f64; 2]>,
}

impl RuntimeBlockCallbacks {
    fn is_empty(&self) -> bool {
        self.falling_landing.is_none()
            && self.stateless_falling.is_none()
            && self.native_rail_pass.is_none()
            && self.placement.is_none()
            && self.native_placement.is_none()
            && self.sign_wall.is_none()
            && self.sign_text_colors == [None, None]
            && self.random_tick.is_none()
            && self.active_entity_tick_end.is_none()
            && self.scheduled_tick.is_none()
            && self.comparator_output.is_none()
            && self.tooltip.is_none()
            && self.item_input.is_none()
            && self.hopper_transfer.is_none()
            && self.hopper_entity_output.is_none()
            && self.item_insert_plan.is_none()
            && self.item_extract_plan.is_none()
            && self.item_snapshot_view.is_none()
            && self.item_snapshot_capacity.is_none()
            && self.item_output.is_none()
            && self.item_output_candidates.is_none()
            && self.item_output_view.is_none()
            && self.item_stack_access.is_none()
            && self.dispense_target.is_none()
            && self.landing_damage_multiplier.is_none()
            && self.step.is_none()
            && self.land.is_none()
            && self.landing_bounce.is_none()
    }
}

/// Compact per-block runtime descriptor (24 bytes with `Option<RuntimeBlock>` niche).
/// Rare per-block callbacks live out-of-line in `callbacks` so decorative blocks pay zero callback overhead.
struct RuntimeBlock {
    slab: Option<&'static Block>,
    callbacks: Option<Box<RuntimeBlockCallbacks>>,
    owner_plus_one: std::num::NonZeroU16,
    flags: u16,
}

impl RuntimeBlock {
    const FLAG_STAIRS: u16 = 1 << 0;
    const FLAG_WALL: u16 = 1 << 1;
    const FLAG_PANE: u16 = 1 << 2;
    const FLAG_LADDER: u16 = 1 << 3;
    const FLAG_SCAFFOLDING: u16 = 1 << 4;
    const FLAG_TRAPDOOR: u16 = 1 << 5;
    const FLAG_REGISTERED_DOOR: u16 = 1 << 6;
    const FLAG_FALLING: u16 = 1 << 7;
    const FLAG_WEATHERING: u16 = 1 << 8;
    const FLAG_ALLOWS_SNEAK_USE: u16 = 1 << 9;
    const FLAG_SKIP_TICK_EVENTS: u16 = 1 << 10;

    fn from_registration(owner: usize, block: &mut Registration) -> Self {
        let mut flags = 0u16;
        if crate::content_stairs::has_stair_shape(&block.states) {
            flags |= Self::FLAG_STAIRS;
        }
        if content_walls::has_wall_shape(&block.states) {
            flags |= Self::FLAG_WALL;
        }
        if content_panes::has_pane_shape(&block.states) {
            flags |= Self::FLAG_PANE;
        }
        if crate::content_ladders::has_ladder_shape(&block.states) {
            flags |= Self::FLAG_LADDER;
        }
        if crate::content_scaffolding::has_scaffolding_shape(&block.states) {
            flags |= Self::FLAG_SCAFFOLDING;
        }
        if crate::content_trapdoors::has_trapdoor_shape(&block.states) {
            flags |= Self::FLAG_TRAPDOOR;
        }
        if content_doors::has_door_shape(&block.states) {
            flags |= Self::FLAG_REGISTERED_DOOR;
        }
        if block.falling {
            flags |= Self::FLAG_FALLING;
        }
        if matches!(block.copper_stage, Some(0..=2)) {
            flags |= Self::FLAG_WEATHERING;
        }
        if block.allows_sneak_use {
            flags |= Self::FLAG_ALLOWS_SNEAK_USE;
        }
        if block.skip_tick_events {
            flags |= Self::FLAG_SKIP_TICK_EVENTS;
        }
        let raw_callbacks = RuntimeBlockCallbacks {
            falling_landing: block.falling_landing,
            stateless_falling: block.stateless_falling,
            native_rail_pass: block.native_rail_pass,
            placement: block.placement,
            native_placement: block.native_placement,
            sign_wall: block.sign_wall.take().map(String::into_boxed_str),
            sign_text_colors: block.sign_text_colors,
            random_tick: block.random_tick,
            active_entity_tick_end: block.active_entity_tick_end,
            scheduled_tick: block.scheduled_tick,
            comparator_output: block.comparator_output,
            tooltip: block.tooltip,
            item_input: block.item_input,
            hopper_transfer: block.hopper_transfer,
            hopper_entity_output: block.hopper_entity_output,
            item_insert_plan: block.item_insert_plan,
            item_extract_plan: block.item_extract_plan,
            item_snapshot_view: block.item_snapshot_view,
            item_snapshot_capacity: block.item_snapshot_capacity,
            item_output: block.item_output,
            item_output_candidates: block.item_output_candidates,
            item_output_view: block.item_output_view,
            item_stack_access: block.item_stack_access,
            dispense_target: block.dispense_target,
            landing_damage_multiplier: block.landing_damage_multiplier,
            step: block.step,
            land: block.land,
            landing_bounce: block.landing_bounce,
        };
        let callbacks = (!raw_callbacks.is_empty()).then(|| Box::new(raw_callbacks));
        let owner_u16 = u16::try_from(owner.saturating_add(1)).unwrap_or(u16::MAX);
        let owner_plus_one =
            std::num::NonZeroU16::new(owner_u16).unwrap_or(std::num::NonZeroU16::MIN);
        Self {
            slab: crate::content_slab::template(&block.states),
            callbacks,
            owner_plus_one,
            flags,
        }
    }

    #[inline]
    fn owner(&self) -> usize {
        usize::from(self.owner_plus_one.get() - 1)
    }

    #[inline]
    const fn stairs(&self) -> bool {
        (self.flags & Self::FLAG_STAIRS) != 0
    }

    #[inline]
    const fn wall(&self) -> bool {
        (self.flags & Self::FLAG_WALL) != 0
    }

    #[inline]
    const fn pane(&self) -> bool {
        (self.flags & Self::FLAG_PANE) != 0
    }

    #[inline]
    const fn ladder(&self) -> bool {
        (self.flags & Self::FLAG_LADDER) != 0
    }

    #[inline]
    const fn scaffolding(&self) -> bool {
        (self.flags & Self::FLAG_SCAFFOLDING) != 0
    }

    #[inline]
    const fn trapdoor(&self) -> bool {
        (self.flags & Self::FLAG_TRAPDOOR) != 0
    }

    #[inline]
    const fn registered_door(&self) -> bool {
        (self.flags & Self::FLAG_REGISTERED_DOOR) != 0
    }

    #[inline]
    const fn falling(&self) -> bool {
        (self.flags & Self::FLAG_FALLING) != 0
    }

    #[inline]
    const fn weathering(&self) -> bool {
        (self.flags & Self::FLAG_WEATHERING) != 0
    }

    #[inline]
    const fn allows_sneak_use(&self) -> bool {
        (self.flags & Self::FLAG_ALLOWS_SNEAK_USE) != 0
    }

    const fn skip_tick_events(&self) -> bool {
        (self.flags & Self::FLAG_SKIP_TICK_EVENTS) != 0
    }

    #[inline]
    fn callbacks(&self) -> Option<&RuntimeBlockCallbacks> {
        self.callbacks.as_deref()
    }
}

/// Direct-indexed table for custom `BlockId`s with a sparse `HashMap` fallback.
#[derive(Default)]
struct RuntimeBlockTable {
    base: u16,
    slots: Box<[Option<RuntimeBlock>]>,
    fallback: HashMap<u16, RuntimeBlock>,
    len: usize,
}

impl RuntimeBlockTable {
    fn from_entries(entries: Vec<(u16, RuntimeBlock)>) -> Self {
        let len = entries.len();
        if len == 0 {
            return Self::default();
        }
        let mut min_id = u16::MAX;
        let mut max_id = 0u16;
        for &(id, _) in &entries {
            min_id = min_id.min(id);
            max_id = max_id.max(id);
        }
        let span = usize::from(max_id - min_id) + 1;
        if span <= len.saturating_mul(2).saturating_add(64) {
            let mut slots: Vec<Option<RuntimeBlock>> = (0..span).map(|_| None).collect();
            for (id, block) in entries {
                slots[usize::from(id - min_id)] = Some(block);
            }
            Self {
                base: min_id,
                slots: slots.into_boxed_slice(),
                fallback: HashMap::new(),
                len,
            }
        } else {
            let fallback: HashMap<u16, RuntimeBlock> = entries.into_iter().collect();
            Self {
                base: 0,
                slots: Box::new([]),
                fallback,
                len,
            }
        }
    }

    #[inline]
    fn get(&self, id: u16) -> Option<&RuntimeBlock> {
        if let Some(index) = id.checked_sub(self.base).map(usize::from)
            && let Some(slot) = self.slots.get(index)
        {
            return slot.as_ref();
        }
        self.fallback.get(&id)
    }

    #[inline]
    const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Direct-indexed table mapping custom `Item` IDs to their owning mod index,
/// with a sparse `HashMap` fallback for non-dense IDs or large owner indices.
#[derive(Default)]
struct ItemOwnerTable {
    base: u16,
    slots: Box<[u16]>,
    fallback: HashMap<u16, usize>,
}

impl ItemOwnerTable {
    fn from_entries(entries: Vec<(u16, usize)>) -> Self {
        let len = entries.len();
        if len == 0 {
            return Self::default();
        }
        let mut min_id = u16::MAX;
        let mut max_id = 0u16;
        for &(id, _) in &entries {
            min_id = min_id.min(id);
            max_id = max_id.max(id);
        }
        let span = usize::from(max_id - min_id) + 1;
        if span <= len.saturating_mul(2).saturating_add(64) {
            let mut slots = vec![0u16; span].into_boxed_slice();
            let mut fallback = HashMap::new();
            for (id, owner) in entries {
                if let Some(plus_one) = owner.checked_add(1).and_then(|v| u16::try_from(v).ok()) {
                    slots[usize::from(id - min_id)] = plus_one;
                } else {
                    fallback.insert(id, owner);
                }
            }
            Self {
                base: min_id,
                slots,
                fallback,
            }
        } else {
            Self {
                base: 0,
                slots: Box::new([]),
                fallback: entries.into_iter().collect(),
            }
        }
    }

    #[inline]
    fn get(&self, id: u16) -> Option<usize> {
        if let Some(index) = id.checked_sub(self.base).map(usize::from)
            && let Some(&slot) = self.slots.get(index)
            && slot != 0
        {
            return Some(usize::from(slot - 1));
        }
        self.fallback.get(&id).copied()
    }
}

#[derive(Clone, Copy)]
struct NativePlacement {
    upper: Option<abi::SelectUpperPlacementFn>,
    select: abi::SelectPlacementFn,
    replace: abi::CanReplaceFn,
    schedule_water: bool,
}

#[derive(Default)]
struct ObservableStates {
    min_state: u32,
    words: Vec<u64>,
}

impl ObservableStates {
    fn from_states(states: impl IntoIterator<Item = u32>) -> Self {
        let ids: Vec<u32> = states.into_iter().collect();
        if ids.is_empty() {
            return Self::default();
        }
        let min_state = ids.iter().copied().min().unwrap_or(0);
        let max_state = ids.iter().copied().max().unwrap_or(min_state);
        let len = (max_state - min_state) as usize + 1;
        let mut words = vec![0u64; len.div_ceil(64)];
        for id in ids {
            let offset = (id - min_state) as usize;
            words[offset >> 6] |= 1u64 << (offset & 63);
        }
        Self { min_state, words }
    }

    #[inline]
    const fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    #[inline]
    fn contains(&self, state: BlockStateId) -> bool {
        self.contains_id(state.as_u32())
    }

    #[inline]
    fn contains_id(&self, id: u32) -> bool {
        let Some(offset) = id.checked_sub(self.min_state) else {
            return false;
        };
        let word = (offset as usize) >> 6;
        self.words
            .get(word)
            .is_some_and(|bits| (bits >> (offset & 63)) & 1 != 0)
    }
}

#[cfg_attr(test, derive(Default))]
struct Runtime {
    blocks: RuntimeBlockTable,
    observable_states: ObservableStates,
    active_entity_tick_types: HashSet<String>,
    collision_callbacks: HashMap<u32, abi::ContentCollisionShape>,
    landings: HashMap<u32, LandingScales>,
    player_break_outputs: BTreeMap<usize, abi::PlayerBreakOutputFn>,
    non_player_break_outputs: BTreeMap<usize, abi::NonPlayerBreakOutputFn>,
    protected_breaks: BTreeMap<usize, ProtectedBreakHook>,
    piston_block_entity_policies: Vec<abi::PistonBlockEntityPolicyFn>,
    piston_connection_policies: Vec<abi::PistonConnectionPolicyFn>,
    overlays: Arc<content_pack::OverlayTable>,
    ticks: BTreeMap<usize, abi::ContentTick>,
    external_nbt_ticks: BTreeSet<usize>,
    replaced: BTreeMap<usize, abi::ContentReplaced>,
    native_block_loot: BTreeMap<usize, abi::NativeBlockLoot>,
    content_block_loot: BTreeMap<usize, abi::ContentBlockLootFn>,
    neighbor_shapes: BTreeMap<usize, abi::ContentNeighborShape>,
    survival: BTreeMap<usize, abi::ContentCanSurvive>,
    clone_items: BTreeMap<usize, abi::ContentCloneItem>,
    entity_inside: BTreeMap<usize, abi::EntityInside>,
    use_on_block: BTreeMap<usize, abi::UseOnBlockFn>,
    pre_use_on_block: BTreeMap<usize, abi::UseOnBlockFn>,
    item_use: BTreeMap<usize, ItemUseCallback>,
    vanilla_use_on_block: BTreeMap<usize, abi::UseOnBlockFn>,
    bonemeal: BTreeMap<usize, abi::BonemealFn>,
    use_item: BTreeMap<usize, abi::UseItemFn>,
    use_living: BTreeMap<usize, abi::UseMobFn>,
    pre_use_living: BTreeMap<usize, abi::UseMobFn>,
    native_mob_ticks: BTreeMap<u16, Vec<(usize, abi::NativeMobTickFn)>>,
    player_placed: BTreeMap<usize, abi::PlayerPlacedFn>,
    block_item_placed: BTreeMap<usize, abi::BlockItemPlacedFn>,
    player_block_placements: BTreeMap<usize, abi::PlayerBlockPlacedObserver>,
    player_block_mining: BTreeMap<usize, abi::PlayerBlockMinedObserver>,
    player_block_permission: BTreeMap<usize, abi::PlayerBlockPermissionFn>,
    melee_damage: BTreeMap<usize, abi::MeleeDamageFn>,
    use_block: BTreeMap<usize, abi::UseBlockFn>,
    conversion: BTreeMap<usize, ConversionHook>,
    player_will_destroy: BTreeMap<usize, abi::PlayerWillDestroyFn>,
    player_destroyed: BTreeMap<usize, abi::PlayerWillDestroyFn>,
    redstone: BTreeMap<usize, (abi::RedstoneSignalFn, abi::RedstoneConnectsFn)>,
    /// Owning mod of each content item, block items included.
    item_owners: ItemOwnerTable,
    dispenser_actions: HashMap<u16, DispenserAction>,
    item_ticks: HashMap<u16, crate::stacks::ItemTick>,
    fixed_potion_finish: HashSet<u16>,
    carried_item_ticks: HashMap<u16, abi::CarriedItemTickFn>,
    nested_wearers: HashMap<u16, NestedWearerHooks>,
    fluid_reactions: ResidentFluidReactions,
}

#[derive(Clone, Copy)]
struct ConversionHook {
    callback: abi::ContainerConversionFn,
    ignore_world_border: bool,
}

/// Callbacks one mod stages during registration.
#[derive(Clone, Copy, Default)]
pub struct Hooks {
    pub tick: Option<abi::ContentTick>,
    pub projectile_resume: Option<abi::ProjectileResumeFn>,
    pub external_nbt_tick: bool,
    pub protected_break: Option<ProtectedBreakHook>,
    piston_block_entity_policy: Option<abi::PistonBlockEntityPolicyFn>,
    piston_connection_policy: Option<abi::PistonConnectionPolicyFn>,
    pub player_break_output: Option<abi::PlayerBreakOutputFn>,
    pub non_player_break_output: Option<abi::NonPlayerBreakOutputFn>,
    pub replaced: Option<abi::ContentReplaced>,
    pub native_block_loot: Option<abi::NativeBlockLoot>,
    pub content_block_loot: Option<abi::ContentBlockLootFn>,
    pub neighbor_shape: Option<abi::ContentNeighborShape>,
    pub survival: Option<abi::ContentCanSurvive>,
    pub clone_item: Option<abi::ContentCloneItem>,
    pub entity_inside: Option<abi::EntityInside>,
    pub use_on_block: Option<abi::UseOnBlockFn>,
    pub pre_use_on_block: Option<abi::UseOnBlockFn>,
    pub item_use: Option<ItemUseCallback>,
    pub vanilla_use_on_block: Option<abi::UseOnBlockFn>,
    pub bonemeal: Option<abi::BonemealFn>,
    pub use_item: Option<abi::UseItemFn>,
    pub use_living: Option<abi::UseMobFn>,
    pub pre_use_living: Option<abi::UseMobFn>,
    pub native_mob_tick: Option<(u16, abi::NativeMobTickFn)>,
    pub player_placed: Option<abi::PlayerPlacedFn>,
    pub block_item_placed: Option<abi::BlockItemPlacedFn>,
    pub player_block_placements: Option<abi::PlayerBlockPlacedObserver>,
    pub player_block_mining: Option<abi::PlayerBlockMinedObserver>,
    pub player_block_permission: Option<abi::PlayerBlockPermissionFn>,
    pub melee_damage: Option<abi::MeleeDamageFn>,
    pub use_block: Option<abi::UseBlockFn>,
    conversion: Option<ConversionHook>,
    pub player_will_destroy: Option<abi::PlayerWillDestroyFn>,
    pub player_destroyed: Option<abi::PlayerWillDestroyFn>,
    pub redstone: Option<(abi::RedstoneSignalFn, abi::RedstoneConnectsFn)>,
}

#[derive(Default)]
struct Pending {
    blocks: Vec<(usize, Registration)>,
    block_ids: BTreeSet<String>,
    player_break_outputs: BTreeMap<usize, abi::PlayerBreakOutputFn>,
    non_player_break_outputs: BTreeMap<usize, abi::NonPlayerBreakOutputFn>,
    protected_breaks: BTreeMap<usize, ProtectedBreakHook>,
    piston_block_entity_policies: Vec<abi::PistonBlockEntityPolicyFn>,
    piston_connection_policies: Vec<abi::PistonConnectionPolicyFn>,
    items: Vec<(usize, ItemRegistration)>,
    item_ids: BTreeSet<String>,
    ticks: BTreeMap<usize, abi::ContentTick>,
    external_nbt_ticks: BTreeSet<usize>,
    replaced: BTreeMap<usize, abi::ContentReplaced>,
    native_block_loot: BTreeMap<usize, abi::NativeBlockLoot>,
    content_block_loot: BTreeMap<usize, abi::ContentBlockLootFn>,
    neighbor_shapes: BTreeMap<usize, abi::ContentNeighborShape>,
    survival: BTreeMap<usize, abi::ContentCanSurvive>,
    clone_items: BTreeMap<usize, abi::ContentCloneItem>,
    entity_inside: BTreeMap<usize, abi::EntityInside>,
    use_on_block: BTreeMap<usize, abi::UseOnBlockFn>,
    pre_use_on_block: BTreeMap<usize, abi::UseOnBlockFn>,
    item_use: BTreeMap<usize, ItemUseCallback>,
    vanilla_use_on_block: BTreeMap<usize, abi::UseOnBlockFn>,
    bonemeal: BTreeMap<usize, abi::BonemealFn>,
    use_item: BTreeMap<usize, abi::UseItemFn>,
    use_living: BTreeMap<usize, abi::UseMobFn>,
    pre_use_living: BTreeMap<usize, abi::UseMobFn>,
    native_mob_ticks: BTreeMap<u16, Vec<(usize, abi::NativeMobTickFn)>>,
    player_placed: BTreeMap<usize, abi::PlayerPlacedFn>,
    block_item_placed: BTreeMap<usize, abi::BlockItemPlacedFn>,
    player_block_placements: BTreeMap<usize, abi::PlayerBlockPlacedObserver>,
    player_block_mining: BTreeMap<usize, abi::PlayerBlockMinedObserver>,
    player_block_permission: BTreeMap<usize, abi::PlayerBlockPermissionFn>,
    melee_damage: BTreeMap<usize, abi::MeleeDamageFn>,
    use_block: BTreeMap<usize, abi::UseBlockFn>,
    conversion: BTreeMap<usize, ConversionHook>,
    player_will_destroy: BTreeMap<usize, abi::PlayerWillDestroyFn>,
    player_destroyed: BTreeMap<usize, abi::PlayerWillDestroyFn>,
    redstone: BTreeMap<usize, (abi::RedstoneSignalFn, abi::RedstoneConnectsFn)>,
}

impl Pending {
    fn extend_definitions(
        &mut self,
        owner: usize,
        definitions: Vec<Registration>,
        items: Vec<ItemRegistration>,
    ) {
        self.block_ids
            .extend(definitions.iter().map(|def| def.id.clone()));
        self.item_ids
            .extend(items.iter().map(|item| item.id.clone()));
        self.blocks
            .extend(definitions.into_iter().map(|def| (owner, def)));
        self.items
            .extend(items.into_iter().map(|item| (owner, item)));
    }
}
static PENDING: Mutex<Pending> = Mutex::new(Pending {
    blocks: Vec::new(),
    block_ids: BTreeSet::new(),
    player_break_outputs: BTreeMap::new(),
    non_player_break_outputs: BTreeMap::new(),
    protected_breaks: BTreeMap::new(),
    piston_block_entity_policies: Vec::new(),
    piston_connection_policies: Vec::new(),
    items: Vec::new(),
    item_ids: BTreeSet::new(),
    ticks: BTreeMap::new(),
    external_nbt_ticks: BTreeSet::new(),
    replaced: BTreeMap::new(),
    native_block_loot: BTreeMap::new(),
    content_block_loot: BTreeMap::new(),
    neighbor_shapes: BTreeMap::new(),
    survival: BTreeMap::new(),
    clone_items: BTreeMap::new(),
    entity_inside: BTreeMap::new(),
    use_on_block: BTreeMap::new(),
    pre_use_on_block: BTreeMap::new(),
    item_use: BTreeMap::new(),
    vanilla_use_on_block: BTreeMap::new(),
    bonemeal: BTreeMap::new(),
    use_item: BTreeMap::new(),
    use_living: BTreeMap::new(),
    pre_use_living: BTreeMap::new(),
    native_mob_ticks: BTreeMap::new(),
    player_placed: BTreeMap::new(),
    block_item_placed: BTreeMap::new(),
    player_block_placements: BTreeMap::new(),
    player_block_mining: BTreeMap::new(),
    player_block_permission: BTreeMap::new(),
    melee_damage: BTreeMap::new(),
    use_block: BTreeMap::new(),
    conversion: BTreeMap::new(),
    player_will_destroy: BTreeMap::new(),
    player_destroyed: BTreeMap::new(),
    redstone: BTreeMap::new(),
});
static RUNTIME: OnceLock<Runtime> = OnceLock::new();

pub fn staged_item(reg: &crate::Staging<'_>, id: &str) -> bool {
    reg.content_index.contains_key(id) || reg.content_item_index.contains_key(id)
}

pub fn known_item(reg: &crate::Staging<'_>, id: &str) -> bool {
    if Item::from_registry_key(id).is_some_and(|item| item != &Item::AIR) || staged_item(reg, id) {
        return true;
    }
    let pending = lock(&PENDING);
    pending.block_ids.contains(id) || pending.item_ids.contains(id)
}

fn staging_block_mut<'a>(
    staging: &'a mut crate::Staging<'_>,
    id: &str,
) -> Option<&'a mut Registration> {
    let &index = staging.content_index.get(id)?;
    staging.content.get_mut(index)
}

/// Register this module's own straight rail and retain its observe-only passage callback.
pub unsafe extern "C" fn register_straight_rail(
    reg: Reg,
    block: Str,
    callback: abi::NativeRailPassFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: native registration arguments remain borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), block.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.native_rail_pass.is_some() {
        return code::DUPLICATE_ID;
    }
    if block.entity.is_empty()
        || block.states.is_empty()
        || block.states.iter().any(|state| {
            !matches!(
                state.properties.get("shape").map(String::as_str),
                Some("east_west" | "north_south")
            )
        })
    {
        return code::INVALID_DEFINITION;
    }
    block.native_rail_pass = Some(callback);
    code::OK
}

fn staging_item_mut<'a>(
    staging: &'a mut crate::Staging<'_>,
    id: &str,
) -> Option<&'a mut ItemRegistration> {
    let &index = staging.content_item_index.get(id)?;
    staging.content_items.get_mut(index)
}
static HAS_PENDING_WORK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HAS_OVERLAY_WORK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WORLDS: LazyLock<Mutex<HashMap<Uuid, WorldState>>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct WorldState {
    // External edits carry the incarnation that was committed; ordinary events
    // retain their existing ordering and have no incarnation guard.
    events: Vec<(usize, ContentEvent, Option<u64>)>,
    blocks: HashMap<Vector2<i32>, HashMap<ChunkBlockPos, BlockStateId>>,
    active_tick_blocks: HashMap<Vector2<i32>, HashSet<BlockPos>>,
    overlay_blocks: Arc<HashMap<BlockPos, BlockStateId>>,
    displays: HashMap<BlockPos, Overlay>,
    static_offsets: Arc<HashMap<BlockPos, f32>>,
    rotation: Arc<HashMap<BlockPos, (u8, f32)>>,
    animations: Arc<HashMap<BlockPos, String>>,
    overlays_dirty: bool,
    door_motions: HashMap<BlockPos, content_doors::Motion>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ChunkBlockPos {
    x: u8,
    z: u8,
    y: i32,
}

impl ChunkBlockPos {
    const fn from_world(pos: BlockPos) -> Self {
        let relative = pos.chunk_relative_position();
        Self {
            x: relative.x as u8,
            z: relative.z as u8,
            y: relative.y,
        }
    }

    fn in_chunk(self, chunk: Vector2<i32>) -> BlockPos {
        BlockPos(Vector3::new(
            chunk.x * 16 + i32::from(self.x),
            self.y,
            chunk.y * 16 + i32::from(self.z),
        ))
    }
}

impl WorldState {
    fn block(
        blocks: &HashMap<Vector2<i32>, HashMap<ChunkBlockPos, BlockStateId>>,
        pos: BlockPos,
    ) -> Option<BlockStateId> {
        blocks
            .get(&pos.chunk_position())?
            .get(&ChunkBlockPos::from_world(pos))
            .copied()
    }

    fn clear_static_offset(&mut self, pos: BlockPos) {
        if self.static_offsets.contains_key(&pos) {
            Arc::make_mut(&mut self.static_offsets).remove(&pos);
            self.overlays_dirty = true;
        }
    }

    fn set_static_offset(&mut self, pos: BlockPos, expected: u32, offset: f32) -> bool {
        if Self::block(&self.blocks, pos).is_none_or(|state| state.as_u32() != expected) {
            return false;
        }
        if offset == 0.0 {
            self.clear_static_offset(pos);
        } else if self.static_offsets.get(&pos) != Some(&offset) {
            Arc::make_mut(&mut self.static_offsets).insert(pos, offset);
            self.overlays_dirty = true;
        }
        true
    }

    fn clear_animation(&mut self, pos: BlockPos) {
        if self.animations.contains_key(&pos) {
            Arc::make_mut(&mut self.animations).remove(&pos);
            self.overlays_dirty = true;
        }
    }

    fn set_animation(&mut self, pos: BlockPos, clip: &str) {
        if self.animations.get(&pos).is_none_or(|old| old != clip) {
            Arc::make_mut(&mut self.animations).insert(pos, clip.to_owned());
            self.overlays_dirty = true;
        }
    }

    fn clear_rotation(&mut self, pos: BlockPos) {
        if self.rotation.contains_key(&pos) {
            Arc::make_mut(&mut self.rotation).remove(&pos);
        }
    }

    fn set_rotation(&mut self, pos: BlockPos, axis: u8, rpm: f32) {
        if self.rotation.get(&pos).is_none_or(|&(old_axis, old_rpm)| {
            old_axis != axis || old_rpm.to_bits() != rpm.to_bits()
        }) {
            Arc::make_mut(&mut self.rotation).insert(pos, (axis, rpm));
        }
    }

    fn track_block(
        &mut self,
        pos: BlockPos,
        state: BlockStateId,
        has_overlay: bool,
        active_tick: bool,
    ) {
        let chunk = pos.chunk_position();
        self.blocks
            .entry(chunk)
            .or_default()
            .insert(ChunkBlockPos::from_world(pos), state);
        if active_tick {
            self.active_tick_blocks
                .entry(chunk)
                .or_default()
                .insert(pos);
        } else if let Entry::Occupied(mut entry) = self.active_tick_blocks.entry(chunk) {
            entry.get_mut().remove(&pos);
            if entry.get().is_empty() {
                entry.remove();
            }
        }
        if has_overlay {
            if self.overlay_blocks.get(&pos) != Some(&state) {
                Arc::make_mut(&mut self.overlay_blocks).insert(pos, state);
                self.overlays_dirty = true;
                HAS_OVERLAY_WORK.store(true, std::sync::atomic::Ordering::Release);
            }
        } else if self.overlay_blocks.contains_key(&pos) {
            Arc::make_mut(&mut self.overlay_blocks).remove(&pos);
            self.overlays_dirty = true;
        }
    }

    fn remove_block(&mut self, pos: BlockPos) -> Option<BlockStateId> {
        let chunk_pos = pos.chunk_position();
        if let Entry::Occupied(mut entry) = self.active_tick_blocks.entry(chunk_pos) {
            entry.get_mut().remove(&pos);
            if entry.get().is_empty() {
                entry.remove();
            }
        }
        let Entry::Occupied(mut chunk) = self.blocks.entry(chunk_pos) else {
            return None;
        };
        let previous = chunk.get_mut().remove(&ChunkBlockPos::from_world(pos));
        if chunk.get().is_empty() {
            chunk.remove();
        }
        if self.overlay_blocks.contains_key(&pos) {
            Arc::make_mut(&mut self.overlay_blocks).remove(&pos);
            self.overlays_dirty = true;
        }
        previous
    }

    fn unload_block(&mut self, pos: BlockPos, previous: BlockStateId) {
        if self.overlay_blocks.contains_key(&pos) {
            Arc::make_mut(&mut self.overlay_blocks).remove(&pos);
            self.overlays_dirty = true;
        }
        self.clear_static_offset(pos);
        self.clear_rotation(pos);
        self.clear_animation(pos);
        self.door_motions.remove(&pos);
        if wants_tick_events(previous)
            && let Some(owner) = owner(previous)
        {
            HAS_PENDING_WORK.store(true, std::sync::atomic::Ordering::Release);
            self.events.push((
                owner,
                event(pos, previous, BlockStateId::AIR, abi::UNLOADED),
                None,
            ));
        }
    }

    fn unload_chunk(&mut self, chunk: Vector2<i32>) {
        self.active_tick_blocks.remove(&chunk);
        if let Some(blocks) = self.blocks.remove(&chunk) {
            for (pos, previous) in blocks {
                self.unload_block(pos.in_chunk(chunk), previous);
            }
        }
    }
}

struct Overlay {
    entity: Arc<ItemDisplayEntity>,
    body: Option<Arc<ItemDisplayEntity>>,
    phase: f32,
    state: BlockStateId,
    moving: bool,
    last_interval: i32,
    clip: String,
    static_offset: f32,
}

pub const fn block_pos(pos: Pos) -> BlockPos {
    BlockPos(Vector3::new(pos.x, pos.y, pos.z))
}

pub const fn abi_pos(pos: BlockPos) -> Pos {
    Pos {
        x: pos.0.x,
        y: pos.0.y,
        z: pos.0.z,
    }
}

fn properties(text: &str) -> Option<BTreeMap<String, String>> {
    let mut result = BTreeMap::new();
    if !text.is_empty() {
        for pair in text.split(',') {
            let (key, value) = pair.split_once('=')?;
            if key.is_empty()
                || value.is_empty()
                || result.insert(key.to_owned(), value.to_owned()).is_some()
            {
                return None;
            }
        }
    }
    Some(result)
}

pub fn selector(text: &str) -> Option<(&str, BTreeMap<String, String>)> {
    match text.split_once('[') {
        Some((name, props)) => Some((name, properties(props.strip_suffix(']')?)?)),
        None => Some((text, BTreeMap::new())),
    }
}

fn physical(selector_text: &str) -> Option<&'static BlockState> {
    let (name, props) = selector(selector_text)?;
    let block = Block::from_name(name.strip_prefix("minecraft:").unwrap_or(name))?;
    if block.id.as_u16() >= pumpkin_data::BlockId::COUNT {
        return None;
    }
    if props.is_empty() {
        return Some(block.default_state);
    }
    let props = props
        .iter()
        .map(|(key, value)| Property::from_str_pair(key, value))
        .collect::<Option<Vec<_>>>()?;
    Some(block.from_properties(&props).to_state_id(block).to_state())
}

unsafe fn read_shape(
    state: &abi::StateDefinition,
) -> Option<Vec<pumpkin_util::math::boundingbox::BoundingBox>> {
    if state.shape_count > 32
        || (state.shape_count > 0 && state.shape.is_null())
        || (state.orientation.iter().map(|n| n * n).sum::<f32>() - 1.0).abs() > 1e-3
        || state.orientation.iter().any(|n| !n.is_finite())
    {
        return None;
    }
    let mut shape = Vec::with_capacity(state.shape_count);
    if state.shape_count > 0 {
        // SAFETY: the definition owns the shape array for the registration call.
        for bounds in unsafe { std::slice::from_raw_parts(state.shape, state.shape_count) } {
            if (0..3).any(|axis| {
                bounds.min[axis] >= bounds.max[axis]
                    || bounds.min[axis] < -16
                    || bounds.max[axis] > 32
            }) {
                return None;
            }
            let [x1, y1, z1] = bounds.min.map(|n| f64::from(n) / 16.0);
            let [x2, y2, z2] = bounds.max.map(|n| f64::from(n) / 16.0);
            shape.push(pumpkin_util::math::boundingbox::BoundingBox::new(
                Vector3::new(x1, y1, z1),
                Vector3::new(x2, y2, z2),
            ));
        }
    }
    Some(shape)
}

/// Per-mod lookups for `add_block`: mods repeat the same few selectors and property sets
/// across thousands of states.
#[derive(Default)]
pub struct StateCache {
    physical: HashMap<String, &'static BlockState>,
    properties: HashMap<String, Arc<BTreeMap<String, String>>>,
    /// One shared map per distinct property set, so equal sets are the same pointer.
    distinct_properties: HashSet<Arc<BTreeMap<String, String>>>,
}

/// Whether this registrar introduced an actual stack, not an itemless block alias.
pub fn staged_owns_item(staging: &crate::Staging<'_>, id: &str) -> bool {
    staging.content_item_index.contains_key(id)
        || staging
            .content_index
            .get(id)
            .and_then(|&index| staging.content.get(index))
            .is_some_and(|entry| entry.item_alias.is_none())
}

fn block_id_exists(staging: &crate::Staging<'_>, id: &str) -> bool {
    let pending = lock(&PENDING);
    staging.blocks.iter().any(|b| b.id == id)
        || staging.registry.block(id).is_some()
        || staging.content_index.contains_key(id)
        || staging.content_item_index.contains_key(id)
        || pending.block_ids.contains(id)
        || pending.item_ids.contains(id)
}

const MAX_NATIVE_SHAPE_BOXES: usize = 32;

fn fractional_shape(
    boxes: &[abi::CollisionBox],
) -> Option<Vec<pumpkin_util::math::boundingbox::BoundingBox>> {
    if boxes.len() > MAX_NATIVE_SHAPE_BOXES {
        return None;
    }
    boxes
        .iter()
        .map(|bounds| {
            if (0..3).any(|axis| {
                let min = bounds.min[axis];
                let max = bounds.max[axis];
                !min.is_finite() || !max.is_finite() || min >= max || min < -1.0 || max > 2.0
            }) {
                return None;
            }
            let [x1, y1, z1] = bounds.min;
            let [x2, y2, z2] = bounds.max;
            Some(pumpkin_util::math::boundingbox::BoundingBox::new(
                Vector3::new(x1, y1, z1),
                Vector3::new(x2, y2, z2),
            ))
        })
        .collect()
}

unsafe extern "C" fn set_state_shapes(
    reg: Reg,
    id: Str,
    collision: *const abi::CollisionBox,
    collision_count: usize,
    outline: *const abi::CollisionBox,
    outline_count: usize,
    callback: Option<abi::ContentCollisionShape>,
) -> i32 {
    if collision_count > MAX_NATIVE_SHAPE_BOXES
        || outline_count > MAX_NATIVE_SHAPE_BOXES
        || (collision_count != 0 && collision.is_null())
        || (outline_count != 0 && outline.is_null())
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration, selector and nonempty arrays are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let collision = if collision_count == 0 {
        &[]
    } else {
        // SAFETY: the mod passes `collision_count` readable boxes for this call.
        unsafe { std::slice::from_raw_parts(collision, collision_count) }
    };
    let outline = if outline_count == 0 {
        &[]
    } else {
        // SAFETY: the mod passes `outline_count` readable boxes for this call.
        unsafe { std::slice::from_raw_parts(outline, outline_count) }
    };
    let (Some(collision), Some(outline)) = (fractional_shape(collision), fractional_shape(outline))
    else {
        return code::INVALID_DEFINITION;
    };
    let Some(state) = staged_exact_state(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if state.outline_shape.is_some() {
        return code::DUPLICATE_ID;
    }
    if state.visual.glass_render.is_some() {
        return code::INVALID_DEFINITION;
    }
    state.shape = collision;
    state.outline_shape = Some(outline);
    state.collision_callback = callback;
    code::OK
}

unsafe extern "C" fn set_collision_envelope(
    reg: Reg,
    selector: Str,
    envelope: *const abi::CollisionBox,
) -> i32 {
    // SAFETY: the registry, selector and envelope are borrowed for registration.
    let (staging, selector, Some(envelope)) = (
        unsafe { native::staging(reg) },
        unsafe { selector.str() },
        unsafe { envelope.as_ref() },
    ) else {
        return code::INVALID_DEFINITION;
    };
    let Some(state) = staged_exact_state(staging, selector) else {
        return code::INVALID_DEFINITION;
    };
    if state.collision_callback.is_none() {
        return code::INVALID_DEFINITION;
    }
    if state.collision_envelope.is_some() {
        return code::DUPLICATE_ID;
    }
    let Some(envelope) =
        fractional_shape(std::slice::from_ref(envelope)).and_then(|mut bounds| bounds.pop())
    else {
        return code::INVALID_DEFINITION;
    };
    state.collision_envelope = Some(envelope);
    code::OK
}

unsafe extern "C" fn set_client_player_collision(
    reg: Reg,
    selector: Str,
    boxes: *const abi::CollisionBox,
    count: usize,
) -> i32 {
    if count > MAX_NATIVE_SHAPE_BOXES || (count != 0 && boxes.is_null()) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registering mod borrows the selector, registrar and nonempty boxes.
    let (staging, selector) = unsafe { (native::staging(reg), selector.str()) };
    let raw = if count == 0 {
        &[]
    } else {
        // SAFETY: the validated nonempty extent is borrowed only during this call.
        unsafe { std::slice::from_raw_parts(boxes, count) }
    };
    let Some(shape) = fractional_shape(raw) else {
        return code::INVALID_DEFINITION;
    };
    if shape.iter().any(|bounds| {
        bounds.min.x < 0.0
            || bounds.min.y < 0.0
            || bounds.min.z < 0.0
            || bounds.max.x > 1.0
            || bounds.max.y > 1.0
            || bounds.max.z > 1.0
    }) {
        return code::INVALID_DEFINITION;
    }
    let Some(state) = staged_exact_state(staging, selector) else {
        return code::INVALID_DEFINITION;
    };
    if state.collision_callback.is_none()
        || state.visual.glass_render == Some(content_pack::GlassRender::Fluid)
    {
        return code::INVALID_DEFINITION;
    }
    if state.visual.player_collision.is_some() {
        return code::DUPLICATE_ID;
    }
    state.visual.player_collision = Some(
        shape
            .into_iter()
            .map(content_pack::shape_box_bits)
            .collect(),
    );
    code::OK
}

fn entity_collision_shape(
    world: &World,
    position: BlockPos,
    state: BlockStateId,
    entity: &dyn EntityBase,
) -> Option<Vec<pumpkin_util::math::boundingbox::BoundingBox>> {
    let callback = RUNTIME.get()?.collision_callbacks.get(&state.as_u32())?;
    let context = abi::CollisionContext {
        world: ptr::from_ref(world).cast(),
        entity: ptr::from_ref(&entity).cast(),
        position: abi_pos(position),
        state: state.as_u32(),
        feet_y: entity.get_entity().pos.load().y,
        sneaking: entity.get_entity().is_sneaking(),
        is_player: entity.get_player().is_some(),
    };
    let mut out = [abi::CollisionBox::default(); MAX_NATIVE_SHAPE_BOXES];
    // SAFETY: the mod's registered callback receives a live borrowed context and writable buffer.
    let count = unsafe { callback(&raw const context, out.as_mut_ptr(), out.len()) };
    fractional_shape(out.get(..count)?)
}

#[allow(clippy::too_many_lines)]
unsafe extern "C" fn add_block(reg: Reg, def: *const abi::ContentBlockDefinition) -> i32 {
    // SAFETY: the host owns staging and the definition is borrowed by the registration call.
    let (staging, Some(def)) = (unsafe { (native::staging(reg), def.as_ref()) }) else {
        return code::INVALID_DEFINITION;
    };
    if RUNTIME.get().is_some()
        || def.states.is_null()
        || !(1..=MAX_STATES_PER_BLOCK).contains(&def.count)
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the definition and its state array are live for the call.
    let (id, name, entity, item_model, states) = unsafe {
        (
            def.id.str(),
            def.display_name.str(),
            def.entity.str(),
            def.item_model.str(),
            std::slice::from_raw_parts(def.states, def.count),
        )
    };
    if !crate::valid_id(id)
        || (!entity.is_empty()
            && !matches!(
                entity,
                "minecraft:sign"
                    | "minecraft:hanging_sign"
                    | "minecraft:chest"
                    | "minecraft:trapped_chest"
                    | "minecraft:furnace"
            )
            && !crate::valid_id(entity))
        || !content_pack::valid_model(item_model)
    {
        return code::INVALID_DEFINITION;
    }
    if block_id_exists(staging, id) {
        return code::DUPLICATE_ID;
    }
    let mut registered: Vec<RegisteredState> = Vec::with_capacity(states.len());
    for state in states {
        // SAFETY: the shape is borrowed from this registration entry.
        let Some(shape) = (unsafe { read_shape(state) }) else {
            return code::INVALID_DEFINITION;
        };
        // SAFETY: the string bytes belong to the live definition.
        let (props, phys, model, rotating) = unsafe {
            (
                state.properties.str(),
                state.physical.str(),
                state.model.str(),
                state.rotating_model.str(),
            )
        };
        let properties = if let Some(properties) = staging.state_cache.properties.get(props) {
            Arc::clone(properties)
        } else {
            let Some(properties) = properties(props) else {
                return code::INVALID_DEFINITION;
            };
            let distinct = &mut staging.state_cache.distinct_properties;
            let shared = distinct.get(&properties).cloned();
            let properties = shared.unwrap_or_else(|| {
                let properties = Arc::new(properties);
                distinct.insert(Arc::clone(&properties));
                properties
            });
            staging
                .state_cache
                .properties
                .insert(props.to_owned(), Arc::clone(&properties));
            properties
        };
        let physical = if let Some(&state) = staging.state_cache.physical.get(phys) {
            state
        } else {
            let Some(state) = physical(phys) else {
                return code::INVALID_DEFINITION;
            };
            staging.state_cache.physical.insert(phys.to_owned(), state);
            state
        };
        if !content_pack::valid_model(model)
            || !content_pack::valid_model(rotating)
            || (model.is_empty() && rotating.is_empty())
            || ![0, 90, 180, 270].contains(&state.x)
            || ![0, 90, 180, 270].contains(&state.y)
        {
            return code::INVALID_DEFINITION;
        }
        registered.push(RegisteredState {
            map_color: None,
            properties,
            comparator_output: None,
            luminance: None,
            face_support: None,
            connections: None,
            predicates: None,
            water_fill: None,
            retained_source: None,
            physical,
            shape,
            outline_shape: None,
            collision_callback: None,
            landing: None,
            collision_envelope: None,
            visual: content_pack::StateAssets {
                model: model.into(),
                rotating_model: rotating.into(),
                overflow_body: String::new(),
                x: state.x,
                y: state.y,
                orientation: state.orientation,
                bounded: false,
                logical_model: false,
                uvlock: false,
                straight_stair_display: false,
                block_display_carrier: None,
                scaffolding: None,
                trapdoor: false,
                wall: None,
                pane: false,
                multipart: false,
                beacon_color: None,
                glass_render: None,
                player_collision: None,
            },
        });
    }
    let mut seen = HashSet::with_capacity(registered.len());
    if !registered
        .iter()
        .all(|state| seen.insert(Arc::as_ptr(&state.properties)))
    {
        return code::INVALID_DEFINITION;
    }
    let index = staging.content.len();
    staging.content_index.insert(id.into(), index);
    staging.content.push(Registration {
        id: id.into(),
        name: name.into(),
        entity: if entity.is_empty() { id } else { entity }.into(),
        default_entity: entity.is_empty(),
        item_model: item_model.into(),
        item_alias: None,
        potted_plant: false,
        stripped_to: None,
        item_components: None,
        dispense: None,
        item_tick: None,
        carried_item_tick: None,
        nested_wearer: NestedWearerHooks::default(),
        states: registered,
        material: None,
        placement: def.on_place,
        native_placement: None,
        sign_wall: None,
        sign_text_colors: [None; 2],
        falling: false,
        falling_landing: None,
        stateless_falling: None,
        native_rail_pass: None,
        mining_experience: None,
        random_tick: None,
        active_entity_tick_end: None,
        scheduled_tick: None,
        comparator_output: None,
        tooltip: None,
        item_input: None,
        hopper_transfer: None,
        hopper_entity_output: None,
        item_insert_plan: None,
        item_extract_plan: None,
        item_snapshot_view: None,
        item_snapshot_capacity: None,
        item_output: None,
        item_output_candidates: None,
        item_output_view: None,
        item_stack_access: None,
        dispense_target: None,
        physics: None,
        sound_profile: None,
        landing_damage_multiplier: None,
        step: None,
        land: None,
        landing_bounce: None,
        allows_sneak_use: false,
        skip_tick_events: false,
        fire: None,
        copper_stage: None,
        copper_ids: None,
        model_tints: std::collections::BTreeMap::new(),
    });
    code::OK
}

unsafe extern "C" fn add_item_input(reg: Reg, block: Str, receive: abi::ItemInputFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and the id are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), block.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.item_input.is_some() {
        return code::DUPLICATE_ID;
    }
    block.item_input = Some(receive);
    code::OK
}

unsafe extern "C" fn add_item_output(
    reg: Reg,
    block: Str,
    slots: u32,
    take: abi::ItemOutputFn,
) -> i32 {
    if reg.is_null() || RUNTIME.get().is_some() || !(1..=256).contains(&slots) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and the id are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), block.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.item_output.is_some() {
        return code::DUPLICATE_ID;
    }
    block.item_output = Some((slots, take));
    code::OK
}

pub unsafe extern "C" fn add_item_insert_plan(
    reg: Reg,
    block: Str,
    plan: abi::ContainerInsertPlanFn,
) -> i32 {
    if reg.is_null() || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and the id are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), block.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.item_insert_plan.is_some() {
        return code::DUPLICATE_ID;
    }
    if block.item_input.is_none() {
        return code::INVALID_DEFINITION;
    }
    block.item_insert_plan = Some(plan);
    code::OK
}

pub unsafe extern "C" fn add_item_extract_plan(
    reg: Reg,
    block: Str,
    plan: abi::ContainerExtractPlanFn,
) -> i32 {
    if reg.is_null() || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and the id are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), block.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.item_extract_plan.is_some() {
        return code::DUPLICATE_ID;
    }
    if block.item_output.is_none() {
        return code::INVALID_DEFINITION;
    }
    block.item_extract_plan = Some(plan);
    code::OK
}

pub unsafe extern "C" fn add_item_snapshot_view(
    reg: Reg,
    block: Str,
    view: abi::ContainerSnapshotViewFn,
) -> i32 {
    if reg.is_null() || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and the id are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), block.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.item_snapshot_view.is_some() {
        return code::DUPLICATE_ID;
    }
    if block.item_insert_plan.is_none() || block.item_extract_plan.is_none() {
        return code::INVALID_DEFINITION;
    }
    block.item_snapshot_view = Some(view);
    code::OK
}

pub unsafe extern "C" fn add_item_snapshot_capacity(
    reg: Reg,
    block: Str,
    capacity: abi::ContainerSnapshotCapacityFn,
) -> i32 {
    if reg.is_null() || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and id are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), block.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.item_snapshot_capacity.is_some() {
        return code::DUPLICATE_ID;
    }
    if block.item_snapshot_view.is_none() {
        return code::INVALID_DEFINITION;
    }
    block.item_snapshot_capacity = Some(capacity);
    code::OK
}

unsafe extern "C" fn add_item_output_candidates(
    reg: Reg,
    block: Str,
    candidates: abi::ItemOutputCandidatesFn,
) -> i32 {
    if reg.is_null() || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and the id are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), block.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.item_output.is_none() {
        return code::INVALID_DEFINITION;
    }
    if block.item_output_candidates.is_some() {
        return code::DUPLICATE_ID;
    }
    block.item_output_candidates = Some(candidates);
    code::OK
}

unsafe extern "C" fn add_item_output_view(
    reg: Reg,
    block: Str,
    page: abi::ItemOutputPageFn,
    limit: abi::ItemOutputLimitFn,
) -> i32 {
    if reg.is_null() || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and block id are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), block.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.item_output_candidates.is_none() {
        return code::INVALID_DEFINITION;
    }
    if block.item_output_view.is_some() {
        return code::DUPLICATE_ID;
    }
    block.item_output_view = Some((page, limit));
    code::OK
}

unsafe extern "C" fn add_stack_access(
    reg: Reg,
    block: Str,
    insert: abi::ContentStackInsertFn,
    extract: abi::ContentStackExtractFn,
) -> i32 {
    if reg.is_null() || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and block id are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), block.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.item_output_view.is_none() {
        return code::INVALID_DEFINITION;
    }
    if block.item_stack_access.is_some() {
        return code::DUPLICATE_ID;
    }
    block.item_stack_access = Some((insert, extract));
    code::OK
}

unsafe extern "C" fn add_hopper_transfer(
    reg: Reg,
    block: Str,
    callback: abi::HopperTransferFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registry and identifier are borrowed during startup.
    let (staging, block) = unsafe { (native::staging(reg), block.str()) };
    let Some(definition) = staging_block_mut(staging, block) else {
        return code::INVALID_DEFINITION;
    };
    if definition.hopper_transfer.is_some() {
        return code::DUPLICATE_ID;
    }
    definition.hopper_transfer = Some(callback);
    code::OK
}

fn transfer_into_hopper_entity(
    args: &pumpkin_core::block::HopperTransferArgs<'_>,
    cart: &dyn EntityBase,
) -> bool {
    use crate::menu_checkpoint::transfer::block::ContentEntitySettlement;
    use pumpkin_core::world::BlockCellSnapshot;

    let (Some(slot), Some(plan), Some((state, incarnation, snapshot))) = (
        args.output_slot,
        runtime_block(args.state.to_block().id)
            .and_then(|entry| entry.callbacks()?.hopper_entity_output),
        args.world.content_entity_snapshot(&args.position),
    ) else {
        return false;
    };
    if state != args.state || args.item.item_count != 1 {
        return false;
    }
    let Some(item) = args
        .item
        .to_nbt()
        .map(|tag| Nbt::from(tag).write_canonical())
    else {
        return false;
    };
    if item.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    let before = Nbt::from(snapshot.clone()).write_canonical();
    let request = abi::HopperEntityOutput {
        position: abi_pos(args.position),
        state: state.as_u32(),
        incarnation,
        face: args.face.to_index(),
        slot,
        item: Str::new(&item),
        saved: Str::new(&before),
        committed: false,
    };
    let mut returned = native::Returned::default();
    let sink = native::sink(&mut returned);
    // SAFETY: descriptor and sink remain live until the pure planner returns.
    if !unsafe { plan(ptr::from_ref(args.world).cast(), &raw const request, sink) } {
        return false;
    }
    let [(0, bytes)] = returned.as_slice() else {
        return false;
    };
    let Some(Some(replacement)) = crate::block_output::optional_entity(Str::new(bytes)) else {
        return false;
    };
    let source = ContentEntitySettlement {
        position: args.position,
        expected: BlockCellSnapshot {
            state,
            incarnation,
            entity: Some(snapshot),
        },
        replacement,
    };
    let committed = crate::containers::mixed::into_hopper_entity(args, cart, source);
    if committed {
        let notification = abi::HopperEntityOutput {
            committed: true,
            ..request
        };
        let sink = native::sink(&mut returned);
        // SAFETY: all borrows are live; the checkpoint locks have been released.
        let _ = unsafe {
            plan(
                ptr::from_ref(args.world).cast(),
                &raw const notification,
                sink,
            )
        };
    }
    committed
}

unsafe extern "C" fn add_hopper_entity_output(
    reg: Reg,
    block: Str,
    callback: abi::HopperEntityOutputFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registry and identifier are borrowed during startup.
    let (staging, block) = unsafe { (native::staging(reg), block.str()) };
    let Some(definition) = staging_block_mut(staging, block) else {
        return code::INVALID_DEFINITION;
    };
    if definition.hopper_entity_output.is_some() {
        return code::DUPLICATE_ID;
    }
    definition.hopper_entity_output = Some(callback);
    code::OK
}

pub static ITEM_INPUT: abi::ItemInputV1 = abi::ItemInputV1 {
    size: size_of::<abi::ItemInputV1>(),
    add: add_item_input,
    add_output: add_item_output,
    add_output_candidates: add_item_output_candidates,
    add_output_view: add_item_output_view,
    add_hopper_transfer,
    add_hopper_entity_output,
    add_stack_access,
};

unsafe extern "C" fn collect_item_output_candidate(ctx: *mut c_void, key: u64, _: Str) {
    if key >= u64::from(abi::MAX_SPARSE_ITEM_OUTPUT_SLOTS) {
        return;
    }
    // SAFETY: this synchronous callback only receives the live output vector below.
    let slots = unsafe { &mut *ctx.cast::<Vec<u32>>() };
    if slots.len() < abi::MAX_SPARSE_ITEM_OUTPUT_SLOTS as usize {
        slots.push(key as u32);
    }
}

pub unsafe extern "C" fn collect_item_output(ctx: *mut c_void, _key: u64, stack: Str) {
    // SAFETY: the synchronous callback supplies a live output slot and borrowed stack.
    unsafe { *ctx.cast::<Option<ItemStack>>() = crate::stacks::read_stack(stack) };
}

unsafe extern "C" fn register_copper_family(reg: Reg, ids: *const [Str; 8]) -> i32 {
    if reg.is_null() || ids.is_null() || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the caller lends all eight initialized IDs and a registration handle.
    let (ids, staging) = unsafe { (&*ids, native::staging(reg)) };
    let staged = &mut staging.content;
    let content_index = &staging.content_index;
    let mut names = [""; 8];
    let mut indices = [0; 8];
    for (index, id) in ids.iter().enumerate() {
        if id.len == 0 || id.len > 256 || id.ptr.is_null() {
            return code::INVALID_DEFINITION;
        }
        // SAFETY: the caller loans the name bytes for this call.
        let name = unsafe { id.str() };
        let Some(&found) = content_index.get(name) else {
            return code::INVALID_DEFINITION;
        };
        if indices[..index].contains(&found) || staged[found].copper_stage.is_some() {
            return code::DUPLICATE_ID;
        }
        names[index] = name;
        indices[index] = found;
    }
    let first = &staged[indices[0]];
    if indices.iter().any(|&i| {
        let block = &staged[i];
        !block.default_entity
            || block.random_tick.is_some()
            || block.states.len() != first.states.len()
            || !block.states.iter().all(|state| {
                first
                    .states
                    .iter()
                    .any(|other| state.properties == other.properties)
            })
    }) {
        return code::INVALID_DEFINITION;
    }
    for (stage, staged_index) in indices.into_iter().enumerate() {
        staged[staged_index].copper_stage = Some(stage);
    }
    staged[indices[0]].copper_ids = Some(names.map(str::to_owned));
    code::OK
}

unsafe extern "C" fn on_active_entity_tick_end(
    reg: Reg,
    id: Str,
    callback: abi::ContentActiveEntityTickEnd,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the staging handle and block ID are borrowed during registration.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.entity.is_empty() {
        return code::INVALID_DEFINITION;
    }
    if block.active_entity_tick_end.is_some() {
        return code::DUPLICATE_ID;
    }
    block.active_entity_tick_end = Some(callback);
    code::OK
}

unsafe extern "C" fn on_random_tick(reg: Reg, block: Str, callback: abi::ContentRandomTick) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the staging handle and names are borrowed for registration.
    let (staging, name) = unsafe { (native::staging(reg), block.str()) };
    let Some(block) = staging_block_mut(staging, name) else {
        return code::INVALID_DEFINITION;
    };
    if block.random_tick.is_some() || block.copper_stage.is_some() {
        return code::DUPLICATE_ID;
    }
    block.random_tick = Some(callback);
    code::OK
}

unsafe extern "C" fn on_comparator_output(
    reg: Reg,
    id: Str,
    callback: abi::ContentComparatorOutput,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: staging and the block name are borrowed for this registration.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.comparator_output.is_some()
        || block
            .states
            .iter()
            .any(|state| state.comparator_output.is_some())
    {
        return code::DUPLICATE_ID;
    }
    block.comparator_output = Some(callback);
    code::OK
}

pub unsafe extern "C" fn register_tooltip(
    reg: Reg,
    id: Str,
    read: moddedmc_api::block_tooltips::Read,
) -> i32 {
    if reg.is_null() || id.len > 256 || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    let all = id.len == 0;
    // SAFETY: the current mod's staging and identifier are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    if !all && id.is_empty() {
        return code::INVALID_DEFINITION;
    }
    let matches = |block: &Registration| id.is_empty() || block.id == id;
    if !staging.content.iter().any(matches) {
        return code::INVALID_DEFINITION;
    }
    if staging
        .content
        .iter()
        .filter(|block| matches(block))
        .any(|block| block.tooltip.is_some())
    {
        return code::DUPLICATE_ID;
    }
    for block in staging.content.iter_mut().filter(|block| matches(block)) {
        block.tooltip = Some(read);
    }
    code::OK
}

unsafe extern "C" fn set_comparator_output(reg: Reg, id: Str, strength: u8) -> i32 {
    if strength > 15 || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the selector is borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some((name, props)) = selector(id) else {
        return code::INVALID_DEFINITION;
    };
    let Some(block) = staging_block_mut(staging, name) else {
        return code::INVALID_DEFINITION;
    };
    if block.comparator_output.is_some() {
        return code::DUPLICATE_ID;
    }
    let Some(state) = block
        .states
        .iter_mut()
        .find(|state| *state.properties == props)
    else {
        return code::INVALID_DEFINITION;
    };
    if state.comparator_output.is_some() {
        return code::DUPLICATE_ID;
    }
    state.comparator_output = Some(strength);
    code::OK
}

pub static STATE_LANDING: abi::StateLandingV1 = abi::StateLandingV1 {
    size: size_of::<abi::StateLandingV1>(),
    set: set_state_landing,
};

#[derive(Clone, Copy)]
struct LandingScales {
    distance: f32,
    damage: f32,
}

unsafe extern "C" fn set_state_landing(reg: Reg, id: Str, distance: f32, damage: f32) -> i32 {
    if ![distance, damage]
        .iter()
        .all(|x| x.is_finite() && *x >= 0.0)
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the caller lends its staging area and exact state selector.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(state) = staged_exact_state(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if state.landing.is_some() {
        return code::DUPLICATE_ID;
    }
    state.landing = Some(LandingScales { distance, damage });
    code::OK
}

pub static BLOCK_PHYSICS: abi::BlockPhysicsV1 = abi::BlockPhysicsV1 {
    size: size_of::<abi::BlockPhysicsV1>(),
    set: set_block_physics,
    set_landing_damage_multiplier,
    set_state_predicates,
    set_connection_overrides,
    set_sound_profile,
    set_falling,
    on_step,
    set_mining_experience,
    set_landing_bounce,
    on_piston_block_entity_policy,
    on_piston_connection_policy,
    set_falling_with_entity,
    on_land,
    piston_motion,
    set_stateless_falling,
    start_stateless_fall,
    can_fall_through,
};

unsafe extern "C" fn piston_motion(raw: WorldRef, to: Pos, out: *mut abi::PistonMotion) -> bool {
    use pumpkin_core::block::entities::piston::PistonBlockEntity;

    // SAFETY: the host lends the world and the caller provides writable output for this call.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let pos = block_pos(to);
    if world
        .get_block_state_id_if_loaded(&pos)
        .is_none_or(|state| state.to_block() != &Block::MOVING_PISTON)
    {
        return false;
    }
    let Some(entity) = world.get_block_entity(&pos) else {
        return false;
    };
    let Some(piston) = entity.as_any().downcast_ref::<PistonBlockEntity>() else {
        return false;
    };
    if piston.source {
        return false;
    }
    let offset = if piston.extending { -1 } else { 1 };
    *out = abi::PistonMotion {
        from: abi_pos(pos.offset_dir(piston.facing.to_offset(), offset)),
        state: piston.pushed_block_state.id.as_u32(),
        previous_progress: piston.last_progress.load(),
        progress: piston.current_progress.load(),
    };
    true
}

unsafe extern "C" fn on_step(reg: Reg, id: Str, callback: abi::BlockStepFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and the ID are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.step.is_some() {
        return code::DUPLICATE_ID;
    }
    block.step = Some(callback);
    code::OK
}

unsafe extern "C" fn on_land(reg: Reg, id: Str, callback: abi::BlockLandFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and the ID are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.land.is_some() {
        return code::DUPLICATE_ID;
    }
    block.land = Some(callback);
    code::OK
}

unsafe extern "C" fn set_falling(reg: Reg, id: Str) -> i32 {
    // SAFETY: this call borrows the active mod registration and identifier.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.falling || block.falling_landing.is_some() || block.stateless_falling.is_some() {
        return code::DUPLICATE_ID;
    }
    if block.scheduled_tick.is_some() {
        return code::INVALID_DEFINITION;
    }
    block.falling = true;
    code::OK
}

unsafe extern "C" fn set_falling_with_entity(
    reg: Reg,
    id: Str,
    enabled: bool,
    callback: abi::FallingLandingFn,
) -> i32 {
    // SAFETY: registration and the identifier are borrowed for the call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.entity.is_empty() || (enabled && block.scheduled_tick.is_some()) {
        return code::INVALID_DEFINITION;
    }
    if block.falling || block.falling_landing.is_some() {
        return code::DUPLICATE_ID;
    }
    block.falling = enabled;
    block.falling_landing = Some(callback);
    code::OK
}

pub fn falling_landing(state: BlockStateId) -> Option<(&'static str, abi::FallingLandingFn)> {
    let block = runtime_block(state.to_block().id)?;
    Some((
        crate::module(block.owner())?.id,
        block.callbacks()?.falling_landing?,
    ))
}

#[derive(Clone, Copy)]
struct StatelessFalling {
    placement: abi::StatelessFallPlacementFn,
    contact: abi::StatelessFlightFn,
}

fn stateless_falling(state: BlockStateId) -> Option<StatelessFalling> {
    runtime_block(state.to_block().id)?
        .callbacks()?
        .stateless_falling
}

unsafe extern "C" fn set_stateless_falling(
    reg: Reg,
    id: Str,
    placement: abi::StatelessFallPlacementFn,
    contact: abi::StatelessFlightFn,
) -> i32 {
    // SAFETY: staging and the identifier are lent by the active registration call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if !block.entity.is_empty() || block.falling || block.falling_landing.is_some() {
        return code::INVALID_DEFINITION;
    }
    if block.stateless_falling.is_some() {
        return code::DUPLICATE_ID;
    }
    block.stateless_falling = Some(StatelessFalling { placement, contact });
    code::OK
}

unsafe extern "C" fn start_stateless_fall(
    raw: WorldRef,
    pos: Pos,
    state: u32,
    support: u32,
) -> bool {
    // SAFETY: the mod borrows the active world through this call.
    let (Some(world), Some(state), Some(support)) = (
        unsafe { world(raw) }.and_then(shared),
        BlockStateId::from_runtime_id(state),
        BlockStateId::from_runtime_id(support),
    ) else {
        return false;
    };
    owns_block_in_tick(raw, state)
        && stateless_falling(state).is_some()
        && pumpkin_core::entity::falling::FallingEntity::fall_selected(
            &world,
            block_pos(pos),
            state,
            support,
        )
        .is_some()
}

unsafe extern "C" fn can_fall_through(state: u32) -> bool {
    BlockStateId::from_runtime_id(state)
        .is_some_and(|state| FallingBlock::can_fall_through(state.to_state(), state.to_block()))
}

fn stateless_fall_placement(
    world: &World,
    pos: BlockPos,
    carried: BlockStateId,
    resident: BlockStateId,
) -> Option<pumpkin_core::entity::falling::StatelessLanding> {
    let physics = stateless_falling(carried)?;
    let mut result = abi::StatelessFallPlacement::default();
    // SAFETY: the callback borrows the live world and stack output until it returns.
    let accepted = unsafe {
        (physics.placement)(
            ptr::from_ref(world).cast(),
            abi_pos(pos),
            carried.as_u32(),
            resident.as_u32(),
            &raw mut result,
        )
    };
    accepted.then_some(())?;
    Some(pumpkin_core::entity::falling::StatelessLanding {
        state: BlockStateId::from_runtime_id(result.state)?,
        stack_above: result.stack_above,
    })
}

fn stateless_fall_contact(
    world: &World,
    flight: &pumpkin_core::entity::falling::StatelessFlight<'_>,
) -> bool {
    let Some(physics) = stateless_falling(flight.carried) else {
        return false;
    };
    let actor: &dyn EntityBase = flight.actor;
    // SAFETY: the callback only borrows the world and native falling actor synchronously.
    unsafe {
        (physics.contact)(
            ptr::from_ref(world).cast(),
            (&raw const actor).cast(),
            abi_pos(flight.position),
            flight.carried.as_u32(),
            flight.resident.as_u32(),
            flight.landed,
        )
    }
}

unsafe extern "C" fn set_mining_experience(reg: Reg, id: Str, min: u16, max: u16) -> i32 {
    use pumpkin_util::math::{
        experience::Experience,
        int_provider::{IntProvider, NormalIntProvider, UniformIntProvider},
    };

    if min > max || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the identifier is borrowed for the call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.mining_experience.is_some() {
        return code::DUPLICATE_ID;
    }
    let min = i32::from(min);
    let max = i32::from(max);
    let experience = if min == max {
        IntProvider::Constant(min)
    } else {
        IntProvider::Object(NormalIntProvider::Uniform(UniformIntProvider {
            min_inclusive: min,
            max_inclusive: max,
        }))
    };
    block.mining_experience = Some(Experience { experience });
    code::OK
}

unsafe extern "C" fn on_piston_connection_policy(
    reg: Reg,
    callback: abi::PistonConnectionPolicyFn,
) -> i32 {
    // SAFETY: reg is the active registration for this mod.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .piston_connection_policy;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

unsafe extern "C" fn on_piston_block_entity_policy(
    reg: Reg,
    callback: abi::PistonBlockEntityPolicyFn,
) -> i32 {
    // SAFETY: reg is this mod's active registration.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .piston_block_entity_policy;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

unsafe extern "C" fn set_sound_profile(
    reg: Reg,
    id: Str,
    break_sound: Str,
    step_sound: Str,
    place_sound: Str,
    hit_sound: Str,
    fall_sound: Str,
    volume: f32,
    pitch: f32,
) -> i32 {
    if RUNTIME.get().is_some()
        || !volume.is_finite()
        || volume < 0.0
        || !pitch.is_finite()
        || pitch < 0.0
    {
        return code::INVALID_DEFINITION;
    }
    let parse = |value: Str| {
        // SAFETY: the event identifiers are borrowed for this registration call.
        let name = unsafe { value.str() };
        Sound::from_name(name.strip_prefix("minecraft:").unwrap_or(name))
    };
    let (Some(break_sound), Some(step_sound), Some(place_sound), Some(hit_sound), Some(fall_sound)) = (
        parse(break_sound),
        parse(step_sound),
        parse(place_sound),
        parse(hit_sound),
        parse(fall_sound),
    ) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the registration and block identifier are borrowed for the call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.sound_profile.is_some() {
        return code::DUPLICATE_ID;
    }
    block.sound_profile = Some(pumpkin_data::block_state::SoundType {
        name: "CUSTOM",
        volume,
        pitch,
        break_sound,
        step_sound,
        place_sound,
        hit_sound,
        fall_sound,
    });
    code::OK
}

unsafe extern "C" fn set_connection_overrides(
    reg: Reg,
    id: Str,
    pane_mask: u8,
    pane_values: u8,
    wall_mask: u8,
    wall_values: u8,
) -> i32 {
    let Some(connections) =
        content::ConnectionOverrides::new(pane_mask, pane_values, wall_mask, wall_values)
    else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(state) = staged_exact_state(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if state.connections.is_some() {
        return code::DUPLICATE_ID;
    }
    state.connections = Some(connections);
    code::OK
}

fn decode_state_predicates(
    piston: u8,
    opacity: u8,
    mask: u8,
    values: u8,
) -> Option<content::StatePredicates> {
    use pumpkin_data::block_state::PistonBehavior;
    if (opacity > 15 && opacity != 255) || mask & !15 != 0 || values & !mask != 0 {
        return None;
    }
    let piston = match piston {
        0 => Some(PistonBehavior::Normal),
        1 => Some(PistonBehavior::Destroy),
        2 => Some(PistonBehavior::Block),
        3 => Some(PistonBehavior::Ignore),
        4 => Some(PistonBehavior::PushOnly),
        255 => None,
        _ => return None,
    };
    let flag = |bit| (mask & bit != 0).then_some(values & bit != 0);
    Some(content::StatePredicates {
        piston,
        opacity: (opacity != 255).then_some(opacity),
        solid: flag(1),
        conductor: flag(2),
        solid_render: flag(4),
        can_occlude: flag(8),
        retained_fluid: false,
    })
}

unsafe extern "C" fn set_state_predicates(
    reg: Reg,
    id: Str,
    piston: u8,
    opacity: u8,
    mask: u8,
    values: u8,
) -> i32 {
    let Some(predicates) = decode_state_predicates(piston, opacity, mask, values) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: registration and selector are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(state) = staged_exact_state(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if state.predicates.is_some() {
        return code::DUPLICATE_ID;
    }
    state.predicates = Some(predicates);
    code::OK
}

unsafe extern "C" fn set_landing_bounce(reg: Reg, id: Str, living: f64, nonliving: f64) -> i32 {
    let restitution = [living, nonliving];
    if RUNTIME.get().is_some() || !restitution.iter().all(|value| (0.0..=1.0).contains(value)) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and ID are borrowed for this call.
    let (stage, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = stage.content.iter_mut().find(|block| block.id == id) else {
        return code::INVALID_DEFINITION;
    };
    if block.landing_bounce.is_some() {
        return code::DUPLICATE_ID;
    }
    block.landing_bounce = Some(restitution);
    code::OK
}

unsafe extern "C" fn set_landing_damage_multiplier(reg: Reg, id: Str, multiplier: f32) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and the ID are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    register_landing_multiplier(&mut block.landing_damage_multiplier, multiplier)
}

fn register_landing_multiplier(slot: &mut Option<f32>, multiplier: f32) -> i32 {
    if !multiplier.is_finite() || multiplier < 0.0 {
        return code::INVALID_DEFINITION;
    }
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(multiplier);
    code::OK
}

pub static BLOCK_LIGHT: abi::BlockLightV1 = abi::BlockLightV1 {
    size: size_of::<abi::BlockLightV1>(),
    set_emission: set_light_emission,
};

pub static BLOCK_PATH: abi::BlockPathV1 = abi::BlockPathV1 {
    size: size_of::<abi::BlockPathV1>(),
    inspect: block_path,
};

pub static BLOCK_FIRE: abi::BlockFireV1 = abi::BlockFireV1 {
    size: size_of::<abi::BlockFireV1>(),
    set: set_block_fire,
};

pub static BLOCK_PLACEMENT: abi::BlockPlacementV2 = abi::BlockPlacementV2 {
    v1: abi::BlockPlacementV1 {
        size: size_of::<abi::BlockPlacementV2>(),
        set: set_native_placement,
        set_face_support,
        set_water_fill,
    },
    set_double_height,
};

unsafe extern "C" fn set_double_height(
    reg: Reg,
    id: Str,
    select: abi::SelectUpperPlacementFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar and identifier are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(placement) = staging
        .content
        .iter_mut()
        .find(|block| block.id == id)
        .and_then(|block| block.native_placement.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    if placement.upper.is_some() {
        return code::DUPLICATE_ID;
    }
    placement.upper = Some(select);
    code::OK
}

fn select_upper_placement(
    world: &World,
    position: BlockPos,
    lower: BlockStateId,
    upper_before: Option<BlockStateId>,
) -> Option<BlockStateId> {
    let select = runtime_block(lower.to_block().id)?
        .callbacks()?
        .native_placement?
        .upper?;
    // SAFETY: the world and values are borrowed for this read-only query.
    let upper = unsafe {
        select(
            ptr::from_ref(world).cast(),
            abi_pos(position),
            lower.as_u32(),
            upper_before.map_or(abi::UNLOADED_STATE, BlockStateId::as_u32),
        )
    };
    Some(BlockStateId::from_runtime_id(upper).unwrap_or(BlockStateId::AIR))
}

unsafe extern "C" fn set_native_placement(
    reg: Reg,
    id: Str,
    select: abi::SelectPlacementFn,
    replace: abi::CanReplaceFn,
    schedule_water: bool,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.placement.is_some() || block.native_placement.is_some() {
        return code::DUPLICATE_ID;
    }
    block.native_placement = Some(NativePlacement {
        upper: None,
        select,
        replace,
        schedule_water,
    });
    code::OK
}

unsafe extern "C" fn set_face_support(reg: Reg, id: Str, mask: u8) -> i32 {
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(state) = staged_exact_state(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if state.face_support.is_some() {
        return code::DUPLICATE_ID;
    }
    state.face_support = Some(mask);
    code::OK
}

unsafe extern "C" fn set_water_fill(reg: Reg, id: Str, allowed: bool) -> i32 {
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(state) = staged_exact_state(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if state.water_fill.is_some() {
        return code::DUPLICATE_ID;
    }
    state.water_fill = Some(allowed);
    code::OK
}

pub unsafe extern "C" fn register_retained_source(
    reg: Reg,
    dry: Str,
    wet: Str,
    source: Str,
) -> i32 {
    // SAFETY: the staging handle and selectors are borrowed for the call.
    let (staging, dry, wet, source) =
        unsafe { (native::staging(reg), dry.str(), wet.str(), source.str()) };
    let (Some((dry_block, _)), Some((wet_block, _))) = (dry.split_once('['), wet.split_once('['))
    else {
        return code::INVALID_DEFINITION;
    };
    if dry_block != wet_block || !source.contains(':') || source.len() > 255 {
        return code::INVALID_DEFINITION;
    }
    let Some(dry) = staged_exact_state(staging, dry).map(|state| Arc::clone(&state.properties))
    else {
        return code::INVALID_DEFINITION;
    };
    let Some(wet) = staged_exact_state(staging, wet) else {
        return code::INVALID_DEFINITION;
    };
    if Arc::ptr_eq(&dry, &wet.properties) {
        return code::INVALID_DEFINITION;
    }
    if wet.retained_source.is_some() {
        return code::DUPLICATE_ID;
    }
    wet.retained_source = Some(RetainedSourceDefinition {
        dry,
        source: source.to_owned(),
    });
    code::OK
}

/// `add_block` gives every staged state an interned property map, so a selector resolved
/// through the same cache matches its state by pointer.
fn staged_exact_state<'a>(
    staging: &'a mut crate::Staging<'_>,
    id: &str,
) -> Option<&'a mut RegisteredState> {
    if RUNTIME.get().is_some() {
        return None;
    }
    let (name, props) = match id.split_once('[') {
        Some((name, props)) => (name, props.strip_suffix(']')?),
        None => (id, ""),
    };
    let cache = &staging.state_cache;
    let wanted = Arc::as_ptr(
        cache
            .properties
            .get(props)
            .or_else(|| cache.distinct_properties.get(&properties(props)?))?,
    );
    staging
        .content
        .iter_mut()
        .rev()
        .find(|block| block.id == name)?
        .states
        .iter_mut()
        .find(|state| Arc::as_ptr(&state.properties) == wanted)
}

unsafe extern "C" fn set_block_fire(
    reg: Reg,
    id: Str,
    spread_chance: u16,
    burn_chance: u16,
    ignited_by_lava: bool,
    infinite_burn: bool,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.fire.is_some() {
        return code::DUPLICATE_ID;
    }
    block.fire = Some(content::BlockFire {
        spread_chance,
        burn_chance,
        ignited_by_lava,
        infinite_burn,
    });
    code::OK
}

unsafe extern "C" fn set_light_emission(reg: Reg, id: Str, level: u8) -> i32 {
    if level > 15 || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the selector is borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some((name, props)) = selector(id) else {
        return code::INVALID_DEFINITION;
    };
    let Some(state) = staging
        .content
        .iter_mut()
        .find(|block| block.id == name)
        .and_then(|block| {
            block
                .states
                .iter_mut()
                .find(|state| *state.properties == props)
        })
    else {
        return code::INVALID_DEFINITION;
    };
    if state.luminance.is_some() {
        return code::DUPLICATE_ID;
    }
    state.luminance = Some(level);
    code::OK
}

unsafe extern "C" fn set_block_physics(
    reg: Reg,
    block: Str,
    hardness: f32,
    blast_resistance: f32,
    tool_required: bool,
    sound_from: Str,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: all parameters are borrowed for registration.
    let (staging, name, sound_from) =
        unsafe { (native::staging(reg), block.str(), sound_from.str()) };
    let Some(sound_state) = physical(sound_from) else {
        return code::INVALID_DEFINITION;
    };
    let properties = content::BlockPhysics {
        hardness,
        blast_resistance,
        tool_required,
        sound_type: sound_state.sound_type,
    };
    if !properties.valid() {
        return code::INVALID_DEFINITION;
    }
    let Some(block) = staging_block_mut(staging, name) else {
        return code::INVALID_DEFINITION;
    };
    if block.physics.is_some() {
        return code::DUPLICATE_ID;
    }
    block.physics = Some(properties);
    code::OK
}

unsafe extern "C" fn set_block_material(
    reg: Reg,
    id: Str,
    material: *const abi::ContentMaterialDefinition,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration and material are borrowed for this call.
    let (staging, Some(material), id) = (
        unsafe { native::staging(reg) },
        unsafe { material.as_ref() },
        unsafe { id.str() },
    ) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: both strings belong to the live material definition.
    let (template, map_color) = unsafe { (material.template.str(), material.map_color.str()) };
    let Some(template) = Block::from_name(template.strip_prefix("minecraft:").unwrap_or(template))
        .filter(|block| block.id.as_u16() < pumpkin_data::BlockId::COUNT)
    else {
        return code::INVALID_DEFINITION;
    };
    let map_color = if map_color.is_empty() {
        None
    } else {
        let Some(color) = MapColor::from_name(map_color) else {
            return code::INVALID_DEFINITION;
        };
        Some(color.id)
    };
    let hardness = material.override_hardness.then_some(material.hardness);
    if hardness.is_some_and(|value| !value.is_finite() || value < 0.0 && value != -1.0) {
        return code::INVALID_DEFINITION;
    }
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.material.is_some() {
        return code::DUPLICATE_ID;
    }
    block.material = Some(BlockMaterial {
        template,
        hardness,
        map_color,
    });
    code::OK
}

unsafe extern "C" fn set_sign_pair(reg: Reg, sign: Str, wall: Str) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: staging and both IDs are borrowed for this call.
    let (staging, sign, wall) = unsafe { (native::staging(reg), sign.str(), wall.str()) };
    let Some(wall_block) = staging
        .content_index
        .get(wall)
        .and_then(|&index| staging.content.get(index))
    else {
        return code::INVALID_DEFINITION;
    };
    let (entity, standing, wall_template) = match wall_block.entity.as_str() {
        "minecraft:sign" => (
            "minecraft:sign",
            &Block::SPRUCE_SIGN,
            &Block::SPRUCE_WALL_SIGN,
        ),
        "minecraft:hanging_sign" => (
            "minecraft:hanging_sign",
            &Block::SPRUCE_HANGING_SIGN,
            &Block::SPRUCE_WALL_HANGING_SIGN,
        ),
        _ => return code::INVALID_DEFINITION,
    };
    if !uses_sign_template(wall_block, wall_template)
        || wall_block.item_alias.as_deref() != Some(sign)
    {
        return code::INVALID_DEFINITION;
    }
    let Some(sign_block) = staging_block_mut(staging, sign) else {
        return code::INVALID_DEFINITION;
    };
    if sign_block.entity != entity
        || sign_block.item_alias.is_some()
        || !uses_sign_template(sign_block, standing)
    {
        return code::INVALID_DEFINITION;
    }
    if sign_block.sign_wall.is_some() {
        return code::DUPLICATE_ID;
    }
    sign_block.sign_wall = Some(wall.to_owned());
    code::OK
}

unsafe extern "C" fn set_sign_text_color(reg: Reg, id: Str, front: bool, dye: Str) -> i32 {
    // SAFETY: staging and both names are borrowed for this registration call.
    let (staging, id, dye) = unsafe { (native::staging(reg), id.str(), dye.str()) };
    let Some(dye) = DyeColor::by_name(dye) else {
        return code::INVALID_DEFINITION;
    };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if !matches!(
        block.entity.as_str(),
        "minecraft:sign" | "minecraft:hanging_sign"
    ) {
        return code::INVALID_DEFINITION;
    }
    let color = &mut block.sign_text_colors[usize::from(front)];
    if color.is_some() {
        return code::DUPLICATE_ID;
    }
    *color = Some(dye);
    code::OK
}

fn uses_sign_template(registration: &Registration, template: &Block) -> bool {
    template.states.len() == registration.states.len()
        && registration.states.iter().all(|state| {
            state.physical.id.to_block() == template
                && template
                    .properties(state.physical.id)
                    .is_some_and(|properties| {
                        let expected = properties.to_props();
                        expected.len() == state.properties.len()
                            && expected.iter().all(|prop| {
                                state
                                    .properties
                                    .get(prop.key_str())
                                    .is_some_and(|value| value == prop.value_str())
                            })
                    })
        })
}

#[derive(Clone, Copy)]
struct ScheduledBlockCallbacks {
    tick: abi::ScheduledBlockTick,
    placed: Option<abi::ScheduledBlockTick>,
    neighbor: Option<abi::ScheduledBlockTick>,
}

pub static BLOCK_TICKS: abi::BlockTicksV1 = abi::BlockTicksV1 {
    size: size_of::<abi::BlockTicksV1>(),
    register: register_scheduled_block_tick,
    schedule: schedule_content_block_tick,
    register_neighbor: register_scheduled_block_neighbor,
    schedule_with_priority: schedule_content_block_tick_with_priority,
};

unsafe extern "C" fn register_scheduled_block_tick(
    reg: Reg,
    id: Str,
    tick: abi::ScheduledBlockTick,
    placed: Option<abi::ScheduledBlockTick>,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the ID is borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.scheduled_tick.is_some() {
        return code::DUPLICATE_ID;
    }
    if block.falling || content_doors::has_door_shape(&block.states) {
        return code::INVALID_DEFINITION;
    }
    block.scheduled_tick = Some(ScheduledBlockCallbacks {
        tick,
        placed,
        neighbor: None,
    });
    code::OK
}

unsafe extern "C" fn register_scheduled_block_neighbor(
    reg: Reg,
    id: Str,
    callback: abi::ScheduledBlockTick,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the ID is borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(callbacks) = staging
        .content
        .iter_mut()
        .find(|block| block.id == id)
        .and_then(|block| block.scheduled_tick.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    if callbacks.neighbor.is_some() {
        return code::DUPLICATE_ID;
    }
    callbacks.neighbor = Some(callback);
    code::OK
}

unsafe extern "C" fn schedule_content_block_tick(raw: WorldRef, pos: Pos, delay: u32) -> bool {
    // SAFETY: both callbacks borrow the same synchronous world handle.
    unsafe { schedule_content_block_tick_with_priority(raw, pos, delay, 0) }
}

unsafe extern "C" fn schedule_content_block_tick_with_priority(
    raw: WorldRef,
    pos: Pos,
    delay: u32,
    priority: i32,
) -> bool {
    // SAFETY: the world is borrowed until this synchronous call returns.
    let (Some(world), Ok(delay), Ok(priority)) = (
        unsafe { world(raw) },
        i32::try_from(delay),
        pumpkin_world::tick::TickPriority::try_from(priority),
    ) else {
        return false;
    };
    let pos = block_pos(pos);
    if !world.is_loaded(&pos) {
        return false;
    }
    let block = world.get_block(&pos);
    if runtime_block(block.id)
        .is_none_or(|block| block.callbacks().and_then(|cb| cb.scheduled_tick).is_none())
    {
        return false;
    }
    world.schedule_block_tick_with_delay(block, pos, delay, priority)
}

unsafe extern "C" fn set_multipart_model(reg: Reg, id: Str) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar holds the mutable staging buffer and a borrowed identifier.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.states.iter().any(|state| state.visual.multipart) {
        return code::DUPLICATE_ID;
    }
    if block
        .states
        .iter()
        .any(|state| state.visual.model.is_empty() || !state.visual.rotating_model.is_empty())
    {
        return code::INVALID_DEFINITION;
    }
    for state in &mut block.states {
        state.visual.multipart = true;
    }
    code::OK
}

unsafe extern "C" fn set_block_entityless(reg: Reg, id: Str) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the ID is borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if !block.default_entity {
        return code::INVALID_DEFINITION;
    }
    if block.entity.is_empty() {
        return code::DUPLICATE_ID;
    }
    block.entity.clear();
    code::OK
}

unsafe extern "C" fn set_block_itemless(reg: Reg, id: Str, alias: Str) -> i32 {
    // SAFETY: the host owns staging and the IDs are borrowed during registration.
    let (staging, id, alias) = unsafe { (native::staging(reg), id.str(), alias.str()) };
    set_block_item_alias(&mut staging.content, id, alias, false)
}

unsafe extern "C" fn set_potted_plant(reg: Reg, id: Str, plant: Str) -> i32 {
    // SAFETY: the host owns staging and the IDs are borrowed during registration.
    let (staging, id, plant) = unsafe { (native::staging(reg), id.str(), plant.str()) };
    set_block_item_alias(&mut staging.content, id, plant, true)
}

fn set_block_item_alias(
    blocks: &mut [Registration],
    id: &str,
    alias: &str,
    flower_pot: bool,
) -> i32 {
    if RUNTIME.get().is_some() || flower_pot && alias.is_empty() {
        return code::INVALID_DEFINITION;
    }
    if !alias.is_empty()
        && (alias == id
            || !(crate::valid_id(alias)
                || (alias.starts_with("minecraft:") && Item::from_registry_key(alias).is_some())))
    {
        return code::INVALID_DEFINITION;
    }
    let Some(block) = blocks.iter_mut().find(|block| block.id == id) else {
        return code::INVALID_DEFINITION;
    };
    if block.item_alias.is_some() {
        return code::DUPLICATE_ID;
    }
    if block.item_components.is_some()
        || block.item_tick.is_some()
        || block.carried_item_tick.is_some()
        || block.nested_wearer.active()
        || block.dispense.is_some()
    {
        return code::INVALID_DEFINITION;
    }
    if flower_pot {
        if !matches!(block.states.as_slice(), [state] if state.physical.id.to_block() == &Block::POTTED_POPPY)
            || !block.default_entity
        {
            return code::INVALID_DEFINITION;
        }
        block.potted_plant = true;
        block.entity.clear();
    }
    block.item_alias = Some(alias.into());
    code::OK
}

unsafe extern "C" fn set_state_map_color(reg: Reg, id: Str, color: Str) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: staging and the strings are borrowed during registration.
    let (staging, id, color) = unsafe { (native::staging(reg), id.str(), color.str()) };
    let (Some((name, properties)), Some(color)) = (selector(id), MapColor::from_name(color)) else {
        return code::INVALID_DEFINITION;
    };
    let Some(state) = staging
        .content
        .iter_mut()
        .find(|block| block.id == name)
        .and_then(|block| {
            block
                .states
                .iter_mut()
                .find(|state| *state.properties == properties)
        })
    else {
        return code::INVALID_DEFINITION;
    };
    if state.map_color.is_some() {
        return code::DUPLICATE_ID;
    }
    state.map_color = Some(color.id);
    code::OK
}

unsafe extern "C" fn set_axe_stripped(reg: Reg, source: Str, stripped: Str) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: staging and the strings are borrowed during registration.
    let (staging, source, stripped) =
        unsafe { (native::staging(reg), source.str(), stripped.str()) };
    if source == stripped || !crate::valid_id(stripped) {
        return code::INVALID_DEFINITION;
    }
    let Some(block) = staging_block_mut(staging, source) else {
        return code::INVALID_DEFINITION;
    };
    if block.stripped_to.is_some() {
        return code::DUPLICATE_ID;
    }
    block.stripped_to = Some(stripped.into());
    code::OK
}

unsafe extern "C" fn set_model_tint(
    reg: Reg,
    id: Str,
    index: u8,
    kind: u8,
    rgb: u32,
    item_rgb: u32,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the id is borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    register_model_tint(&mut staging.content, id, index, kind, rgb, item_rgb)
}

fn register_model_tint(
    blocks: &mut [Registration],
    id: &str,
    index: u8,
    kind: u8,
    rgb: u32,
    item_rgb: u32,
) -> i32 {
    if kind > 3 || rgb > 0xFF_FFFF || item_rgb > 0xFF_FFFF {
        return code::INVALID_DEFINITION;
    }
    let Some(block) = blocks.iter_mut().find(|block| block.id == id) else {
        return code::INVALID_DEFINITION;
    };
    if block.model_tints.contains_key(&index) {
        return code::DUPLICATE_ID;
    }
    block.model_tints.insert(
        index,
        content_pack::ModelTint {
            kind,
            rgb,
            item_rgb,
            position_noise: None,
        },
    );
    code::OK
}

unsafe extern "C" fn set_model_position_noise_tint(
    reg: Reg,
    id: Str,
    index: u8,
    definition: *const abi::ContentModelPositionNoiseTint,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging; both borrowed inputs are used only during this call.
    let (staging, id, Some(definition)) =
        (unsafe { (native::staging(reg), id.str(), definition.as_ref()) })
    else {
        return code::INVALID_DEFINITION;
    };
    let Some(position_noise) = model_tint_position_noise(definition) else {
        return code::INVALID_DEFINITION;
    };
    register_model_position_noise_tint(&mut staging.content, id, index, position_noise)
}

fn model_tint_position_noise(
    definition: &abi::ContentModelPositionNoiseTint,
) -> Option<content_pack::ModelTintPositionNoise> {
    let count = usize::from(definition.octave_count);
    if count == 0
        || count > abi::MODEL_TINT_NOISE_MAX_OCTAVES
        || definition.item_fallback > 1
        || definition.item_rgb > 0xFF_FFFF
        || !definition.position_scale.is_finite()
        || !(0.0..=4.0).contains(&definition.position_scale)
        || definition.position_scale == 0.0
        || !definition.domain_warp.is_finite()
        || definition.domain_warp.abs() > 16.0
        || !definition.vertical_phase.is_finite()
        || definition.vertical_phase.abs() > 100.0
        || !definition.hue_scale.is_finite()
        || definition.hue_scale.abs() > 4.0
        || !definition.hue_offset.is_finite()
        || definition.hue_offset.abs() > 4.0
        || !definition.saturation.is_finite()
        || !(0.0..=1.0).contains(&definition.saturation)
        || !definition.brightness.is_finite()
        || !(0.0..=1.0).contains(&definition.brightness)
    {
        return None;
    }
    let octaves = definition.octaves[..count].to_vec();
    if octaves.iter().any(|octave| !(-12..=12).contains(octave))
        || octaves.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return None;
    }
    Some(content_pack::ModelTintPositionNoise {
        seed: definition.seed,
        octaves,
        position_scale: definition.position_scale,
        domain_warp: definition.domain_warp,
        vertical_phase: definition.vertical_phase,
        hue_scale: definition.hue_scale,
        hue_offset: definition.hue_offset,
        saturation: definition.saturation,
        brightness: definition.brightness,
        item_fallback: definition.item_fallback,
        item_rgb: definition.item_rgb,
    })
}

fn register_model_position_noise_tint(
    blocks: &mut [Registration],
    id: &str,
    index: u8,
    position_noise: content_pack::ModelTintPositionNoise,
) -> i32 {
    let Some(block) = blocks.iter_mut().find(|block| block.id == id) else {
        return code::INVALID_DEFINITION;
    };
    if block.model_tints.contains_key(&index) {
        return code::DUPLICATE_ID;
    }
    block.model_tints.insert(
        index,
        content_pack::ModelTint {
            kind: 4,
            rgb: 0,
            item_rgb: position_noise.item_rgb,
            position_noise: Some(position_noise),
        },
    );
    code::OK
}

unsafe extern "C" fn set_glass_render(reg: Reg, id: Str, layer: u8) -> i32 {
    if RUNTIME.get().is_some() || layer > 1 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the id is borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.states.iter().any(|state| {
        state
            .predicates
            .as_ref()
            .and_then(|predicates| predicates.solid_render)
            .unwrap_or_else(|| state.physical.is_solid_render())
            || state.physical.collision_shapes != Block::GLASS.default_state.collision_shapes
            || state.physical.outline_shapes != Block::GLASS.default_state.outline_shapes
            || !state.shape.is_empty()
            || state.outline_shape.is_some()
            || state.visual.model.is_empty()
            || !state.visual.rotating_model.is_empty()
    }) {
        return code::INVALID_DEFINITION;
    }
    if block
        .states
        .iter()
        .any(|state| state.visual.glass_render.is_some())
    {
        return code::DUPLICATE_ID;
    }
    let render = if layer == 0 {
        content_pack::GlassRender::Cutout
    } else {
        content_pack::GlassRender::Translucent
    };
    for state in &mut block.states {
        state.visual.glass_render = Some(render);
    }
    code::OK
}

unsafe extern "C" fn allow_sneak_use(reg: Reg, id: Str) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the id is borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    block.allows_sneak_use = true;
    code::OK
}

unsafe extern "C" fn skip_tick_events(reg: Reg, id: Str) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the id is borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    block.skip_tick_events = true;
    code::OK
}

unsafe extern "C" fn set_beacon_color(reg: Reg, id: Str, rgb: u32) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the id is borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    register_beacon_color(&mut staging.content, id, rgb)
}

fn register_beacon_color(blocks: &mut [Registration], id: &str, rgb: u32) -> i32 {
    if rgb > 0xFF_FFFF {
        return code::INVALID_DEFINITION;
    }
    let all = !id.contains('[');
    let Some((name, props)) = selector(id) else {
        return code::INVALID_DEFINITION;
    };
    let Some(block) = blocks.iter_mut().find(|block| block.id == name) else {
        return code::INVALID_DEFINITION;
    };
    let matches = |state: &RegisteredState| all || *state.properties == props;
    if !block.states.iter().any(matches) {
        return code::INVALID_DEFINITION;
    }
    if block
        .states
        .iter()
        .any(|state| matches(state) && state.visual.beacon_color.is_some())
    {
        return code::DUPLICATE_ID;
    }
    for state in block.states.iter_mut().filter(|state| matches(state)) {
        state.visual.beacon_color = Some(rgb);
    }
    code::OK
}

unsafe extern "C" fn add_item(reg: Reg, def: *const abi::ContentItemDefinition) -> i32 {
    // SAFETY: the host owns staging and the definition is borrowed by the registration call.
    let (staging, Some(def)) = (unsafe { (native::staging(reg), def.as_ref()) }) else {
        return code::INVALID_DEFINITION;
    };
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the strings belong to the live definition.
    let (id, name, carrier, model) = unsafe {
        (
            def.id.str(),
            def.display_name.str(),
            def.carrier.str(),
            def.model.str(),
        )
    };
    let Some(carrier) = Item::from_registry_key(carrier)
        .filter(|item| item.id < Item::VANILLA_COUNT && **item != Item::AIR)
    else {
        return code::INVALID_DEFINITION;
    };
    if !crate::valid_id(id) || !content_pack::valid_model(model) {
        return code::INVALID_DEFINITION;
    }
    let pending = lock(&PENDING);
    if staging.content_index.contains_key(id)
        || staging.content_item_index.contains_key(id)
        || staging.registry.block(id).is_some()
        || pending.block_ids.contains(id)
        || pending.item_ids.contains(id)
    {
        return code::DUPLICATE_ID;
    }
    drop(pending);
    let item_index = staging.content_items.len();
    staging.content_item_index.insert(id.into(), item_index);
    staging.content_items.push(ItemRegistration {
        id: id.into(),
        name: name.into(),
        carrier,
        model: model.into(),
        use_animation: None,
        max_damage: None,
        components: Vec::new(),
        removed_components: Vec::new(),
        fish_bucket: None,
        fluid_pair: None,
        egg_mob: None,
        arrow: None,
        crafting_remainder: None,
        ranged: None,
        dispense: None,
        item_tick: None,
        carried_item_tick: None,
        nested_wearer: NestedWearerHooks::default(),
        fixed_potion_finish: false,
        mining_overflow: None,
        gauge: None,
        energy_gauge: None,
        hide_from_creative: false,
    });
    code::OK
}

unsafe extern "C" fn hide_from_creative(reg: Reg, item: Str) -> i32 {
    if RUNTIME.get().is_some() || item.ptr.is_null() || !(1..=256).contains(&item.len) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar and item identifier are borrowed by the registration call.
    let (staging, Ok(id)) = (
        unsafe { native::staging(reg) },
        std::str::from_utf8(unsafe { item.bytes() }),
    ) else {
        return code::INVALID_DEFINITION;
    };
    if !crate::valid_id(id) || id.starts_with("minecraft:") {
        return code::INVALID_DEFINITION;
    }
    let Some(entry) = staging
        .content_item_index
        .get(id)
        .and_then(|&index| staging.content_items.get_mut(index))
    else {
        return code::INVALID_DEFINITION;
    };
    if entry.hide_from_creative {
        return code::DUPLICATE_ID;
    }
    entry.hide_from_creative = true;
    code::OK
}

pub static MINING_OVERFLOW: abi::MiningOverflowV1 = abi::MiningOverflowV1 {
    size: size_of::<abi::MiningOverflowV1>(),
    register: register_mining_overflow,
};

unsafe extern "C" fn register_fixed_potion_finish(reg: Reg, item: Str) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration and ID are borrowed for this call; only owned, staged items are visible.
    let (staging, id) = unsafe { (native::staging(reg), item.str()) };
    let Some(entry) = staging
        .content_item_index
        .get(id)
        .and_then(|&index| staging.content_items.get_mut(index))
    else {
        return code::INVALID_DEFINITION;
    };
    if entry.fixed_potion_finish {
        return code::DUPLICATE_ID;
    }
    if !entry
        .components
        .iter()
        .any(|(kind, _)| *kind == DataComponent::PotionContents)
        || !entry
            .components
            .iter()
            .any(|(kind, _)| *kind == DataComponent::Consumable)
    {
        return code::INVALID_DEFINITION;
    }
    entry.fixed_potion_finish = true;
    code::OK
}

pub fn fixed_potion_at_hand_finish(id: u16) -> bool {
    RUNTIME
        .get()
        .is_some_and(|runtime| runtime.fixed_potion_finish.contains(&id))
}

unsafe extern "C" fn register_mining_overflow(reg: Reg, item: Str, slots: u8) -> i32 {
    if !(1..=54).contains(&slots) || RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and item are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), item.str()) };
    let Some(entry) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == id)
    else {
        return code::INVALID_DEFINITION;
    };
    if entry.mining_overflow.is_some() {
        return code::DUPLICATE_ID;
    }
    entry.mining_overflow = Some(slots);
    code::OK
}

unsafe extern "C" fn ranged_profile(
    reg: Reg,
    item: Str,
    pull_ticks: i32,
    projectile_speed: f32,
) -> i32 {
    use pumpkin_core::item::items::ranged_profile::RangedProfile;
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and item are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), item.str()) };
    let Some(entry) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == id)
    else {
        return code::INVALID_DEFINITION;
    };
    if !matches!(entry.carrier.id, id if id == Item::BOW.id || id == Item::CROSSBOW.id) {
        return code::INVALID_DEFINITION;
    }
    let profile = RangedProfile {
        crossbow: entry.carrier.id == Item::CROSSBOW.id,
        pull_ticks,
        projectile_speed,
    };
    if !profile.valid() {
        return code::INVALID_DEFINITION;
    }
    if entry.ranged.is_some() {
        return code::DUPLICATE_ID;
    }
    entry.ranged = Some(profile);
    code::OK
}

#[derive(Clone, Copy)]
enum DispenserAction {
    Legacy(abi::DispenseItemFn),
    RestoreMob(abi::DispenseMobFn),
}

pub unsafe extern "C" fn register_dispense(
    reg: Reg,
    item: Str,
    callback: abi::DispenseItemFn,
) -> i32 {
    // SAFETY: these are the registration's borrowed arguments.
    unsafe { register_dispenser_action(reg, item, DispenserAction::Legacy(callback)) }
}

pub unsafe extern "C" fn register_dispense_mob(
    reg: Reg,
    item: Str,
    callback: abi::DispenseMobFn,
) -> i32 {
    // SAFETY: these are the registration's borrowed arguments.
    unsafe { register_dispenser_action(reg, item, DispenserAction::RestoreMob(callback)) }
}

pub unsafe extern "C" fn register_dispense_target(
    reg: Reg,
    block: Str,
    callback: abi::DispenseTargetFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar and block identifier are borrowed for registration.
    let (staging, block) = unsafe { (native::staging(reg), block.str()) };
    let Some(definition) = staging
        .content
        .iter_mut()
        .find(|definition| definition.id == block)
    else {
        return code::INVALID_DEFINITION;
    };
    if definition.dispense_target.is_some() {
        return code::DUPLICATE_ID;
    }
    definition.dispense_target = Some(callback);
    code::OK
}

unsafe fn register_dispenser_action(reg: Reg, item: Str, action: DispenserAction) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar and ID are borrowed for this registration.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    let hook = if let Some(definition) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item)
    {
        &mut definition.dispense
    } else if let Some(definition) = staging
        .content
        .iter_mut()
        .find(|entry| entry.id == item && entry.item_alias.is_none())
    {
        &mut definition.dispense
    } else {
        return code::INVALID_DEFINITION;
    };
    if hook.is_some() {
        return code::DUPLICATE_ID;
    }
    *hook = Some(action);
    code::OK
}

pub unsafe extern "C" fn on_item_tick(
    reg: Reg,
    item: Str,
    max_y_exclusive: f64,
    callback: abi::GroundItemTickFn,
) -> i32 {
    if RUNTIME.get().is_some() || max_y_exclusive.is_nan() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar and ID are borrowed for this registration.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    let hook = if let Some(definition) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item)
    {
        &mut definition.item_tick
    } else if let Some(definition) = staging
        .content
        .iter_mut()
        .find(|entry| entry.id == item && entry.item_alias.is_none())
    {
        &mut definition.item_tick
    } else {
        return code::INVALID_DEFINITION;
    };
    if hook.is_some() {
        return code::DUPLICATE_ID;
    }
    *hook = Some((max_y_exclusive, callback));
    code::OK
}

pub fn item_tick(item: u16) -> Option<&'static crate::stacks::ItemTick> {
    RUNTIME.get()?.item_ticks.get(&item)
}

pub static CARRIED_ITEM_TICKS: abi::CarriedItemTicksV1 = abi::CarriedItemTicksV1 {
    register: on_carried_item_tick,
};

unsafe extern "C" fn on_carried_item_tick(
    reg: Reg,
    item: Str,
    callback: abi::CarriedItemTickFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar and item ID are borrowed for this staging call.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    let hook = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item)
        .map(|entry| &mut entry.carried_item_tick)
        .or_else(|| {
            staging
                .content
                .iter_mut()
                .find(|entry| entry.id == item && entry.item_alias.is_none())
                .map(|entry| &mut entry.carried_item_tick)
        });
    let Some(hook) = hook else {
        return code::INVALID_DEFINITION;
    };
    if hook.is_some() {
        return code::DUPLICATE_ID;
    }
    *hook = Some(callback);
    code::OK
}

#[derive(Clone, Copy, Default)]
struct NestedWearerHooks {
    observer: Option<abi::NestedWearerObserverFn>,
    container_slots: Option<u8>,
}

impl NestedWearerHooks {
    const fn active(self) -> bool {
        self.observer.is_some() || self.container_slots.is_some()
    }
}

pub static NESTED_WEARER_OBSERVERS: abi::NestedWearerObserversV1 = abi::NestedWearerObserversV1 {
    size: size_of::<abi::NestedWearerObserversV1>(),
    register_observer: register_nested_wearer_observer,
    register_container: register_nested_wearer_container,
};

fn staged_nested_wearer<'a>(
    staging: &'a mut crate::Staging<'_>,
    item: &str,
) -> Option<&'a mut NestedWearerHooks> {
    staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item)
        .map(|entry| &mut entry.nested_wearer)
        .or_else(|| {
            staging
                .content
                .iter_mut()
                .find(|entry| entry.id == item && entry.item_alias.is_none())
                .map(|entry| &mut entry.nested_wearer)
        })
}

unsafe extern "C" fn register_nested_wearer_observer(
    reg: Reg,
    item: Str,
    callback: abi::NestedWearerObserverFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration and item ID are borrowed during staging.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    let Some(hooks) = staged_nested_wearer(staging, item) else {
        return code::INVALID_DEFINITION;
    };
    if hooks.observer.is_some() {
        return code::DUPLICATE_ID;
    }
    hooks.observer = Some(callback);
    code::OK
}

unsafe extern "C" fn register_nested_wearer_container(reg: Reg, item: Str, slots: u8) -> i32 {
    if RUNTIME.get().is_some() || !(1..=54).contains(&slots) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration and item ID are borrowed during staging.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    let Some(hooks) = staged_nested_wearer(staging, item) else {
        return code::INVALID_DEFINITION;
    };
    if hooks.container_slots.is_some() {
        return code::DUPLICATE_ID;
    }
    hooks.container_slots = Some(slots);
    code::OK
}

fn has_carried_item_tick(item: u16) -> bool {
    RUNTIME.get().is_some_and(|runtime| {
        runtime.carried_item_ticks.contains_key(&item)
            || runtime
                .nested_wearers
                .get(&item)
                .is_some_and(|h| h.container_slots.is_some())
    })
}

/// Release-order occupied slots. A malformed native container never partially
/// dispatches an effect. Do not invent indices or recurse into a child bag.
fn nested_wearer_children(
    container: &pumpkin_data::data_component_impl::ContainerImpl,
    slots: u8,
) -> Option<Vec<&ItemStack>> {
    if !(1..=54).contains(&slots) || container.items.len() > usize::from(slots) {
        return None;
    }
    let mut seen = 0u64;
    let mut children = Vec::with_capacity(container.items.len());
    for (index, stack) in &container.items {
        if *index >= slots
            || seen & (1u64 << *index) != 0
            || stack.is_empty()
            || stack.item_count > stack.get_max_stack_size()
        {
            return None;
        }
        seen |= 1u64 << *index;
        children.push((*index, stack));
    }
    children.sort_unstable_by_key(|(index, _)| *index);
    Some(children.into_iter().map(|(_, stack)| stack).collect())
}

fn observe_nested_wearer(runtime: &Runtime, player: &Player, item: u16, slot: u8, count: u8) {
    let Some(slots) = runtime
        .nested_wearers
        .get(&item)
        .and_then(|h| h.container_slots)
    else {
        return;
    };
    let inventory = player.inventory();
    let slot = usize::from(slot);
    if inventory.equipment_slot_index(&EquipmentSlot::CHEST) != Some(slot)
        || count != 1
        || player.get_entity().is_removed()
    {
        return;
    }
    // Read again after the normal carried-item callback: an actually spilled
    // or removed owner cannot emit wearer effects from the old tick snapshot.
    let owner = inventory.get_slot(slot);
    if owner.is_empty() || owner.item.id != item || owner.item_count != 1 {
        return;
    }
    let Some(container) =
        owner.get_data_component::<pumpkin_data::data_component_impl::ContainerImpl>()
    else {
        return;
    };
    let Some(children) = nested_wearer_children(container, slots) else {
        return;
    };
    let mut planned = Vec::new();
    let mut total = 0usize;
    for child in children {
        let Some(callback) = runtime
            .nested_wearers
            .get(&child.item.id)
            .and_then(|h| h.observer)
        else {
            continue;
        };
        let Some(saved) = child.to_nbt() else {
            return;
        };
        let bytes = Nbt::from(saved).write_canonical();
        total = total.saturating_add(bytes.len());
        if total > abi::MAX_STACK_BYTES {
            return;
        }
        planned.push((child, callback, bytes));
    }
    if planned.is_empty() {
        return;
    }
    let world = player.world();
    let entity: &dyn EntityBase = player;
    for (child, callback, bytes) in planned {
        if player.get_entity().is_removed()
            || !std::ptr::eq(world.as_ref(), player.world().as_ref())
            || !crate::player_transactions::same(&owner, &inventory.get_slot(slot))
        {
            return;
        }
        // SAFETY: these are immutable actual native child bytes and the live
        // wearer. The separately opted-in observer receives no virtual slot.
        unsafe {
            callback(
                ptr::from_ref(world.as_ref()).cast(),
                ptr::from_ref(&entity).cast(),
                child.item.registry_key.into(),
                Str::new(&bytes),
                u32::from(child.item_count),
            );
        }
    }
}

fn carried_item_tick(player: &Player, item_id: u16, slot: u8, count: u8) {
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    if let Some((callback, item)) = runtime
        .carried_item_ticks
        .get(&item_id)
        .zip(Item::from_id(item_id))
    {
        // Only the exact accepted physical compare_equipped within this
        // actual carried-item callback may renew a negotiated worn owner.
        // Release the scope before dispatching the independent nested observer.
        let _owner_tick = crate::inventory_menu::worn_cargo_session::owner_tick_scope(
            player, item.id, slot, count,
        );
        let world = player.world();
        let entity: &dyn EntityBase = player;
        // SAFETY: the world, entity reference and item ID are live through the callback.
        unsafe {
            callback(
                ptr::from_ref(world.as_ref()).cast(),
                ptr::from_ref(&entity).cast(),
                item.registry_key.into(),
                u32::from(slot),
                u32::from(count),
            );
        };
    }
    observe_nested_wearer(runtime, player, item_id, slot, count);
}

#[test]
fn nested_wearer_children_are_bounded_unique_and_release_ordered() -> Result<(), &'static str> {
    use pumpkin_data::data_component_impl::ContainerImpl;
    let stone = ItemStack::new(3, &Item::STONE);
    let dirt = ItemStack::new(2, &Item::DIRT);
    let mut container = ContainerImpl {
        items: vec![(5, stone.clone()), (1, dirt)],
    };
    let children = nested_wearer_children(&container, 27).ok_or("valid nested children")?;
    assert_eq!(children.len(), 2);
    assert_eq!(children[0].item.id, Item::DIRT.id);
    assert_eq!(children[0].item_count, 2);
    assert_eq!(children[1].item.id, Item::STONE.id);
    container.items.push((1, stone.clone()));
    assert!(nested_wearer_children(&container, 27).is_none());
    let _ = container.items.pop();
    container.items.push((27, stone));
    assert!(nested_wearer_children(&container, 27).is_none());
    Ok(())
}

pub fn dispenser_callback(item: u16) -> Option<abi::DispenseItemFn> {
    match RUNTIME.get()?.dispenser_actions.get(&item).copied()? {
        DispenserAction::Legacy(callback) => Some(callback),
        DispenserAction::RestoreMob(_) => None,
    }
}

pub fn dispenser_mob_callback(item: u16) -> Option<abi::DispenseMobFn> {
    match RUNTIME.get()?.dispenser_actions.get(&item).copied()? {
        DispenserAction::Legacy(_) => None,
        DispenserAction::RestoreMob(callback) => Some(callback),
    }
}

unsafe extern "C" fn item_durability(reg: Reg, item: Str, max_damage: u16) -> i32 {
    if RUNTIME.get().is_some() || max_damage == 0 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar and item ID are borrowed for this call.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    let Some(definition) = staging
        .content_items
        .iter_mut()
        .find(|definition| definition.id == item)
    else {
        return code::INVALID_DEFINITION;
    };
    if definition.max_damage.is_some()
        || definition.components.iter().any(|(id, _)| {
            matches!(
                id,
                DataComponent::MaxStackSize | DataComponent::MaxDamage | DataComponent::Damage
            )
        })
    {
        return code::DUPLICATE_ID;
    }
    definition.max_damage = Some(max_damage);
    code::OK
}

unsafe extern "C" fn crafting_remainder(reg: Reg, item: Str, remainder: Str) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration and identifiers are borrowed for this call.
    let (staging, item, remainder) = unsafe { (native::staging(reg), item.str(), remainder.str()) };
    if !remainder.contains(':') || !known_item(staging, remainder) {
        return code::INVALID_DEFINITION;
    }
    let Some(definition) = staging_item_mut(staging, item) else {
        return code::INVALID_DEFINITION;
    };
    if definition.crafting_remainder.is_some() {
        return code::DUPLICATE_ID;
    }
    definition.crafting_remainder = Some(remainder.into());
    code::OK
}

unsafe extern "C" fn item_gauge(
    reg: Reg,
    item: Str,
    definition: *const abi::ItemGaugeDefinition,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the definition and strings are borrowed by the registration call.
    let Some(definition) = (unsafe { definition.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    if definition.data_key.len > 128 || definition.unit.len > 16 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the borrowed strings remain live.
    let (staging, item, key, unit) = unsafe {
        (
            native::staging(reg),
            item.str(),
            definition.data_key.str(),
            definition.unit.str(),
        )
    };
    let gauge = content_pack::ItemGauge {
        data_key: key.into(),
        capacity: definition.capacity,
        bar_color: definition.bar_color,
        text_color: definition.text_color,
        unit: unit.into(),
        wear: None,
    };
    stage_item_gauge(staging, item, gauge)
}

unsafe extern "C" fn item_wear_gauge(
    reg: Reg,
    item: Str,
    definition: *const abi::ItemWearGaugeDefinition,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the definition and strings are borrowed by the registration call.
    let Some(definition) = (unsafe { definition.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    if definition.data_key.len > 128 || definition.prefix.len > 32 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the staging state and borrowed strings remain live for this call.
    let (staging, item, key, prefix) = unsafe {
        (
            native::staging(reg),
            item.str(),
            definition.data_key.str(),
            definition.prefix.str(),
        )
    };
    stage_item_gauge(
        staging,
        item,
        content_pack::ItemGauge {
            data_key: key.into(),
            capacity: definition.capacity,
            bar_color: 0,
            text_color: 0,
            unit: String::new(),
            wear: Some(content_pack::ItemWear {
                prefix: prefix.into(),
                offset: definition.offset,
            }),
        },
    )
}

fn stage_item_gauge(
    staging: &mut crate::Staging<'_>,
    item: &str,
    gauge: content_pack::ItemGauge,
) -> i32 {
    if item.starts_with("minecraft:") || !gauge.valid() {
        return code::INVALID_DEFINITION;
    }
    let Some(entry) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item)
    else {
        return code::INVALID_DEFINITION;
    };
    if entry.gauge.is_some() || entry.energy_gauge.is_some() {
        return code::DUPLICATE_ID;
    }
    entry.gauge = Some(gauge);
    code::OK
}

unsafe extern "C" fn item_energy_gauge(
    reg: Reg,
    item: Str,
    definition: *const abi::ItemEnergyGaugeDefinition,
) -> i32 {
    if RUNTIME.get().is_some() || item.ptr.is_null() || !(1..=256).contains(&item.len) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the required descriptor is borrowed from the caller.
    let Some(definition) = (unsafe { definition.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    if definition.data_key.ptr.is_null()
        || !(1..=128).contains(&definition.data_key.len)
        || definition.tooltip_key.len > 128
        || (definition.tooltip_key.len != 0 && definition.tooltip_key.ptr.is_null())
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: checked lengths and pointers borrow strings for this call; validate UTF-8.
    let (staging, item, key, tooltip) = unsafe {
        (
            native::staging(reg),
            std::str::from_utf8(item.bytes()),
            std::str::from_utf8(definition.data_key.bytes()),
            std::str::from_utf8(definition.tooltip_key.bytes()),
        )
    };
    let (Ok(item), Ok(key), Ok(tooltip)) = (item, key, tooltip) else {
        return code::INVALID_DEFINITION;
    };
    let gauge = content_pack::ItemEnergyGauge {
        data_key: key.into(),
        capacity: definition.capacity,
        tooltip_key: tooltip.into(),
    };
    if item.starts_with("minecraft:") || !gauge.valid() {
        return code::INVALID_DEFINITION;
    }
    let Some(entry) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item)
    else {
        return code::INVALID_DEFINITION;
    };
    if entry.gauge.is_some() || entry.energy_gauge.is_some() {
        return code::DUPLICATE_ID;
    }
    entry.energy_gauge = Some(gauge);
    code::OK
}

unsafe extern "C" fn bind_arrow_ammo(
    reg: Reg,
    item: Str,
    velocity_multiplier: f32,
    water_inertia: f64,
    after_hurt: abi::ArrowHurtFn,
) -> i32 {
    if !velocity_multiplier.is_finite()
        || velocity_multiplier <= 0.0
        || !(0.0..=1.0).contains(&water_inertia)
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the host owns staging and the item id is borrowed for this call.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    let Some(entry) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item && entry.carrier == &Item::ARROW)
    else {
        return code::INVALID_DEFINITION;
    };
    if entry.arrow.is_some() {
        return code::DUPLICATE_ID;
    }
    entry.arrow = Some(ArrowRegistration {
        velocity_multiplier,
        water_inertia,
        after_hurt,
        lifecycle: None,
        post_hit: None,
    });
    code::OK
}

pub unsafe extern "C" fn bind_arrow_lifecycle(
    reg: Reg,
    item: Str,
    tick: abi::ArrowTickFn,
    impact: abi::ArrowImpactFn,
) -> i32 {
    // SAFETY: the host owns staging and the item id is borrowed.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    let Some(arrow) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item)
        .and_then(|entry| entry.arrow.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    if arrow.lifecycle.is_some() {
        return code::DUPLICATE_ID;
    }
    arrow.lifecycle = Some((tick, impact));
    code::OK
}

unsafe extern "C" fn bind_arrow_post_hit(
    reg: Reg,
    item: Str,
    callback: abi::ArrowPostHitFn,
) -> i32 {
    // SAFETY: staging and item are borrowed for registration.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    let Some(arrow) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item)
        .and_then(|entry| entry.arrow.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    if arrow.post_hit.is_some() {
        return code::DUPLICATE_ID;
    }
    arrow.post_hit = Some(callback);
    code::OK
}

fn install_arrow_ammo(bindings: Vec<(String, ArrowRegistration)>) -> io::Result<()> {
    if bindings.is_empty() {
        return Ok(());
    }
    let mut ammo = HashMap::new();
    for (name, definition) in bindings {
        let item = Item::from_registry_key(&name)
            .ok_or_else(|| io::Error::other("arrow ammunition missing after registration"))?;
        ammo.insert(
            item.id,
            CustomArrowAmmo {
                velocity_multiplier: definition.velocity_multiplier,
                water_inertia: definition.water_inertia,
                after_hurt: Box::new(move |target| {
                    // SAFETY: the library stays loaded and the id and target are borrowed for the call.
                    unsafe {
                        (definition.after_hurt)(
                            Str::from(item.registry_key),
                            ptr::from_ref(&target).cast(),
                        );
                    }
                }),
                tick: definition.lifecycle.map(|(tick, _)| {
                    Box::new(move |arrow: &dyn EntityBase, impacted| {
                        let world = arrow.get_entity().world.load();
                        // SAFETY: all handles are borrowed for the synchronous callback.
                        unsafe {
                            tick(
                                ptr::from_ref(world.as_ref()).cast(),
                                ptr::from_ref(&arrow).cast(),
                                impacted,
                            );
                        };
                    })
                        as Box<pumpkin_core::entity::projectile::arrow::ArrowTick>
                }),
                before_impact: definition.lifecycle.map(|(_, impact)| {
                    Box::new(
                        move |arrow: &dyn EntityBase, target: Option<&dyn EntityBase>| {
                            let world = arrow.get_entity().world.load();
                            let target_raw = target
                                .as_ref()
                                .map_or(ptr::null(), |target| ptr::from_ref(target).cast());
                            // SAFETY: all handles are borrowed for the synchronous callback.
                            unsafe {
                                impact(
                                    ptr::from_ref(world.as_ref()).cast(),
                                    ptr::from_ref(&arrow).cast(),
                                    target_raw,
                                )
                            }
                        },
                    )
                        as Box<pumpkin_core::entity::projectile::arrow::ArrowImpact>
                }),
                post_hit: definition.post_hit.map(|callback| {
                    Box::new(
                        move |target: &dyn EntityBase, base_damage, breathes_underwater| {
                            // SAFETY: target and the registered item identifier live for this call.
                            let effects = unsafe {
                                callback(
                                    Str::from(item.registry_key),
                                    ptr::from_ref(&target).cast(),
                                    base_damage,
                                    breathes_underwater,
                                )
                            };
                            (effects.bonus_damage, effects.blocking_item_damage)
                        },
                    )
                        as Box<pumpkin_core::entity::projectile::arrow::ArrowPostHit>
                }),
            },
        );
    }
    if !install_custom_arrow_ammo(ammo) {
        return Err(io::Error::other("arrow ammunition hooks already installed"));
    }
    Ok(())
}

unsafe extern "C" fn bind_fish_bucket(reg: Reg, item: Str, mob: Str) -> i32 {
    // SAFETY: the registration and identifiers are borrowed by the host.
    let (staging, item, mob) = unsafe { (native::staging(reg), item.str(), mob.str()) };
    stage_fish_buckets(
        staging,
        &[item],
        mob,
        &Item::COD_BUCKET,
        "minecraft:water_bucket",
        None,
    )
}

unsafe extern "C" fn bind_lava_fish_bucket(reg: Reg, item: Str, mob: Str) -> i32 {
    // SAFETY: the registration and identifiers are borrowed by the host.
    let (staging, item, mob) = unsafe { (native::staging(reg), item.str(), mob.str()) };
    stage_fish_buckets(
        staging,
        &[item],
        mob,
        &Item::LAVA_BUCKET,
        "minecraft:lava_bucket",
        None,
    )
}

unsafe extern "C" fn bind_native_fish_bucket(
    reg: Reg,
    items: *const Str,
    count: usize,
    mob: Str,
    fluid_bucket: Str,
    variant_key: Str,
) -> i32 {
    if !(1..=256).contains(&count) || items.is_null() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the mod lends the registration, item array and identifiers for the call.
    let (staging, items, mob, bucket, key) = unsafe {
        (
            native::staging(reg),
            std::slice::from_raw_parts(items, count),
            mob.str(),
            fluid_bucket.str(),
            variant_key.str(),
        )
    };
    let (variant, carrier) = if count == 1 && key.is_empty() {
        (None, &Item::COD_BUCKET)
    } else if count > 1 && key.len() <= abi::MAX_ENTITY_DATA_KEY && fish_data_key(mob, key) {
        (Some(key), &Item::TROPICAL_FISH_BUCKET)
    } else {
        return code::INVALID_DEFINITION;
    };
    if !staging.content_items.iter().any(|entry| {
        entry.id == bucket
            && entry
                .fluid_pair
                .as_ref()
                .is_some_and(|pair| pair.native.is_some())
    }) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: each string borrows from the mod for the duration of registration.
    let ids: Vec<_> = items.iter().map(|item| unsafe { item.str() }).collect();
    stage_fish_buckets(staging, &ids, mob, carrier, bucket, variant)
}

fn fish_data_key(mob: &str, key: &str) -> bool {
    key.len() <= 128
        && crate::valid_resource_id(key)
        && mob.split_once(':').map(|pair| pair.0) == key.split_once(':').map(|pair| pair.0)
}

unsafe extern "C" fn preserve_fish_bucket_data(
    reg: Reg,
    item: Str,
    key: Str,
    restore: unsafe extern "C" fn(abi::EntityRef, Str),
) -> i32 {
    // SAFETY: the host owns staging and borrows both identifiers for the call.
    let (staging, item, key) = unsafe { (native::staging(reg), item.str(), key.str()) };
    let Some(entry) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item)
        .and_then(|entry| entry.fish_bucket.as_mut())
        .filter(|binding| {
            fish_data_key(&binding.mob, key)
                && binding
                    .variant
                    .as_ref()
                    .is_none_or(|(variant_key, _)| variant_key != key)
        })
    else {
        return code::INVALID_DEFINITION;
    };

    if entry.data.is_some() {
        return code::DUPLICATE_ID;
    }
    entry.data = Some(FishBucketData {
        key: key.to_owned(),
        restore,
    });
    code::OK
}

unsafe extern "C" fn retain_fish_bucket_main_hand(reg: Reg, item: Str, item_tag: Str) -> i32 {
    // SAFETY: the host owns this staging call and borrows its IDs.
    let (staging, item, tag) = unsafe { (native::staging(reg), item.str(), item_tag.str()) };
    if tag.len() > 256 || !crate::valid_resource_id(tag) {
        return code::INVALID_DEFINITION;
    }
    let Some(binding) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item)
        .and_then(|entry| entry.fish_bucket.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    if binding.main_hand_tag.is_some() {
        return code::DUPLICATE_ID;
    }
    binding.main_hand_tag = Some(tag.to_owned());
    code::OK
}

fn stage_fish_buckets(
    staging: &mut crate::Staging<'_>,
    items: &[&str],
    mob: &str,
    carrier: &Item,
    fluid_bucket: &str,
    variant_key: Option<&str>,
) -> i32 {
    if !crate::mobs::staged_fish(&staging.mobs, mob) {
        return code::INVALID_DEFINITION;
    }
    if staging.content_items.iter().any(|entry| {
        entry
            .fish_bucket
            .as_ref()
            .is_some_and(|binding| binding.mob == mob)
    }) {
        return code::DUPLICATE_ID;
    }
    // Validate the whole family before staging any of its items.
    let mut indices = Vec::with_capacity(items.len());
    for &id in items {
        let Some(index) = staging.content_items.iter().position(|entry| {
            entry.id == id && entry.carrier == carrier && entry.fluid_pair.is_none()
        }) else {
            return code::INVALID_DEFINITION;
        };
        if staging.content_items[index].fish_bucket.is_some() || indices.contains(&index) {
            return code::DUPLICATE_ID;
        }
        indices.push(index);
    }
    for (ordinal, index) in indices.into_iter().enumerate() {
        staging.content_items[index].fish_bucket = Some(FishBucketBinding {
            mob: mob.to_owned(),
            fluid_bucket: fluid_bucket.to_owned(),
            variant: variant_key.map(|key| (key.to_owned(), ordinal as i32)),
            data: None,
            main_hand_tag: None,
        });
    }
    code::OK
}

#[derive(Debug)]
struct NativeFluid {
    block: String,
    still_texture: String,
    flow_texture: String,
    properties: abi::NativeFluidPropertiesV2,
    vaporize: Option<abi::FluidBucketVaporizeFn>,
    placement: Option<abi::NativeFluidPlacementFn>,
    reactions: Vec<ResidentFluidReaction>,
    after_fluid_update: Option<abi::FluidResidentAfterUpdate>,
}

#[derive(Debug)]
struct ResidentFluidReaction {
    resident: String,
    neighbor: String,
    source_product: String,
    flowing_product: String,
}

struct ResidentFluidProducts {
    source: BlockStateId,
    flowing: BlockStateId,
}

#[derive(Default)]
struct ResidentFluidReactions {
    products: HashMap<u16, HashMap<u16, ResidentFluidProducts>>,
    after_update: HashMap<u16, abi::FluidResidentAfterUpdate>,
}

#[derive(Debug)]
struct FluidIdentity {
    source: String,
    flowing: String,
    bucket: String,
    native: Option<NativeFluid>,
}

impl FluidIdentity {
    fn new(source: &str, flowing: &str, bucket: &str) -> Option<Self> {
        let (namespace, _) = bucket.split_once(':')?;
        if source == flowing
            || ![source, flowing, bucket].into_iter().all(crate::valid_id)
            || ![source, flowing]
                .into_iter()
                .all(|id| id.split_once(':').is_some_and(|(ns, _)| ns == namespace))
        {
            return None;
        }
        Some(Self {
            source: source.into(),
            flowing: flowing.into(),
            bucket: bucket.into(),
            native: None,
        })
    }

    fn matches(&self, id: &str, by_bucket: bool) -> bool {
        if by_bucket {
            self.bucket == id
        } else {
            self.source == id || self.flowing == id
        }
    }

    fn conflicts(&self, other: &Self) -> bool {
        self.matches(&other.source, false)
            || self.matches(&other.flowing, false)
            || self.matches(&other.bucket, true)
    }
}

static FLUID_IDENTITIES: OnceLock<Vec<FluidIdentity>> = OnceLock::new();

pub static FLUID_REACTIONS: abi::FluidReactionsV2 = abi::FluidReactionsV2 {
    base: abi::FluidReactionsV1 {
        size: size_of::<abi::FluidReactionsV2>(),
        register: register_fluid_reaction,
        after_update: register_after_fluid_update,
    },
    register_by_state: register_fluid_reaction_by_state,
};

unsafe extern "C" fn register_fluid_reaction(
    reg: Reg,
    resident: Str,
    neighbor: Str,
    product: Str,
) -> i32 {
    // SAFETY: the staging registrar and the three names live through forwarding.
    unsafe { register_fluid_reaction_by_state(reg, resident, neighbor, product, product) }
}

unsafe extern "C" fn register_fluid_reaction_by_state(
    reg: Reg,
    resident: Str,
    neighbor: Str,
    source_product: Str,
    flowing_product: Str,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: definition and registrar are borrowed for the complete call.
    let (staging, resident, neighbor, source_product, flowing_product) = unsafe {
        (
            native::staging(reg),
            resident.str(),
            neighbor.str(),
            source_product.str(),
            flowing_product.str(),
        )
    };
    let native = |key: &str| {
        staging.content_items.iter().position(|item| {
            item.fluid_pair
                .as_ref()
                .is_some_and(|pair| pair.native.is_some() && pair.source == key)
        })
    };
    let (a, b) = (native(resident), native(neighbor));
    let vanilla_family = |key| matches!(key, "minecraft:water" | "minecraft:lava");
    let Some(owner) = a.or(b).filter(|_| {
        resident != neighbor
            && (a.is_some() || vanilla_family(resident))
            && (b.is_some() || vanilla_family(neighbor))
            && [source_product, flowing_product]
                .into_iter()
                .all(|product| {
                    staging.content.iter().any(|block| block.id == product)
                        || Block::from_registry_key(product).is_some()
                })
    }) else {
        return code::INVALID_DEFINITION;
    };
    let Some(native) = staging.content_items[owner]
        .fluid_pair
        .as_mut()
        .and_then(|pair| pair.native.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    if native
        .reactions
        .iter()
        .any(|entry| entry.resident == resident && entry.neighbor == neighbor)
    {
        return code::DUPLICATE_ID;
    }
    native.reactions.push(ResidentFluidReaction {
        resident: resident.into(),
        neighbor: neighbor.into(),
        source_product: source_product.into(),
        flowing_product: flowing_product.into(),
    });
    code::OK
}

unsafe extern "C" fn register_after_fluid_update(
    reg: Reg,
    source: Str,
    after: abi::FluidResidentAfterUpdate,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: definition and registrar are borrowed through the call.
    let (staging, source) = unsafe { (native::staging(reg), source.str()) };
    let Some(native) = staging
        .content_items
        .iter_mut()
        .filter_map(|item| item.fluid_pair.as_mut())
        .find(|pair| pair.source == source)
        .and_then(|pair| pair.native.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    if native.after_fluid_update.is_some() {
        return code::DUPLICATE_ID;
    }
    native.after_fluid_update = Some(after);
    code::OK
}

pub unsafe extern "C" fn register_fluid_pair(
    reg: Reg,
    source: Str,
    flowing: Str,
    bucket: Str,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar and identifiers are borrowed for this call.
    let (staging, source, flowing, bucket) = unsafe {
        (
            native::staging(reg),
            source.str(),
            flowing.str(),
            bucket.str(),
        )
    };
    let Some(pair) = FluidIdentity::new(source, flowing, bucket) else {
        return code::INVALID_DEFINITION;
    };
    let index = match fluid_pair_item(staging, &pair) {
        Ok(index) => index,
        Err(code) => return code,
    };
    staging.content_items[index].fluid_pair = Some(pair);
    code::OK
}

fn fluid_pair_item(staging: &crate::Staging<'_>, pair: &FluidIdentity) -> Result<usize, i32> {
    let pending = lock(&PENDING);
    if staging
        .content_items
        .iter()
        .chain(pending.items.iter().map(|(_, item)| item))
        .filter_map(|item| item.fluid_pair.as_ref())
        .any(|other| other.conflicts(pair))
    {
        return Err(code::DUPLICATE_ID);
    }
    staging
        .content_items
        .iter()
        .position(|item| item.id == pair.bucket && item.fish_bucket.is_none())
        .ok_or(code::INVALID_DEFINITION)
}

pub unsafe extern "C" fn register_native_fluid(
    reg: Reg,
    def: *const abi::NativeFluidDefinition,
) -> i32 {
    // SAFETY: the complete definition is borrowed for this registration call.
    let Some(def) = (unsafe { def.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: all strings belong to the live definition.
    let (source, flowing, block, bucket, still, flow) = unsafe {
        (
            def.source.str(),
            def.flowing.str(),
            def.block.str(),
            def.bucket.str(),
            def.still_texture.str(),
            def.flow_texture.str(),
        )
    };
    let properties = abi::NativeFluidPropertiesV2 {
        base: def.properties,
        // V1 fluids behaved like water for swimming and fall-distance reset, but never drowned
        // entities. Preserve that behavior when the V2 metadata is synthesized for old mods.
        fall_distance_modifier: 0.0,
        ..abi::NativeFluidPropertiesV2::default()
    };
    // SAFETY: the registrar and definition strings remain live for the helper call.
    unsafe {
        register_native_fluid_inner(
            reg, source, flowing, block, bucket, still, flow, properties, None,
        )
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "shared by the v1 and v2 registration entry points"
)]
unsafe fn register_native_fluid_inner(
    reg: Reg,
    source: &str,
    flowing: &str,
    block: &str,
    bucket: &str,
    still: &str,
    flow: &str,
    properties: abi::NativeFluidPropertiesV2,
    placement: Option<abi::NativeFluidPlacementFn>,
) -> i32 {
    // SAFETY: the registrar is valid for the duration of this synchronous registration call.
    let staging = unsafe { native::staging(reg) };
    let Some(mut pair) = FluidIdentity::new(source, flowing, bucket) else {
        return code::INVALID_DEFINITION;
    };
    if !crate::valid_id(block)
        || !content_pack::valid_model(block)
        || block.split_once(':').map(|(namespace, _)| namespace)
            != bucket.split_once(':').map(|(namespace, _)| namespace)
        || ![still, flow]
            .into_iter()
            .all(|texture| !texture.is_empty() && content_pack::valid_model(texture))
        || !properties.base.blast_resistance.is_finite()
        || properties.base.blast_resistance < 0.0
        || properties.base.tint_rgb > 0xffffff
        || properties.base.tick_delay == 0
        || !(1..=8).contains(&properties.base.level_decrease)
        || properties.base.slope_find_distance > content::MAX_REGISTERED_SLOPE_DISTANCE
    {
        return code::INVALID_DEFINITION;
    }
    let index = match fluid_pair_item(staging, &pair) {
        Ok(index) => index,
        Err(code) => return code,
    };
    let item = &staging.content_items[index];
    if item.max_damage.is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the previous staging borrow ended and all block definition data is live.
    let result = unsafe { stage_liquid_block(reg, block, properties) };
    if result != code::OK {
        return result;
    }
    pair.native = Some(NativeFluid {
        block: block.into(),
        still_texture: still.into(),
        flow_texture: flow.into(),
        properties,
        vaporize: None,
        placement,
        reactions: Vec::new(),
        after_fluid_update: None,
    });
    // SAFETY: the liquid block was staged without changing the item array.
    let item = &mut unsafe { native::staging(reg) }.content_items[index];
    item.carrier = &Item::WATER_BUCKET;
    item.components
        .retain(|(kind, _)| *kind != DataComponent::MaxStackSize);
    item.components.push((
        DataComponent::MaxStackSize,
        Box::new(MaxStackSizeImpl { size: 1 }),
    ));
    item.fluid_pair = Some(pair);
    code::OK
}

pub unsafe extern "C" fn set_fluid_bucket_vaporize(
    reg: Reg,
    bucket: Str,
    callback: abi::FluidBucketVaporizeFn,
) -> i32 {
    // SAFETY: the registrar and bucket id are borrowed for this staging call.
    let (staging, bucket) = unsafe { (native::staging(reg), bucket.str()) };
    let Some(fluid) = staging
        .content_items
        .iter_mut()
        .find(|item| item.id == bucket)
        .and_then(|item| item.fluid_pair.as_mut())
        .and_then(|pair| pair.native.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    // A fluid uses either the bucket callback or a v2 placement callback, not both.
    if fluid.vaporize.is_some() || fluid.placement.is_some() {
        return code::INVALID_DEFINITION;
    }
    fluid.vaporize = Some(callback);
    code::OK
}

pub fn fluid_bucket_vaporize(bucket: &str) -> Option<abi::FluidBucketVaporizeFn> {
    fluid_identity_by(bucket, true)?.native.as_ref()?.vaporize
}

pub unsafe extern "C" fn register_native_fluid_v2(
    reg: Reg,
    def: *const abi::NativeFluidDefinitionV2,
) -> i32 {
    // SAFETY: the complete definition is borrowed for this registration call.
    let Some(def) = (unsafe { def.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    let properties = def.properties;
    if properties.light_level > 15
        || !properties.fall_distance_modifier.is_finite()
        || !(0.0..=1.0).contains(&properties.fall_distance_modifier)
        || (properties.experience_vaporize_on_placement && def.placement.is_none())
    {
        return code::INVALID_DEFINITION;
    }
    let legacy = abi::NativeFluidDefinition {
        source: def.source,
        flowing: def.flowing,
        block: def.block,
        bucket: def.bucket,
        still_texture: def.still_texture,
        flow_texture: def.flow_texture,
        properties: properties.base,
    };
    // SAFETY: the complete definition is borrowed for this registration call.
    let (source, flowing, block, bucket, still, flow) = unsafe {
        (
            legacy.source.str(),
            legacy.flowing.str(),
            legacy.block.str(),
            legacy.bucket.str(),
            legacy.still_texture.str(),
            legacy.flow_texture.str(),
        )
    };
    // SAFETY: the registrar and definition strings remain live for the helper call.
    unsafe {
        register_native_fluid_inner(
            reg,
            source,
            flowing,
            block,
            bucket,
            still,
            flow,
            properties,
            def.placement,
        )
    }
}

unsafe fn stage_liquid_block(
    reg: Reg,
    block: &str,
    properties: abi::NativeFluidPropertiesV2,
) -> i32 {
    let selectors = std::array::from_fn::<_, 16, _>(|level| format!("level={level}"));
    let templates = selectors
        .each_ref()
        .map(|selector| format!("minecraft:water[{selector}]"));
    let models = std::array::from_fn::<_, 16, _>(|level| content_pack::fluid_model(block, level));
    let states = std::array::from_fn::<_, 16, _>(|level| abi::StateDefinition {
        properties: selectors[level].as_str().into(),
        physical: templates[level].as_str().into(),
        model: models[level].as_str().into(),
        rotating_model: abi::Str::EMPTY,
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: ptr::null(),
        shape_count: 0,
    });
    let definition = abi::ContentBlockDefinition {
        id: block.into(),
        display_name: block.into(),
        entity: abi::Str::EMPTY,
        item_model: abi::Str::EMPTY,
        states: states.as_ptr(),
        count: states.len(),
        on_place: None,
    };
    // SAFETY: all parts of this definition live for the staging call.
    let result = unsafe { add_block(reg, &raw const definition) };
    if result != code::OK {
        return result;
    }
    // SAFETY: add_block just staged the liquid block in this same registration.
    let Some(block) = (unsafe { native::staging(reg) }).content.last_mut() else {
        return code::INVALID_DEFINITION;
    };
    block.entity.clear();
    block.default_entity = false;
    block.item_alias = Some(String::new());
    let template = Block::WATER.default_state;
    block.physics = Some(content::BlockPhysics {
        hardness: template.hardness,
        blast_resistance: properties.base.blast_resistance,
        tool_required: false,
        sound_type: template.sound_type,
    });
    block.model_tints.insert(
        0,
        content_pack::ModelTint {
            kind: 0,
            rgb: properties.base.tint_rgb,
            item_rgb: properties.base.tint_rgb,
            position_noise: None,
        },
    );
    for state in &mut block.states {
        state.visual.glass_render = Some(content_pack::GlassRender::Fluid);
        state.outline_shape = Some(Vec::new());
        state.luminance = Some(properties.light_level);
    }
    code::OK
}

pub unsafe extern "C" fn native_fluid_definition(
    id: Str,
    properties: *mut abi::NativeFluidProperties,
    out: Sink,
) -> bool {
    if properties.is_null() {
        return false;
    }
    // SAFETY: the fluid name is borrowed for this call.
    let id = unsafe { id.str() };
    let Some(native) = fluid_identity_by(id, false).and_then(|pair| pair.native.as_ref()) else {
        return false;
    };
    // SAFETY: the caller supplies a writable properties record for this call.
    unsafe { properties.write(native.properties.base) };
    for (key, value) in [
        (0, &native.block),
        (1, &native.still_texture),
        (2, &native.flow_texture),
    ] {
        // SAFETY: the sink and string are borrowed for this synchronous call.
        unsafe { (out.put)(out.ctx, key, Str::from(value.as_str())) };
    }
    true
}

pub unsafe extern "C" fn native_fluid_definition_v2(
    id: Str,
    properties: *mut abi::NativeFluidPropertiesV2,
    out: Sink,
) -> bool {
    if properties.is_null() {
        return false;
    }
    // SAFETY: the fluid name is borrowed for this call.
    let id = unsafe { id.str() };
    let Some(native) = fluid_identity_by(id, false).and_then(|pair| pair.native.as_ref()) else {
        return false;
    };
    // SAFETY: the caller supplies a writable properties record for this call.
    unsafe { properties.write(native.properties) };
    for (key, value) in [
        (0, &native.block),
        (1, &native.still_texture),
        (2, &native.flow_texture),
    ] {
        // SAFETY: the sink and string are borrowed for this synchronous call.
        unsafe { (out.put)(out.ctx, key, Str::from(value.as_str())) };
    }
    true
}

pub fn filled_source_bucket(fluid: &str) -> Option<&'static Item> {
    match fluid {
        "minecraft:water" => Some(&Item::WATER_BUCKET),
        "minecraft:lava" => Some(&Item::LAVA_BUCKET),
        _ => {
            let pair = fluid_identity_by(fluid, false)?;
            (pair.source == fluid && !pair.bucket.is_empty())
                .then(|| Item::from_registry_key(&pair.bucket))
                .flatten()
        }
    }
}

/// A released native source with a registered ordinary bucket and no special
/// placement callback. Those that vaporize, award effects, or place residue
/// cannot use an archive operation that commits just one plain source.
pub fn plain_registered_bucket_source(id: &str) -> Option<&'static Fluid> {
    let pair = fluid_identity_by(id, false)?;
    let native = pair.native.as_ref()?;
    if id != pair.source || native.placement.is_some() {
        return None;
    }
    let _bucket = filled_source_bucket(id)?;
    Fluid::from_registry_key(id)
}

fn fluid_identity_by(id: &str, by_bucket: bool) -> Option<&'static FluidIdentity> {
    FLUID_IDENTITIES
        .get()?
        .iter()
        .find(|pair| pair.matches(id, by_bucket))
}

fn native_fluid_placement(
    fluid: &'static Fluid,
    pos: BlockPos,
    amount: u32,
    source: pumpkin_core::item::items::bucket::NativeFluidPlacementSource,
    player: Option<&Player>,
) -> pumpkin_core::item::items::bucket::NativeFluidPlacementPlan {
    use pumpkin_core::item::items::bucket::{
        NativeFluidPlacementAction as Action, NativeFluidPlacementPlan as Plan,
    };
    let place = || Plan {
        action: Action::Place,
        accepted: 0,
        experience: 0,
        sound: None,
        volume: 0.0,
        pitch: 0.0,
    };
    let refuse = || Plan {
        action: Action::Refuse,
        ..place()
    };
    let Some(native) = fluid_identity_by(fluid.name, false).and_then(|pair| pair.native.as_ref())
    else {
        return place();
    };
    let Some(callback) = native.placement else {
        return if native.properties.experience_vaporize_on_placement {
            refuse()
        } else {
            place()
        };
    };
    let source = match source {
        pumpkin_core::item::items::bucket::NativeFluidPlacementSource::PlayerBucket => {
            abi::NATIVE_FLUID_SOURCE_PLAYER_BUCKET
        }
        pumpkin_core::item::items::bucket::NativeFluidPlacementSource::Dispenser => {
            abi::NATIVE_FLUID_SOURCE_DISPENSER
        }
        pumpkin_core::item::items::bucket::NativeFluidPlacementSource::Api => {
            abi::NATIVE_FLUID_SOURCE_API
        }
    };
    let position = abi::Pos {
        x: pos.0.x,
        y: pos.0.y,
        z: pos.0.z,
    };
    let player = abi::PlayerRef(player.map_or(ptr::null(), |player| ptr::from_ref(player).cast()));
    let invoke = || {
        let mut raw = abi::NativeFluidPlacementPlan::default();
        // SAFETY: the callback, output and borrowed identifiers remain live for this call.
        if !unsafe {
            callback(
                position,
                Str::from(fluid.name),
                amount,
                source,
                player,
                &raw mut raw,
            )
        } || raw.sound.len > 1024
            || (raw.sound.len != 0 && raw.sound.ptr.is_null())
            || !raw.volume.is_finite()
            || !raw.pitch.is_finite()
        {
            return None;
        }
        // SAFETY: the callback promises its returned sound borrow remains live until this
        // placement callback returns; copy it before invoking the callback again.
        let sound = std::str::from_utf8(unsafe { raw.sound.bytes() }).ok()?;
        let sound = (!sound.is_empty()).then(|| sound.to_owned());
        let (action, accepted) = match raw.action {
            abi::NATIVE_FLUID_PLACE_PASS
                if raw.accepted == 0 && raw.experience == 0 && sound.is_none() =>
            {
                (Action::Place, 0)
            }
            abi::NATIVE_FLUID_PLACE_HANDLED
                if raw.accepted == amount
                    && sound.as_ref().is_none_or(|sound| {
                        crate::valid_resource_id(sound) && raw.volume >= 0.0 && raw.pitch > 0.0
                    }) =>
            {
                (Action::Handled, raw.accepted)
            }
            abi::NATIVE_FLUID_PLACE_REFUSE
                if raw.accepted == 0 && raw.experience == 0 && sound.is_none() =>
            {
                (Action::Refuse, 0)
            }
            _ => return None,
        };
        Some(Plan {
            action,
            accepted,
            experience: raw.experience,
            sound,
            volume: raw.volume,
            pitch: raw.pitch,
        })
    };
    let Some(first) = invoke() else {
        return refuse();
    };
    if invoke().as_ref() != Some(&first) {
        return refuse();
    }
    first
}

pub unsafe extern "C" fn fluid_identity(id: Str, by_bucket: bool, out: Sink) -> bool {
    // SAFETY: the identifier is borrowed for this call.
    let id = unsafe { id.str() };
    let Some(pair) = fluid_identity_by(id, by_bucket) else {
        return false;
    };
    for (key, value) in [(0, &pair.source), (1, &pair.flowing), (2, &pair.bucket)] {
        // SAFETY: the sink and string are borrowed for this synchronous call.
        unsafe { (out.put)(out.ctx, key, Str::from(value.as_str())) };
    }
    true
}

struct FishBucketBinding {
    mob: String,
    fluid_bucket: String,
    variant: Option<(String, i32)>,
    data: Option<FishBucketData>,
    main_hand_tag: Option<String>,
}

#[derive(Default)]
struct FishBucketRegistry {
    by_mob: HashMap<String, FishPickup>,
    by_item: HashMap<u16, FishRelease>,
}

#[derive(Default)]
struct FishPickup {
    key: Option<String>,
    items: BTreeMap<i32, &'static Item>,
}

struct FishRelease {
    mob: String,
    fluid_bucket: &'static Item,
    variant: i32,
    data: Option<FishBucketData>,
    main_hand_tag: Option<String>,
}

struct FishBucketData {
    key: String,
    restore: unsafe extern "C" fn(abi::EntityRef, Str),
}

const FISH_HAND: &str = "moddedmc:retained_main_hand";
const FISH_OWNED: &str = "moddedmc:owned_bucket_data";

fn fish_bucket_allows_hand(stack: &ItemStack, tag: &str) -> bool {
    !stack.is_empty()
        && stack.item_count <= stack.get_max_stack_size()
        && stack.item.is_tagged_with(tag) == Some(true)
}

fn save_fish_bucket_hand(mob: &dyn EntityBase, tag: &str) -> Option<NbtCompound> {
    let stack = mob.get_living_entity()?.held_item_from_equipment();
    if !fish_bucket_allows_hand(&stack, tag) {
        return None;
    }
    let saved = stack.to_nbt()?;
    (Nbt::from(saved.clone()).write_canonical().len() <= abi::MAX_STACK_BYTES).then_some(saved)
}

fn restore_fish_bucket_hand(mob: &dyn EntityBase, tag: &str, saved: &NbtCompound) {
    let Some(living) = mob.get_living_entity() else {
        return;
    };
    if Nbt::from(saved.clone()).write_canonical().len() > abi::MAX_STACK_BYTES {
        return;
    }
    let Some(stack) = ItemStack::read_item_stack(saved).filter(|stack| {
        fish_bucket_allows_hand(stack, tag) && stack.to_nbt().as_ref() == Some(saved)
    }) else {
        return;
    };
    // This new actor is still staged; never overwrite a native hand.
    let mut equipment = lock(&living.entity_equipment);
    let slot = EquipmentSlot::MAIN_HAND;
    if equipment.get(&slot).is_empty() {
        let _ = equipment.put(&slot, stack);
    }
}

impl CustomFishBuckets for FishBucketRegistry {
    fn bucket_for(&self, mob: &dyn EntityBase) -> Option<&'static Item> {
        let pickup = self.by_mob.get(crate::mobs::registered_kind(mob)?)?;
        let variant = pickup
            .key
            .as_ref()
            .and_then(|key| mob.get_entity().get_custom_data(key, "Variant"))
            .and_then(|value| value.extract_int())
            .unwrap_or_default()
            .clamp(0, pickup.items.len() as i32 - 1);
        pickup.items.get(&variant).copied()
    }

    fn contains(&self, item: &Item) -> bool {
        self.by_item.contains_key(&item.id)
    }

    fn is_lava(&self, item: &Item) -> bool {
        self.fluid_bucket(item) == Some(&Item::LAVA_BUCKET)
    }

    fn fluid_bucket(&self, item: &Item) -> Option<&'static Item> {
        self.by_item
            .get(&item.id)
            .map(|release| release.fluid_bucket)
    }

    fn save_state(&self, mob: &dyn EntityBase, item: &Item) -> Option<NbtCompound> {
        let release = self.by_item.get(&item.id)?;
        let owned = release.data.as_ref().and_then(|data| {
            lock(mob.get_entity().custom_data())
                .get_compound(&data.key)
                .cloned()
        });
        let Some(hand) = release
            .main_hand_tag
            .as_deref()
            .and_then(|tag| save_fish_bucket_hand(mob, tag))
        else {
            return owned;
        };
        let mut state = NbtCompound::new();
        if let Some(owned) = owned {
            state.put_compound(FISH_OWNED, owned);
        }
        state.put_compound(FISH_HAND, hand);
        Some(state)
    }

    fn restore_state(&self, mob: &dyn EntityBase, item: &Item, state: &NbtCompound) {
        let Some(release) = self.by_item.get(&item.id) else {
            return;
        };
        let owned = if let (Some(tag), Some(saved)) = (
            release.main_hand_tag.as_deref(),
            state.get_compound(FISH_HAND),
        ) {
            restore_fish_bucket_hand(mob, tag, saved);
            state.get_compound(FISH_OWNED)
        } else {
            // Preserve the legacy direct owner compound when no hand was retained.
            Some(state)
        };
        if let (Some(data), Some(state)) = (release.data.as_ref(), owned)
            && Nbt::from(state.clone()).write_canonical().len() <= abi::MAX_ENTITY_DATA_BYTES
        {
            lock(mob.get_entity().custom_data()).put_compound(&data.key, state.clone());
            // SAFETY: the mob reference and registered key are borrowed for this callback.
            unsafe {
                (data.restore)(
                    (&raw const mob).cast_mut().cast(),
                    Str::from(data.key.as_str()),
                );
            };
        }
    }

    fn create(
        &self,
        item: &Item,
        world: &Arc<World>,
        position: Vector3<f64>,
    ) -> Option<Arc<dyn EntityBase>> {
        let release = self.by_item.get(&item.id)?;
        let mob = crate::mobs::create(&release.mob, world, position)?;
        if let Some(key) = &self.by_mob.get(&release.mob)?.key {
            mob.get_entity()
                .set_custom_data(key, "Variant", NbtTag::Int(release.variant));
        }
        if let Some(air) = crate::mobs::fish_release_air(&release.mob) {
            mob.get_entity().set_air_supply(air);
        }
        Some(mob)
    }
}

unsafe extern "C" fn bind_spawn_egg(reg: Reg, item: Str, mob: Str) -> i32 {
    // SAFETY: the host owns staging and the identifiers are borrowed for this call.
    let (staging, item, mob) = unsafe { (native::staging(reg), item.str(), mob.str()) };
    if !crate::mobs::staged_mob(&staging.mobs, mob) {
        return code::INVALID_DEFINITION;
    }
    let Some(entry) = staging.content_items.iter_mut().find(|entry| {
        entry.id == item && pumpkin_data::entity::entity_from_egg(entry.carrier.id).is_some()
    }) else {
        return code::INVALID_DEFINITION;
    };
    if entry.egg_mob.is_some() {
        return code::DUPLICATE_ID;
    }
    entry.egg_mob = Some(mob.to_owned());
    code::OK
}

unsafe extern "C" fn spawn_egg(raw: WorldRef, pos: Pos, stack: Str) -> bool {
    if stack.len == 0 || stack.ptr.is_null() {
        return false;
    }
    // SAFETY: the caller borrows the world and stack for this call.
    let (Some(world), Some(stack)) = (
        unsafe { world(raw) }.and_then(shared),
        crate::stacks::read_stack(stack),
    ) else {
        return false;
    };
    pumpkin_core::item::items::spawn_egg::spawn_egg_at(&stack, &world, block_pos(pos))
}

struct SpawnEggRegistry(HashMap<u16, String>);

impl CustomSpawnEggs for SpawnEggRegistry {
    fn target(&self, item: &Item) -> Option<CustomEggTarget> {
        crate::mobs::egg_target(self.0.get(&item.id)?)
    }

    fn kind(&self, entity: &dyn EntityBase) -> Option<&'static str> {
        crate::mobs::registered_kind(entity)
    }

    fn create(
        &self,
        kind: &str,
        world: &Arc<World>,
        position: Vector3<f64>,
    ) -> Option<Arc<dyn EntityBase>> {
        crate::mobs::egg_target(kind)?;
        crate::mobs::create(kind, world, position)
    }
}

fn install_spawn_eggs(bindings: Vec<(String, String)>) -> io::Result<()> {
    let mut eggs = HashMap::new();
    for (item, mob) in bindings {
        let item = Item::from_registry_key(&item)
            .ok_or_else(|| io::Error::other("spawn egg missing after registration"))?;
        eggs.insert(item.id, mob);
    }
    if !install_custom_spawn_eggs(Box::new(SpawnEggRegistry(eggs))) {
        return Err(io::Error::other("spawn egg hooks already installed"));
    }
    Ok(())
}

fn install_fish_buckets(bindings: Vec<(String, FishBucketBinding)>) -> io::Result<()> {
    if bindings.is_empty() {
        return Ok(());
    }
    let mut buckets = FishBucketRegistry::default();
    for (item, binding) in bindings {
        let item = Item::from_registry_key(&item)
            .ok_or_else(|| io::Error::other("fish bucket missing after registration"))?;
        let fluid_bucket = Item::from_registry_key(&binding.fluid_bucket)
            .filter(|bucket| {
                **bucket == Item::WATER_BUCKET
                    || **bucket == Item::LAVA_BUCKET
                    || content::fluid_in_bucket(bucket).is_some()
            })
            .ok_or_else(|| io::Error::other("fish capture fluid missing after registration"))?;
        let pickup = buckets.by_mob.entry(binding.mob.clone()).or_default();
        let variant = if let Some((key, ordinal)) = binding.variant {
            pickup.key.get_or_insert(key);
            ordinal
        } else {
            0
        };
        pickup.items.insert(variant, item);
        buckets.by_item.insert(
            item.id,
            FishRelease {
                mob: binding.mob,
                fluid_bucket,
                variant,
                data: binding.data,
                main_hand_tag: binding.main_hand_tag,
            },
        );
    }

    if !install_custom_fish_buckets(Box::new(buckets)) {
        return Err(io::Error::other("fish bucket hooks already installed"));
    }
    Ok(())
}

unsafe extern "C" fn set_block_item_defaults(reg: Reg, id: Str, defaults: Str) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration handle and identifier are borrowed for the call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging_block_mut(staging, id) else {
        return code::INVALID_DEFINITION;
    };
    if block.item_alias.is_some() {
        return code::INVALID_DEFINITION;
    }
    if block.item_components.is_some() {
        return code::DUPLICATE_ID;
    }
    let Some(components) = read_default_components(defaults, &Item::PAPER) else {
        return code::INVALID_DEFINITION;
    };
    block.item_components = Some(components);
    code::OK
}

type DefaultComponents = Vec<(DataComponent, Box<dyn DataComponentImpl>)>;

pub fn read_item_default_patch(
    defaults: Str,
    carrier: &Item,
) -> Option<(DefaultComponents, Vec<DataComponent>)> {
    let mut stack = crate::stacks::read_stack(defaults)?;
    if stack.item_count != 1 || stack.item != carrier {
        return None;
    }
    // The source NBT compound is unordered. Its defaults also go into the hashed creative catalog.
    stack.patch.sort_unstable_by_key(|(id, _)| id.to_id());
    let mut components = Vec::new();
    let mut removals = Vec::new();
    let mut previous = None;
    for (id, value) in stack.patch {
        if id == DataComponent::ItemModel || previous == Some(id) {
            return None;
        }
        previous = Some(id);
        match value {
            Some(value) => components.push((id, value)),
            None => removals.push(id),
        }
    }
    Some((components, removals))
}

fn read_default_components(defaults: Str, carrier: &Item) -> Option<DefaultComponents> {
    let (components, removals) = read_item_default_patch(defaults, carrier)?;
    removals.is_empty().then_some(components)
}

unsafe extern "C" fn add_item_defaults(
    reg: Reg,
    def: *const abi::ContentItemDefinition,
    defaults: Str,
) -> i32 {
    // SAFETY: forward the same borrowed registration arguments.
    unsafe { add_item_defaults_impl(reg, def, defaults, false) }
}

unsafe extern "C" fn add_item_defaults_with_removals(
    reg: Reg,
    def: *const abi::ContentItemDefinition,
    defaults: Str,
) -> i32 {
    // SAFETY: forward the same borrowed registration arguments.
    unsafe { add_item_defaults_impl(reg, def, defaults, true) }
}

unsafe fn add_item_defaults_impl(
    reg: Reg,
    def: *const abi::ContentItemDefinition,
    defaults: Str,
    allow_removals: bool,
) -> i32 {
    // SAFETY: registration and its definition remain live during the call.
    let Some(definition) = (unsafe { def.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the carrier string belongs to the live definition.
    let Some(carrier) = Item::from_registry_key(unsafe { definition.carrier.str() }) else {
        return code::INVALID_DEFINITION;
    };
    let Some((components, removals)) = read_item_default_patch(defaults, carrier) else {
        return code::INVALID_DEFINITION;
    };
    if !allow_removals && !removals.is_empty() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the same borrowed definition and registration are still live.
    let result = unsafe { add_item(reg, def) };
    if result != code::OK {
        return result;
    }
    // SAFETY: add_item successfully staged the definition on this handle.
    if let Some(entry) = unsafe { native::staging(reg) }.content_items.last_mut() {
        entry.components = components;
        entry.removed_components = removals;
    }
    code::OK
}

unsafe extern "C" fn on_tick(reg: Reg, callback: abi::ContentTick) -> i32 {
    // SAFETY: the staging handle is valid only during registration.
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.tick;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

unsafe extern "C" fn on_tick_with_external_nbt(reg: Reg, callback: abi::ContentTick) -> i32 {
    // SAFETY: forward the same live registration and callback to the normal tick registration.
    let result = unsafe { on_tick(reg, callback) };
    if result == code::OK {
        // SAFETY: successful registration establishes the staging handle is live.
        unsafe { native::staging(reg) }
            .content_hooks
            .external_nbt_tick = true;
    }
    result
}

unsafe extern "C" fn on_replaced(reg: Reg, callback: abi::ContentReplaced) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.replaced;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

unsafe extern "C" fn on_content_block_loot(reg: Reg, callback: abi::ContentBlockLootFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live until this call returns.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .content_block_loot;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

unsafe extern "C" fn on_native_block_loot(reg: Reg, callback: abi::NativeBlockLoot) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .native_block_loot;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

unsafe extern "C" fn on_neighbor_shape(reg: Reg, callback: abi::ContentNeighborShape) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.neighbor_shape;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

unsafe extern "C" fn on_can_survive(reg: Reg, callback: abi::ContentCanSurvive) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.survival;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

unsafe extern "C" fn on_clone_item(reg: Reg, callback: abi::ContentCloneItem) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.clone_item;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

unsafe extern "C" fn state(text: Str) -> u32 {
    // SAFETY: the selector is borrowed for this call.
    let text = unsafe { text.str() };
    let Some((id, props)) = selector(text) else {
        return abi::UNLOADED_STATE;
    };
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    let Some(block) = Block::from_name(name) else {
        return abi::UNLOADED_STATE;
    };
    let state = if props.is_empty() {
        Some(block.default_state.id)
    } else if content::block(name).is_some() {
        content::state_from_properties(block, props.iter().map(|(k, v)| (k.as_str(), v.as_str())))
    } else {
        physical(text).map(|state| state.id)
    };
    state.map_or(abi::UNLOADED_STATE, BlockStateId::as_u32)
}

pub fn register(
    owner: usize,
    definitions: Vec<Registration>,
    items: Vec<ItemRegistration>,
    hooks: &Hooks,
) {
    let mut pending = lock(&PENDING);
    if let Some(policy) = hooks.piston_block_entity_policy {
        pending.piston_block_entity_policies.push(policy);
    }
    if let Some(policy) = hooks.piston_connection_policy {
        pending.piston_connection_policies.push(policy);
    }
    if let Some(callback) = hooks.player_break_output {
        pending.player_break_outputs.insert(owner, callback);
    }
    if let Some(callback) = hooks.non_player_break_output {
        pending.non_player_break_outputs.insert(owner, callback);
    }
    if let Some(callback) = hooks.protected_break {
        pending.protected_breaks.insert(owner, callback);
    }
    pending.extend_definitions(owner, definitions, items);
    if let Some(tick) = hooks.tick {
        pending.ticks.insert(owner, tick);
        if hooks.external_nbt_tick {
            pending.external_nbt_ticks.insert(owner);
        }
    }
    if let Some(callback) = hooks.replaced {
        pending.replaced.insert(owner, callback);
    }
    if let Some(callback) = hooks.content_block_loot {
        pending.content_block_loot.insert(owner, callback);
    }
    if let Some(callback) = hooks.native_block_loot {
        pending.native_block_loot.insert(owner, callback);
    }
    if let Some(callback) = hooks.neighbor_shape {
        pending.neighbor_shapes.insert(owner, callback);
    }
    if let Some(callback) = hooks.survival {
        pending.survival.insert(owner, callback);
    }
    if let Some(callback) = hooks.clone_item {
        pending.clone_items.insert(owner, callback);
    }
    if let Some(inside) = hooks.entity_inside {
        pending.entity_inside.insert(owner, inside);
    }
    if let Some(callback) = hooks.melee_damage {
        pending.melee_damage.insert(owner, callback);
    }
    register_placement_hooks(&mut pending, owner, hooks);
    if let Some(callback) = hooks.player_block_permission {
        pending.player_block_permission.insert(owner, callback);
    }
    if let Some(callback) = hooks.use_item {
        pending.use_item.insert(owner, callback);
    }
    if let Some(callback) = hooks.use_living {
        pending.use_living.insert(owner, callback);
    }
    if let Some(callback) = hooks.pre_use_living {
        pending.pre_use_living.insert(owner, callback);
    }
    if let Some((kind, callback)) = hooks.native_mob_tick {
        pending
            .native_mob_ticks
            .entry(kind)
            .or_default()
            .push((owner, callback));
    }
    if let Some(callback) = hooks.use_on_block {
        pending.use_on_block.insert(owner, callback);
    }
    if let Some(callback) = hooks.pre_use_on_block {
        pending.pre_use_on_block.insert(owner, callback);
    }
    if let Some(callback) = hooks.item_use {
        pending.item_use.insert(owner, callback);
    }
    if let Some(callback) = hooks.vanilla_use_on_block {
        pending.vanilla_use_on_block.insert(owner, callback);
    }
    if let Some(callback) = hooks.bonemeal {
        pending.bonemeal.insert(owner, callback);
    }
    if let Some(callback) = hooks.use_block {
        pending.use_block.insert(owner, callback);
    }
    if let Some(callback) = hooks.conversion {
        pending.conversion.insert(owner, callback);
    }
    if let Some(callback) = hooks.player_will_destroy {
        pending.player_will_destroy.insert(owner, callback);
    }
    if let Some(callback) = hooks.player_destroyed {
        pending.player_destroyed.insert(owner, callback);
    }
    if let Some(callbacks) = hooks.redstone {
        pending.redstone.insert(owner, callbacks);
    }
}

fn register_placement_hooks(pending: &mut Pending, owner: usize, hooks: &Hooks) {
    if let Some(callback) = hooks.player_placed {
        pending.player_placed.insert(owner, callback);
    }
    if let Some(callback) = hooks.block_item_placed {
        pending.block_item_placed.insert(owner, callback);
    }
    if let Some(callback) = hooks.player_block_placements {
        pending.player_block_placements.insert(owner, callback);
    }
    if let Some(callback) = hooks.player_block_mining {
        pending.player_block_mining.insert(owner, callback);
    }
}

fn split_items(
    items: Vec<(usize, ItemRegistration)>,
) -> (Vec<ItemDefinition>, Vec<content_pack::ItemAssets>) {
    items
        .into_iter()
        .map(|(_, item)| {
            (
                ItemDefinition {
                    name: item.id.clone(),
                    display_name: item.name,
                    carrier: item.carrier,
                    removed_components: item.removed_components,
                    components: {
                        let mut components = item.components;
                        if let Some(max_damage) = item.max_damage {
                            components.extend([
                                (
                                    DataComponent::MaxStackSize,
                                    Box::new(MaxStackSizeImpl { size: 1 })
                                        as Box<dyn DataComponentImpl>,
                                ),
                                (
                                    DataComponent::MaxDamage,
                                    Box::new(MaxDamageImpl {
                                        max_damage: i32::from(max_damage),
                                    }),
                                ),
                                (DataComponent::Damage, Box::new(DamageImpl { damage: 0 })),
                            ]);
                        }
                        components
                    },
                    client_components: item.use_animation.map_or_else(Vec::new, |(ticks, pose)| {
                        vec![(
                            DataComponent::Consumable,
                            Box::new(ConsumableImpl::new(
                                f32::from(ticks) / 20.0,
                                pose,
                                IdOr::Id(Sound::ItemBrushBrushingGeneric),
                                false,
                                Cow::Borrowed(&[]),
                            )) as Box<dyn DataComponentImpl>,
                        )]
                    }),
                    crafting_remainder: item.crafting_remainder,
                },
                content_pack::ItemAssets {
                    id: item.id,
                    model: item.model,
                    gauge: item.gauge,
                    energy_gauge: item.energy_gauge,
                    hide_from_creative: item.hide_from_creative,
                },
            )
        })
        .unzip()
}

fn reserve_variants(
    block: &'static Block,
    property: &'static str,
    values: &'static [&'static str],
    replacement: &'static str,
) -> impl Iterator<Item = (BlockStateId, BlockStateId)> {
    block.states.iter().filter_map(move |state| {
        let mut props = block.properties(state.id)?.to_props();
        let variant = props.iter_mut().find(|prop| prop.key_str() == property)?;
        if !values.contains(&variant.value_str()) {
            return None;
        }
        *variant = Property::from_str_pair(property, replacement)?;
        let replacement = block.from_properties(&props).to_state_id(block);
        Some((state.id, replacement))
    })
}

pub fn reserve_dry_leaves() -> impl Iterator<Item = (BlockStateId, BlockStateId)> {
    tag::Block::MINECRAFT_LEAVES
        .0
        .iter()
        .filter_map(Block::from_name)
        .flat_map(|block| {
            reserve_variants(block, "distance", &["1", "2", "3", "4", "5", "6"], "7").filter(
                move |(state, _)| {
                    block.properties(*state).is_some_and(|properties| {
                        properties.to_props().iter().any(|property| {
                            property.key_str() == "waterlogged" && property.value_str() == "false"
                        })
                    })
                },
            )
        })
}

/// Reserved full-cube wire states, also used by the companion's shape catalog.
/// Keep the order stable: changing it would shift existing carrier identities.
pub fn full_cube_carriers() -> impl Iterator<Item = (BlockStateId, BlockStateId)> {
    let default_note = Block::NOTE_BLOCK.default_state.id;
    // Every note block state renders `minecraft:block/note_block`. Map all reserved note block
    // states directly to the single unreserved default state so no replacement is itself reserved.
    let notes = Block::NOTE_BLOCK.states.iter().filter_map(move |state| {
        let props = Block::NOTE_BLOCK.properties(state.id)?.to_props();
        let powered = props
            .iter()
            .any(|prop| prop.key_str() == "powered" && prop.value_str() == "true");
        powered.then_some((state.id, default_note))
    });
    let target = Block::TARGET.default_state.id;
    let targets = Block::TARGET
        .states
        .iter()
        .filter_map(move |state| (state.id != target).then_some((state.id, target)));
    let hives = [&Block::BEEHIVE, &Block::BEE_NEST]
        .into_iter()
        .flat_map(|block| reserve_variants(block, "honey_level", &["1", "2", "3", "4"], "0"));
    // A triggered dispenser or dropper and a jukebox holding a record draw the same model as the
    // idle block. New pools go last so earlier looks keep their carriers.
    let triggered = [&Block::DISPENSER, &Block::DROPPER]
        .into_iter()
        .flat_map(|block| reserve_variants(block, "triggered", &["true"], "false"));
    let records = reserve_variants(&Block::JUKEBOX, "has_record", &["true"], "false");
    let unpowered_notes = Block::NOTE_BLOCK.states.iter().filter_map(move |state| {
        if state.id == default_note {
            return None;
        }
        let props = Block::NOTE_BLOCK.properties(state.id)?.to_props();
        let powered = props
            .iter()
            .any(|prop| prop.key_str() == "powered" && prop.value_str() == "true");
        (!powered).then_some((state.id, default_note))
    });
    let tnt = reserve_variants(&Block::TNT, "unstable", &["true"], "false");
    notes
        .chain(targets)
        .chain(hives)
        .chain(triggered)
        .chain(records)
        .chain(unpowered_notes)
        .chain(tnt)
}

pub fn is_non_cube_ordinary_carrier(block: &Block) -> bool {
    block == &Block::TRIPWIRE
        || block == &Block::SCULK_SENSOR
        || block == &Block::CALIBRATED_SCULK_SENSOR
        || block == &Block::CACTUS
        || block == &Block::SUGAR_CANE
        || block == &Block::WEEPING_VINES
        || block == &Block::TWISTING_VINES
        || block == &Block::CAVE_VINES
        || block == &Block::FARMLAND
}

const AGE_1_TO_15: &[&str] = &[
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
];
const AGE_1_TO_25: &[&str] = &[
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17",
    "18", "19", "20", "21", "22", "23", "24", "25",
];

type NonCubeCarriers = (
    Vec<(BlockStateId, BlockStateId)>,
    (BlockStateId, BlockStateId),
    (BlockStateId, BlockStateId),
);

fn non_cube_ordinary_carriers() -> io::Result<NonCubeCarriers> {
    use pumpkin_data::block_properties::{
        DaylightDetectorProperties, SculkSensorPhase, SculkSensorProperties, TripwireProperties,
    };

    let mut overflow_dry = None;
    let mut overflow_wet = None;
    let mut sculk = Vec::new();
    // Inactive and cooling sculk sensors render by phase, with no signal to convey.
    // Reserve the two power=15 inactive states (dry and waterlogged) exclusively for
    // zero-entity logical-model overflow of non-solid blocks.
    for state in Block::SCULK_SENSOR.states {
        let mut properties = SculkSensorProperties::from_state_id(state.id);
        if properties.sculk_sensor_phase == SculkSensorPhase::Active || properties.power == 0 {
            continue;
        }
        let is_overflow =
            properties.sculk_sensor_phase == SculkSensorPhase::Inactive && properties.power == 15;
        let waterlogged = properties.waterlogged;
        properties.power = 0;
        let pair = (state.id, properties.to_state_id(&Block::SCULK_SENSOR));
        if is_overflow {
            if waterlogged {
                overflow_wet = Some(pair);
            } else {
                overflow_dry = Some(pair);
            }
        } else {
            sculk.push(pair);
        }
    }
    let overflow_dry =
        overflow_dry.ok_or_else(|| io::Error::other("missing dry non-solid overflow carrier"))?;
    let overflow_wet =
        overflow_wet.ok_or_else(|| io::Error::other("missing wet non-solid overflow carrier"))?;

    // Tripwire's attached flag and connections determine its stock model and shape.
    let tripwire = Block::TRIPWIRE.states.iter().filter_map(|state| {
        let mut properties = TripwireProperties::from_state_id(state.id);
        if !properties.disarmed && !properties.powered {
            return None;
        }
        properties.disarmed = false;
        properties.powered = false;
        Some((state.id, properties.to_state_id(&Block::TRIPWIRE)))
    });
    // A daylight detector renders the same model at every signal strength.
    let daylight = Block::DAYLIGHT_DETECTOR.states.iter().filter_map(|state| {
        let mut properties = DaylightDetectorProperties::from_state_id(state.id);
        if properties.power == 0 {
            return None;
        }
        properties.power = 0;
        Some((state.id, properties.to_state_id(&Block::DAYLIGHT_DETECTOR)))
    });
    let calibrated_sculk =
        reserve_variants(&Block::CALIBRATED_SCULK_SENSOR, "power", AGE_1_TO_15, "0").filter(
            |(state, _)| {
                Block::CALIBRATED_SCULK_SENSOR
                    .properties(*state)
                    .is_some_and(|props| {
                        props.to_props().iter().any(|prop| {
                            prop.key_str() == "sculk_sensor_phase" && prop.value_str() != "active"
                        })
                    })
            },
        );
    let cactus = reserve_variants(&Block::CACTUS, "age", AGE_1_TO_15, "0");
    let sugar_cane = reserve_variants(&Block::SUGAR_CANE, "age", AGE_1_TO_15, "0");
    let weeping_vines = reserve_variants(&Block::WEEPING_VINES, "age", AGE_1_TO_25, "0");
    let twisting_vines = reserve_variants(&Block::TWISTING_VINES, "age", AGE_1_TO_25, "0");
    let cave_vines =
        reserve_variants(&Block::CAVE_VINES, "age", AGE_1_TO_25, "0").filter(|(state, _)| {
            Block::CAVE_VINES.properties(*state).is_some_and(|props| {
                props
                    .to_props()
                    .iter()
                    .any(|prop| prop.key_str() == "berries" && prop.value_str() == "false")
            })
        });
    let farmland = reserve_variants(
        &Block::FARMLAND,
        "moisture",
        &["1", "2", "3", "4", "5", "6"],
        "0",
    );
    let pool = tripwire
        .chain(sculk)
        .chain(daylight)
        .chain(calibrated_sculk)
        .chain(cactus)
        .chain(sugar_cane)
        .chain(weeping_vines)
        .chain(twisting_vines)
        .chain(cave_vines)
        .chain(farmland)
        .collect();
    Ok((pool, overflow_dry, overflow_wet))
}

type ShapeBits = (Vec<[u64; 6]>, Vec<[u64; 6]>);

struct CarrierLookOwned {
    model: String,
    connected: Option<String>,
    is_static: bool,
    x: i16,
    y: i16,
    beacon: Option<u32>,
    tints: BTreeMap<u8, content_pack::ModelTint>,
    sound: Option<String>,
    shape: Option<ShapeBits>,
}

struct CarrierLookRef<'a> {
    model: &'a str,
    connected: Option<&'a str>,
    is_static: bool,
    x: i16,
    y: i16,
    beacon: Option<u32>,
    tints: &'a BTreeMap<u8, content_pack::ModelTint>,
    sound: Option<&'a str>,
    shape: Option<(
        &'a [pumpkin_util::math::boundingbox::BoundingBox],
        &'a [pumpkin_util::math::boundingbox::BoundingBox],
    )>,
}

#[inline]
fn bbox_bits(b: &pumpkin_util::math::boundingbox::BoundingBox) -> [u64; 6] {
    [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f64::to_bits)
}

struct FnvHasher(u64);
impl std::hash::Hasher for FnvHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        for &b in bytes {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        self.0 = h;
    }
}

impl<'a> CarrierLookRef<'a> {
    #[inline]
    fn from_state(
        block_id: &'a str,
        tints: &'a BTreeMap<u8, content_pack::ModelTint>,
        has_sound: bool,
        state: &'a RegisteredState,
        is_connected: bool,
    ) -> Self {
        let v = &state.visual;
        Self {
            model: v.model.as_str(),
            connected: is_connected.then_some(block_id),
            is_static: v.rotating_model.is_empty(),
            x: v.x.rem_euclid(360),
            y: v.y.rem_euclid(360),
            beacon: v.beacon_color,
            tints,
            sound: has_sound.then_some(block_id),
            shape: state
                .outline_shape
                .as_deref()
                .map(|o| (state.shape.as_slice(), o)),
        }
    }
    fn hash_u64(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = FnvHasher(0xcbf2_9ce4_8422_2325);
        self.model.hash(&mut h);
        self.connected.hash(&mut h);
        self.is_static.hash(&mut h);
        self.x.hash(&mut h);
        self.y.hash(&mut h);
        self.beacon.hash(&mut h);
        self.tints.hash(&mut h);
        self.sound.hash(&mut h);
        match self.shape {
            None => 0u8.hash(&mut h),
            Some((c, o)) => {
                1u8.hash(&mut h);
                c.len().hash(&mut h);
                for b in c {
                    bbox_bits(b).hash(&mut h);
                }
                o.len().hash(&mut h);
                for b in o {
                    bbox_bits(b).hash(&mut h);
                }
            }
        }
        h.finish()
    }
    fn matches(&self, o: &CarrierLookOwned) -> bool {
        if self.x != o.x
            || self.y != o.y
            || self.is_static != o.is_static
            || self.beacon != o.beacon
            || self.model != o.model
            || self.connected != o.connected.as_deref()
            || self.sound != o.sound.as_deref()
            || self.tints != &o.tints
        {
            return false;
        }
        match (self.shape, &o.shape) {
            (None, None) => true,
            (Some((c, out)), Some((oc, oout))) => {
                c.len() == oc.len()
                    && out.len() == oout.len()
                    && c.iter().zip(oc).all(|(a, b)| bbox_bits(a) == *b)
                    && out.iter().zip(oout).all(|(a, b)| bbox_bits(a) == *b)
            }
            _ => false,
        }
    }
    fn to_owned(&self) -> CarrierLookOwned {
        CarrierLookOwned {
            model: self.model.to_owned(),
            connected: self.connected.map(str::to_owned),
            is_static: self.is_static,
            x: self.x,
            y: self.y,
            beacon: self.beacon,
            tints: self.tints.clone(),
            sound: self.sound.map(str::to_owned),
            shape: self.shape.map(|(c, o)| {
                (
                    c.iter().map(bbox_bits).collect(),
                    o.iter().map(bbox_bits).collect(),
                )
            }),
        }
    }
}

enum CarrierBucket {
    One(u32),
    Many(Vec<u32>),
}

#[derive(Default)]
struct CarrierLookTable {
    entries: Vec<(CarrierLookOwned, (BlockStateId, BlockStateId))>,
    buckets: HashMap<u64, CarrierBucket>,
}

impl CarrierLookTable {
    fn get_with_hash(
        &self,
        hash: u64,
        look: &CarrierLookRef<'_>,
    ) -> Option<(BlockStateId, BlockStateId)> {
        match self.buckets.get(&hash)? {
            CarrierBucket::One(i) => {
                let (k, v) = &self.entries[*i as usize];
                look.matches(k).then_some(*v)
            }
            CarrierBucket::Many(is) => is.iter().find_map(|&i| {
                let (k, v) = &self.entries[i as usize];
                look.matches(k).then_some(*v)
            }),
        }
    }
    #[inline]
    fn get(&self, look: &CarrierLookRef<'_>) -> Option<(BlockStateId, BlockStateId)> {
        self.get_with_hash(look.hash_u64(), look)
    }
    fn insert_with_hash(
        &mut self,
        hash: u64,
        look: CarrierLookOwned,
        value: (BlockStateId, BlockStateId),
    ) {
        let idx = self.entries.len() as u32;
        self.entries.push((look, value));
        match self.buckets.entry(hash) {
            Entry::Vacant(s) => {
                s.insert(CarrierBucket::One(idx));
            }
            Entry::Occupied(mut s) => match s.get_mut() {
                CarrierBucket::One(f) => {
                    let f = *f;
                    *s.get_mut() = CarrierBucket::Many(vec![f, idx]);
                }
                CarrierBucket::Many(v) => v.push(idx),
            },
        }
    }
}

fn write_carrier_look_key(buf: &mut String, look: &CarrierLookRef<'_>) {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    buf.clear();
    let _ = write!(buf, "{}|{}|{}", look.model, look.x, look.y);
    if look.connected.is_none()
        && look.is_static
        && look.beacon.is_none()
        && look.tints.is_empty()
        && look.sound.is_none()
        && look.shape.is_none()
    {
        return;
    }
    let mut h = Sha256::new();
    let feed = |h: &mut Sha256, s: &str| {
        h.update((s.len() as u32).to_le_bytes());
        h.update(s.as_bytes());
    };
    feed(&mut h, look.model);
    h.update([u8::from(look.connected.is_some())]);
    if let Some(id) = look.connected {
        feed(&mut h, id);
    }
    h.update([u8::from(look.is_static)]);
    h.update(look.x.to_le_bytes());
    h.update(look.y.to_le_bytes());
    h.update([u8::from(look.beacon.is_some())]);
    if let Some(c) = look.beacon {
        h.update(c.to_le_bytes());
    }
    h.update((look.tints.len() as u32).to_le_bytes());
    if let Ok(bytes) = serde_json::to_vec(look.tints) {
        h.update(bytes);
    }
    h.update([u8::from(look.sound.is_some())]);
    if let Some(id) = look.sound {
        feed(&mut h, id);
    }
    h.update([u8::from(look.shape.is_some())]);
    if let Some((col, out)) = look.shape {
        h.update((col.len() as u32).to_le_bytes());
        for b in col {
            for c in bbox_bits(b) {
                h.update(c.to_le_bytes());
            }
        }
        h.update((out.len() as u32).to_le_bytes());
        for b in out {
            for c in bbox_bits(b) {
                h.update(c.to_le_bytes());
            }
        }
    }
    let digest: [u8; 32] = h.finalize().into();
    buf.push('#');
    for byte in &digest[..12] {
        let _ = write!(buf, "{byte:02x}");
    }
}

const CARRIER_ASSIGNMENTS: &str = "moddedmc/carriers.json";

fn read_saved_carriers(path: &Path) -> BTreeMap<String, u16> {
    let Ok(bytes) = std::fs::read(path) else {
        return BTreeMap::new();
    };
    match serde_json::from_slice::<BTreeMap<String, u16>>(&bytes) {
        Ok(map) => map,
        Err(error) => {
            tracing::warn!(
                "moddedmc: ignoring unreadable carrier assignment cache {}: {error}",
                path.display()
            );
            BTreeMap::new()
        }
    }
}

fn save_carriers(path: &Path, carriers: &BTreeMap<String, u16>) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("carrier assignment path has no parent"))?;
    std::fs::create_dir_all(parent)?;
    let draft = path.with_extension("tmp");
    let bytes = serde_json::to_vec(carriers)?;
    let mut file = std::fs::File::create(&draft)?;
    std::io::Write::write_all(&mut file, &bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(draft, path)
}

fn is_plain_solid_cube(state: &RegisteredState) -> bool {
    state.physical.is_solid_render()
        && state.shape.is_empty()
        && state.outline_shape.is_none()
        && state.visual.rotating_model.is_empty()
        && !state.physical.id.is_waterlogged()
}

fn glass_carrier_slots(blocks: &[(usize, Registration)]) -> (usize, Vec<Vec<Option<usize>>>) {
    use content_pack::GlassRender;

    let mut count = 0;
    let mut allocate = || {
        let slot = count;
        count += 1;
        slot
    };
    let by_block = blocks
        .iter()
        .map(|(_, block)| {
            // The client uses one cull group for each block. Its visually
            // identical states can share a carrier within that group.
            let mut models = HashMap::new();
            block
                .states
                .iter()
                .map(|state| {
                    let visual = &state.visual;
                    let render = visual.glass_render?;
                    if render == GlassRender::Fluid {
                        return Some(allocate());
                    }
                    let look = (
                        visual.model.as_str(),
                        visual.x.rem_euclid(360),
                        visual.y.rem_euclid(360),
                        visual.uvlock,
                        render == GlassRender::Translucent,
                        visual.beacon_color,
                        state.luminance,
                        state.properties.get("axis"),
                        state.physical.id.is_waterlogged(),
                    );
                    Some(*models.entry(look).or_insert_with(&mut allocate))
                })
                .collect()
        })
        .collect();
    (count, by_block)
}

/// Engine definitions for the staged blocks. States with the same model and rotation share a
/// carrier, since the carrier only decides what a stock client draws.
#[cfg(test)]
fn block_definitions(
    blocks: &mut [(usize, Registration)],
    saved_carriers: &mut BTreeMap<String, u16>,
) -> io::Result<Vec<BlockDefinition>> {
    let mut dirty = false;
    block_definitions_tracked(blocks, saved_carriers, &mut dirty)
}

#[expect(
    clippy::too_many_lines,
    reason = "allocate stock carriers alongside physical states"
)]
fn block_definitions_tracked(
    blocks: &mut [(usize, Registration)],
    saved_carriers: &mut BTreeMap<String, u16>,
    carriers_dirty: &mut bool,
) -> io::Result<Vec<BlockDefinition>> {
    let mut full_cube: Vec<_> = full_cube_carriers().collect();
    // Reserve one opaque full-cube carrier for zero-entity logical-model overflow of solid cubes
    // (and legacy display fallback for tinted/animated overflow).
    let overflow_opaque = full_cube
        .pop()
        .ok_or_else(|| io::Error::other("no stock block carriers"))?;
    // Only the initial pool consists of full cubes. Reserve glass identities from
    // its tail so adding glass does not shift the existing ordinary carrier order.
    let (glass_count, glass_slots) = glass_carrier_slots(blocks);
    let split = full_cube.len().checked_sub(glass_count).ok_or_else(|| {
        io::Error::other(format!(
            "custom glass requires {glass_count} carrier slots, {} available",
            full_cube.len()
        ))
    })?;
    let glass_carriers = full_cube.split_off(split);
    let (non_cube, overflow_non_solid_dry, overflow_non_solid_wet) = non_cube_ordinary_carriers()?;
    let dry_leaves_list: Vec<_> = reserve_dry_leaves().collect();

    let (available_dry_leaves, available_full_cube, available_non_cube) =
        if saved_carriers.is_empty() {
            (HashMap::new(), HashMap::new(), HashMap::new())
        } else {
            (
                dry_leaves_list.iter().copied().collect::<HashMap<_, _>>(),
                full_cube.iter().copied().collect::<HashMap<_, _>>(),
                non_cube.iter().copied().collect::<HashMap<_, _>>(),
            )
        };

    let mut dry_leaves = dry_leaves_list.into_iter();
    let mut full_cube_iter = full_cube.into_iter();
    let mut non_cube_iter = non_cube.into_iter();
    let mut overflowed = 0usize;
    let mut logical_overflowed = 0usize;
    let mut pane_carriers = content_panes::CARRIERS.into_iter();
    let mut ladder_carriers = 0..;
    let mut scaffolding_carriers = crate::content_ladders::CARRIERS.into_iter();
    let doors: Vec<_> = blocks
        .iter()
        .filter(|(_, block)| content_doors::has_door_shape(&block.states))
        .collect();
    let slots = content_doors::CARRIERS.len() * 2;
    let shared_doors = doors.len() > slots
        || doors
            .iter()
            .any(|(_, block)| block.states[0].properties.contains_key("windowed"));
    let shared_door = (
        true,
        content_doors::CARRIERS[content_doors::CARRIERS.len() - 1],
        true,
    );
    let mut door_carriers = content_doors::CARRIERS
        .into_iter()
        .flat_map(|blocks| [(false, blocks, false), (true, blocks, false)])
        .take(slots - usize::from(shared_doors));
    let trapdoors: Vec<_> = blocks
        .iter()
        .filter(|(_, block)| crate::content_trapdoors::has_trapdoor_shape(&block.states))
        .collect();
    let shared_trapdoors = trapdoors.len() > 2
        || trapdoors
            .iter()
            .any(|(_, block)| block.states[0].properties.contains_key("windowed"));
    let mut trapdoor_carriers =
        [false, true]
            .into_iter()
            .take(if shared_trapdoors { 1 } else { 2 });
    let mut slab_carriers = crate::content_slab::CARRIERS.into_iter();
    let mut straight_carriers = crate::content_stairs::STRAIGHT_CARRIERS.into_iter();
    let mut corner_carriers = crate::content_stairs::corner_carriers();
    let mut assigned = CarrierLookTable::default();
    let mut key_buf = String::with_capacity(128);
    let mut claimed = HashSet::new();
    let mut beacon_carriers = HashMap::new();
    let mut model_tint_carriers = HashMap::new();
    let mut definitions = Vec::with_capacity(blocks.len());
    let mut order: Vec<_> = (0..blocks.len()).collect();
    let mut connected_sprites = HashMap::new();
    let connected: HashSet<_> = blocks
        .iter()
        .enumerate()
        .filter_map(|(index, (_, block))| {
            let [state] = block.states.as_slice() else {
                return None;
            };
            if state.visual.model.is_empty()
                || !state.visual.rotating_model.is_empty()
                || !state.physical.is_solid_render()
                || !state.shape.is_empty()
            {
                return None;
            }
            let (namespace, path) = block.id.split_once(':')?;
            connected_sprites
                .entry(namespace)
                .or_insert_with(|| content_pack::opaque_connected_textures(namespace))
                .contains_key(path)
                .then_some(index)
        })
        .collect();
    // Reserve unique wire identities for connected textures, beacon colors, tints, and custom
    // sounds before general models. Prioritize single-state solid full cubes (worldgen stones,
    // ores, and building blocks) independently of alphabetical mod order so adding mods never
    // starves terrain blocks.
    order.sort_by_cached_key(|&index| {
        let block = &blocks[index].1;
        let explicit_outline = block
            .states
            .iter()
            .any(|state| state.outline_shape.is_some());
        let model_priority: u8 = match block.states.as_slice() {
            [state]
                if (block.entity.is_empty() || block.default_entity)
                    && is_plain_solid_cube(state) =>
            {
                0
            }
            [_] if explicit_outline => 1,
            [_] => 2,
            states if states.len() <= 6 && states.iter().all(is_plain_solid_cube) => 3,
            _ if explicit_outline => 4,
            _ => 5,
        };
        (
            block
                .states
                .iter()
                .all(|state| state.visual.beacon_color.is_none()),
            !connected.contains(&index),
            block
                .model_tints
                .values()
                .all(|tint| tint.position_noise.is_some()),
            block.sound_profile.is_none(),
            model_priority,
            block.copper_stage.is_some(),
            block.copper_stage.is_some() && block.states.len() > 1,
            index,
        )
    });
    // Pre-claim saved carrier assignments from previous boots so existing worlds keep stable
    // carrier identities across restarts and mod additions.
    if !saved_carriers.is_empty() {
        let mut saved_lookup = HashMap::with_capacity(saved_carriers.len());
        let mut saved_models = HashSet::with_capacity(saved_carriers.len());
        for (key, &raw) in saved_carriers.iter() {
            saved_lookup.insert(key.as_str(), raw);
            saved_models.insert(key.split_once('|').map_or(key.as_str(), |(m, _)| m));
        }
        for &index in &order {
            let block = &blocks[index].1;
            let uses_special_carrier = matches!(
                block.entity.as_str(),
                "minecraft:sign"
                    | "minecraft:hanging_sign"
                    | "minecraft:chest"
                    | "minecraft:trapped_chest"
            ) || crate::content_ladders::has_ladder_shape(&block.states)
                || crate::content_scaffolding::has_scaffolding_shape(&block.states)
                || content_doors::has_door_shape(&block.states)
                || crate::content_trapdoors::has_trapdoor_shape(&block.states)
                || crate::content_slab::template(&block.states).is_some()
                || content_panes::has_pane_shape(&block.states)
                || content_walls::has_wall_overlay(&block.states)
                || (crate::content_stairs::has_stair_shape(&block.states)
                    && block
                        .states
                        .iter()
                        .all(|s| s.visual.rotating_model.is_empty()));
            if uses_special_carrier {
                continue;
            }
            let is_connected = connected.contains(&index);
            let has_sound = block.sound_profile.is_some();
            for (state_index, state) in block.states.iter().enumerate() {
                if state.visual.multipart
                    || glass_slots[index][state_index].is_some()
                    || !saved_models.contains(state.visual.model.as_str())
                {
                    continue;
                }
                let look = CarrierLookRef::from_state(
                    &block.id,
                    &block.model_tints,
                    has_sound,
                    state,
                    is_connected,
                );
                let hash = look.hash_u64();
                if assigned.get_with_hash(hash, &look).is_some() {
                    continue;
                }
                write_carrier_look_key(&mut key_buf, &look);
                let Some(&saved_raw) = saved_lookup.get(key_buf.as_str()) else {
                    continue;
                };
                let Some(candidate) = BlockStateId::new(saved_raw) else {
                    continue;
                };
                if claimed.contains(&candidate) {
                    continue;
                }
                let solid_cube = is_plain_solid_cube(state);
                let replacement = if solid_cube && block.default_entity {
                    available_dry_leaves
                        .get(&candidate)
                        .or_else(|| available_full_cube.get(&candidate))
                        .or_else(|| available_non_cube.get(&candidate))
                } else if solid_cube {
                    available_full_cube
                        .get(&candidate)
                        .or_else(|| available_non_cube.get(&candidate))
                } else {
                    available_non_cube
                        .get(&candidate)
                        .or_else(|| available_full_cube.get(&candidate))
                };
                if let Some(&replacement) = replacement {
                    claimed.insert(candidate);
                    assigned.insert_with_hash(hash, look.to_owned(), (candidate, replacement));
                }
            }
        }
    }
    let next_unclaimed = |iter: &mut std::vec::IntoIter<(BlockStateId, BlockStateId)>,
                          claimed: &mut HashSet<BlockStateId>| {
        iter.find(|&(carrier, _)| claimed.insert(carrier))
    };
    for index in order {
        let block = &mut blocks[index].1;
        let ladder_carrier = if crate::content_ladders::has_ladder_shape(&block.states) {
            ladder_carriers.next()
        } else {
            None
        };
        let scaffold_carrier =
            if crate::content_scaffolding::has_scaffolding_shape(&block.states) {
                Some(scaffolding_carriers.next().ok_or_else(|| {
                    io::Error::other("custom scaffolding carrier slots exhausted")
                })?)
            } else {
                None
            };
        let door_carrier = content_doors::has_door_shape(&block.states).then(|| {
            if block.states[0].properties.contains_key("windowed") {
                shared_door
            } else {
                door_carriers.next().unwrap_or(shared_door)
            }
        });
        let trapdoor_carrier =
            crate::content_trapdoors::has_trapdoor_shape(&block.states).then(|| {
                if block.states[0].properties.contains_key("windowed") {
                    (true, true)
                } else {
                    trapdoor_carriers
                        .next()
                        .map_or((true, true), |slot| (slot, false))
                }
            });
        let slab = crate::content_slab::template(&block.states);
        let slab_carrier = slab
            .filter(|template| block.states.len() == template.states.len())
            .and_then(|_| slab_carriers.next());
        let pane = content_panes::has_pane_shape(&block.states);
        let pane_carrier = (pane && block.states[0].visual.rotating_model.is_empty())
            .then(|| pane_carriers.next())
            .flatten();
        let wall_overlay = content_walls::has_wall_overlay(&block.states);
        let stairs = crate::content_stairs::has_stair_shape(&block.states)
            && block
                .states
                .iter()
                .all(|state| state.visual.rotating_model.is_empty());
        let stock_stairs = stairs && block.states.len() == Block::STONE_STAIRS.states.len();
        let straights = stock_stairs.then(|| straight_carriers.next()).flatten();
        let corners = (stock_stairs && crate::content_stairs::corners_share_models(&block.states))
            .then(|| corner_carriers.next())
            .flatten();
        let sign_carrier = match block.entity.as_str() {
            "minecraft:sign" => Some(&Item::SPRUCE_SIGN),
            "minecraft:hanging_sign" => Some(&Item::SPRUCE_HANGING_SIGN),
            _ => None,
        };
        let is_connected = connected.contains(&index);
        let empty_tints = BTreeMap::new();
        let mut states = Vec::with_capacity(block.states.len());
        let block_id = block.id.clone();
        let block_entity = block.entity.clone();
        let block_default_entity = block.default_entity;
        let block_has_sound = block.sound_profile.is_some();
        let block_has_tints = !block.model_tints.is_empty();
        for (state_index, state) in block.states.iter_mut().enumerate() {
            let visual = &mut state.visual;
            if has_gate_properties(state.physical.id.to_block()) {
                visual.uvlock = true;
            }
            let (carrier, replacement) = if sign_carrier.is_some() {
                visual.model.clear();
                (state.physical.id, state.physical.id)
            } else if matches!(
                block_entity.as_str(),
                "minecraft:chest" | "minecraft:trapped_chest"
            ) {
                (state.physical.id, state.physical.id)
            } else if visual.multipart {
                let block = &Block::BARRIER;
                let carrier = block
                    .with_property(
                        block.default_state.id,
                        Property::Waterlogged(state.physical.id.is_waterlogged()),
                    )
                    .unwrap_or(block.default_state.id);
                (carrier, carrier)
            } else if let Some(slot) = glass_slots[index][state_index] {
                glass_carriers[slot]
            } else if let Some(carrier) = ladder_carrier {
                crate::content_ladders::allocate(state, carrier)
            } else if let Some(carrier) = scaffold_carrier {
                let (carrier, replacement, bottom) =
                    crate::content_scaffolding::allocate(state.physical.id, carrier);
                visual.scaffolding = Some(bottom);
                (carrier, replacement)
            } else if let Some((slot, blocks, shared)) = door_carrier {
                if shared
                    && visual.rotating_model.is_empty()
                    && visual.model != "moddedmc:block/empty"
                {
                    visual.rotating_model = std::mem::take(&mut visual.model);
                    visual.bounded = true;
                    visual.orientation = content_pack::blockstate_orientation(visual.x, visual.y);
                }
                content_doors::allocate(state, slot, blocks)
            } else if let Some((carrier, shared)) = trapdoor_carrier {
                visual.trapdoor = true;
                if shared {
                    visual.rotating_model = std::mem::take(&mut visual.model);
                    visual.bounded = true;
                    visual.orientation = content_pack::blockstate_orientation(visual.x, visual.y);
                }
                crate::content_trapdoors::allocate(state.physical.id, carrier)
            } else if pane {
                visual.pane = true;
                content_panes::allocate(state.physical.id, pane_carrier)
            } else if wall_overlay {
                // The stock wall keeps the client's collision and fluid state.
                visual.wall = Some(content_walls::WallSelector::from_state(state.physical.id));
                (state.physical.id, state.physical.id)
            } else if stairs {
                let result =
                    crate::content_stairs::allocate(state, corners, straights, !block_has_tints);
                if state.visual.logical_model {
                    logical_overflowed += 1;
                }
                result
            } else if slab.is_some() {
                let props = SlabProperties::from_state_id(state.physical.id);
                let shared_cube = (props.r#type
                    == pumpkin_data::block_properties::SlabType::Double
                    && !props.waterlogged)
                    .then(|| {
                        let look = CarrierLookRef::from_state(
                            &block_id,
                            &block.model_tints,
                            block_has_sound,
                            state,
                            is_connected,
                        );
                        assigned.get(&look)
                    })
                    .flatten();
                let visual = &mut state.visual;
                shared_cube.unwrap_or_else(|| {
                    let (carrier, replacement) =
                        slab_carrier.unwrap_or(crate::content_slab::DISPLAY_CARRIER);
                    if slab_carrier.is_none() {
                        if !block_has_tints && visual.rotating_model.is_empty() {
                            visual.logical_model = true;
                            logical_overflowed += 1;
                        } else {
                            visual.rotating_model = std::mem::take(&mut visual.model);
                            visual.bounded = true;
                        }
                    }
                    (props.to_state_id(carrier), props.to_state_id(replacement))
                })
            } else {
                let solid_cube = is_plain_solid_cube(state);
                let look = CarrierLookRef::from_state(
                    &block_id,
                    &block.model_tints,
                    block_has_sound,
                    state,
                    is_connected,
                );
                let hash = look.hash_u64();
                if let Some(existing) = assigned.get_with_hash(hash, &look) {
                    existing
                } else {
                    let carrier = if solid_cube {
                        if block_default_entity {
                            next_unclaimed(&mut dry_leaves, &mut claimed)
                                .or_else(|| next_unclaimed(&mut full_cube_iter, &mut claimed))
                                .or_else(|| next_unclaimed(&mut non_cube_iter, &mut claimed))
                        } else {
                            next_unclaimed(&mut full_cube_iter, &mut claimed)
                                .or_else(|| next_unclaimed(&mut non_cube_iter, &mut claimed))
                        }
                    } else {
                        next_unclaimed(&mut non_cube_iter, &mut claimed)
                            .or_else(|| next_unclaimed(&mut full_cube_iter, &mut claimed))
                    };
                    if let Some(carrier) = carrier {
                        write_carrier_look_key(&mut key_buf, &look);
                        let raw = carrier.0.as_u16();
                        if saved_carriers.get(key_buf.as_str()).copied() != Some(raw) {
                            saved_carriers.insert(key_buf.clone(), raw);
                            *carriers_dirty = true;
                        }
                        assigned.insert_with_hash(hash, look.to_owned(), carrier);
                        carrier
                    } else {
                        let visual = &mut state.visual;
                        if visual.rotating_model.is_empty()
                            && !block_has_tints
                            && visual.beacon_color.is_none()
                            && !is_connected
                        {
                            visual.logical_model = true;
                            logical_overflowed += 1;
                            if solid_cube {
                                overflow_opaque
                            } else if state.physical.id.is_waterlogged() {
                                overflow_non_solid_wet
                            } else {
                                overflow_non_solid_dry
                            }
                        } else {
                            if visual.rotating_model.is_empty() {
                                visual.rotating_model = std::mem::take(&mut visual.model);
                                visual.bounded = true;
                                visual.orientation =
                                    content_pack::blockstate_orientation(visual.x, visual.y);
                            } else {
                                visual.overflow_body = std::mem::take(&mut visual.model);
                            }
                            overflowed += 1;
                            overflow_opaque
                        }
                    }
                }
            };
            let visual = &state.visual;
            if visual.beacon_color.is_some() && carrier == replacement {
                return Err(io::Error::other("beacon color requires a reserved carrier"));
            }
            check_beacon_carrier(&mut beacon_carriers, carrier, visual.beacon_color)?;
            let model_carrier = carrier != replacement
                && !visual.model.is_empty()
                && visual.rotating_model.is_empty()
                && !visual.logical_model
                && !visual.pane
                && visual.wall.is_none();
            if !block.model_tints.is_empty() && !model_carrier {
                let position_tinted_display = !visual.pane
                    && (visual.wall.is_some()
                        || visual.multipart
                        || (visual.bounded
                            && !visual.rotating_model.is_empty()
                            && visual.overflow_body.is_empty()))
                    && block
                        .model_tints
                        .values()
                        .all(|tint| tint.position_noise.is_some());
                if !visual.multipart && !position_tinted_display {
                    return Err(io::Error::other(format!(
                        "{} requires a reserved block-model carrier for its tint",
                        block.id
                    )));
                }
            }
            let carrier_tints = if model_carrier {
                &block.model_tints
            } else {
                &empty_tints
            };
            if model_tint_carriers
                .entry(carrier)
                .or_insert_with(|| carrier_tints.clone())
                != carrier_tints
            {
                return Err(io::Error::other(
                    "custom model tints exceed distinct carrier slots",
                ));
            }
            states.push(StateDefinition {
                physical: state.physical,
                luminance: state.luminance,
                face_support: state.face_support,
                connections: state.connections,
                predicates: content::StatePredicates {
                    retained_fluid: state.retained_source.is_some(),
                    ..state.predicates.clone().unwrap_or_default()
                },
                water_fill: state.water_fill,
                random_ticks: block.random_tick.is_some()
                    || matches!(block.copper_stage, Some(0..=2))
                    || state
                        .physical
                        .id
                        .to_block()
                        .has_tag(&tag::Block::MINECRAFT_LEAVES)
                        && state
                            .properties
                            .get("persistent")
                            .is_some_and(|value| value == "false"),
                carrier,
                carrier_replacement: (carrier != replacement).then_some(replacement),
                properties: std::mem::take(&mut state.properties),
                shape: std::mem::take(&mut state.shape),
            });
        }
        definitions.push(BlockDefinition {
            name: block.id.clone(),
            display_name: block.name.clone(),
            entity: (!block.entity.is_empty()).then(|| block.entity.clone()),
            lazy_entity: block.default_entity
                && !block.entity.is_empty()
                && block.active_entity_tick_end.is_none(),
            item_carrier: sign_carrier.unwrap_or(&Item::PAPER),
            item_alias: block.item_alias.clone(),
            item_components: block.item_components.take().unwrap_or_default(),
            material: block.material.take(),
            fire: block.fire,
            experience: block.mining_experience.take(),
            states,
        });
    }
    if logical_overflowed > 0 {
        tracing::info!(
            "moddedmc: {logical_overflowed} custom block states use companion logical block models"
        );
    }
    if overflowed > 0 {
        tracing::warn!(
            "moddedmc: {overflowed} custom block states exceed the stock carrier pool and are drawn with display entities"
        );
    }
    Ok(definitions)
}

fn check_beacon_carrier(
    colors: &mut HashMap<BlockStateId, Option<u32>>,
    carrier: BlockStateId,
    color: Option<u32>,
) -> io::Result<()> {
    if *colors.entry(carrier).or_insert(color) != color {
        return Err(io::Error::other(
            "custom beacon colors exceed distinct carrier slots",
        ));
    }
    Ok(())
}

const REGISTRY_IDS: &str = "moddedmc/registry.dat";

fn open_registry(
    path: &Path,
    saved_ids: content::SavedIds,
    blocks: &mut [(usize, Registration)],
    items: &[ItemDefinition],
    fluids: &[content::FluidDefinition],
) -> io::Result<content::Registry> {
    let carriers_path = path.join(CARRIER_ASSIGNMENTS);
    let mut saved_carriers = read_saved_carriers(&carriers_path);
    let mut carriers_dirty = false;
    let definitions = block_definitions_tracked(blocks, &mut saved_carriers, &mut carriers_dirty)?;
    if carriers_dirty {
        save_carriers(&carriers_path, &saved_carriers)?;
    }
    drop(saved_carriers);
    let find_block_index = |cursor: &std::cell::Cell<usize>, name: &str| -> Option<usize> {
        let cur = cursor.get();
        if let Some((_, b)) = blocks.get(cur)
            && b.id == name
        {
            return Some(cur);
        }
        let next = cur + 1;
        if let Some((_, b)) = blocks.get(next)
            && b.id == name
        {
            cursor.set(next);
            return Some(next);
        }
        let found = blocks
            .binary_search_by(|(_, b)| b.id.as_str().cmp(name))
            .ok()?;
        cursor.set(found);
        Some(found)
    };
    let comparator_cursor = std::cell::Cell::new(0usize);
    let physics_cursor = std::cell::Cell::new(0usize);
    let mut registry = content::Registry::open_with_saved_ids(
        &path.join(REGISTRY_IDS),
        saved_ids,
        &definitions,
        items,
        fluids,
        |name, state_index| {
            let block = &blocks[find_block_index(&comparator_cursor, name)?].1;
            block
                .comparator_output
                .map_or(block.states[state_index].comparator_output, |_| Some(0))
        },
        |name| blocks[find_block_index(&physics_cursor, name)?].1.physics,
    )?;
    for (_, block) in blocks.iter() {
        if block.potted_plant {
            let plant = block
                .item_alias
                .as_deref()
                .ok_or_else(|| io::Error::other("missing flower pot plant item"))?;
            registry.add_flower_pot(&block.id, plant)?;
        }
        if let Some(profile) = &block.sound_profile {
            registry.set_sound_profile(&block.id, profile.clone())?;
        }
        let registered = registry
            .block(&block.id)
            .ok_or_else(|| io::Error::other("custom block missing after registration"))?;
        if let Some(stripped) = &block.stripped_to {
            registry.add_axe_stripping(&block.id, stripped)?;
        }
        for (state, definition) in registered.states.iter().zip(&block.states) {
            if let Some(color) = definition.map_color {
                registry.set_state_map_color(state.id, color)?;
            }
            if let Some(outline) = &definition.outline_shape {
                registry.set_outline_shape(state.id, outline.clone())?;
            }
            if definition.visual.logical_model {
                registry.set_logical_model(state.id)?;
            }
            if let Some(envelope) = &definition.collision_envelope {
                registry.include_collision_envelope(envelope);
            }
        }
        install_retained_sources(&mut registry, &block.states, registered.states)?;
        if let Some(ids) = &block.copper_ids {
            registry.add_copper_family(ids.each_ref().map(String::as_str))?;
        }
    }
    crate::content_ladders::reserve_carriers(&mut registry, &definitions)?;
    assign_block_display_carriers(blocks, &definitions, &mut registry)?;
    // Freeing the definitions takes about 0.1 s with the full pack, so it leaves the boot thread.
    rayon::spawn(move || drop(definitions));
    Ok(registry)
}

fn install_retained_sources(
    registry: &mut content::Registry,
    states: &[RegisteredState],
    installed: &[BlockState],
) -> io::Result<()> {
    for (wet, definition) in installed.iter().zip(states) {
        let Some(entry) = &definition.retained_source else {
            continue;
        };
        // Materializing the block definitions moved the staging property maps.
        // Match the exact dry selector against the installed registry instead.
        let dry = installed
            .iter()
            .find(|dry| {
                registry.state(dry.id.as_u32()).is_some_and(|state| {
                    state.properties.iter().eq(entry
                        .dry
                        .iter()
                        .map(|(key, value)| (key.as_str(), value.as_str())))
                })
            })
            .ok_or_else(|| io::Error::other("missing owned dry fluid-container state"))?;
        registry.add_retained_source(dry.id, wet.id, &entry.source)?;
    }
    Ok(())
}

fn assign_block_display_carriers(
    blocks: &mut [(usize, Registration)],
    definitions: &[BlockDefinition],
    registry: &mut content::Registry,
) -> io::Result<()> {
    let placed: HashSet<_> = definitions
        .iter()
        .flat_map(|block| block.states.iter().map(|state| state.carrier))
        .collect();
    let mut spare =
        crate::content_stairs::corner_aliases().filter(|(carrier, _)| !placed.contains(carrier));
    let mut by_model = HashMap::new();
    for (_, block) in blocks {
        let registered = registry
            .block(&block.id)
            .ok_or_else(|| io::Error::other("custom block missing after registration"))?;
        for (state, definition) in registered.states.iter().zip(&mut block.states) {
            let visual = &mut definition.visual;
            if !visual.bounded && visual.overflow_body.is_empty() {
                continue;
            }
            let look = (
                if visual.overflow_body.is_empty() {
                    visual.rotating_model.clone()
                } else {
                    visual.overflow_body.clone()
                },
                visual.x,
                visual.y,
                visual.uvlock,
            );
            if let Some((carrier, replacement)) =
                *by_model.entry(look).or_insert_with(|| spare.next())
            {
                registry.set_block_display_carrier(state.id, carrier, replacement)?;
                visual.block_display_carrier = Some(carrier);
            }
        }
    }
    if by_model.values().any(Option::is_none) {
        tracing::warn!("moddedmc: stock block display carriers exhausted");
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "install the registry, callbacks, and pack together"
)]
pub fn open_world(path: &Path, config: &mut AdvancedConfiguration) -> io::Result<()> {
    // Pumpkin's update check points at upstream Pumpkin releases, which cannot load moddedMC mods;
    // moddedMC servers update through the app or a new pack build instead.
    config.update_checker.enabled = false;
    config.update_checker.notify_ops_on_join = false;
    let _ = pumpkin_core::server::install_world_recovery_hook(
        crate::menu_checkpoint::transfer::recover_startup,
    );
    let ids = path.join(REGISTRY_IDS);
    // Parsing the saved ids takes about 0.2 s with the full pack, so it overlaps mod loading.
    let saved_ids = std::thread::spawn(move || content::SavedIds::read(&ids));
    load_mods();
    let no_mods = HashSet::new();
    let loaded_mods = crate::LOADED_MODS.get().unwrap_or(&no_mods);
    // Every check runs before the first world write, so a refused world stays byte-identical.
    let locked = crate::pack_lock::check_packages(Path::new("."), loaded_mods)?;
    crate::world_mods::check(path, loaded_mods)?;
    let Pending {
        mut blocks,
        block_ids: _,
        player_break_outputs,
        non_player_break_outputs,
        protected_breaks,
        piston_block_entity_policies,
        piston_connection_policies,
        mut items,
        item_ids: _,
        ticks,
        external_nbt_ticks,
        replaced,
        native_block_loot,
        content_block_loot,
        neighbor_shapes,
        survival,
        clone_items,
        entity_inside,
        use_on_block,
        pre_use_on_block,
        item_use,
        vanilla_use_on_block,
        bonemeal,
        use_item,
        use_living,
        pre_use_living,
        native_mob_ticks,
        player_placed,
        block_item_placed,
        player_block_placements,
        player_block_mining,
        player_block_permission,
        melee_damage,
        use_block,
        conversion,
        player_will_destroy,
        player_destroyed,
        redstone,
    } = std::mem::take(&mut *lock(&PENDING));
    blocks.sort_by(|(_, a), (_, b)| a.id.cmp(&b.id));
    items.sort_by(|(_, a), (_, b)| a.id.cmp(&b.id));
    #[expect(
        clippy::needless_collect,
        reason = "items and blocks are consumed before the registry is installed"
    )]
    let owners: Vec<(String, usize)> = items
        .iter()
        .map(|(owner, item)| (item.id.clone(), *owner))
        .chain(
            blocks
                .iter()
                .map(|(owner, block)| (block.id.clone(), *owner)),
        )
        .collect();

    let fish_buckets: Vec<_> = items
        .iter_mut()
        .filter_map(|(_, item)| {
            item.fish_bucket
                .take()
                .map(|binding| (item.id.clone(), binding))
        })
        .collect();
    let spawn_eggs = items
        .iter_mut()
        .filter_map(|(_, item)| item.egg_mob.take().map(|mob| (item.id.clone(), mob)))
        .collect();
    let arrow_ammo = items
        .iter_mut()
        .filter_map(|(_, item)| item.arrow.take().map(|arrow| (item.id.clone(), arrow)))
        .collect();
    let ranged_profiles: Vec<_> = items
        .iter_mut()
        .filter_map(|(_, item)| item.ranged.take().map(|profile| (item.id.clone(), profile)))
        .collect();
    let fluid_identities: Vec<_> = items
        .iter_mut()
        .filter_map(|(_, item)| item.fluid_pair.take())
        .collect();
    #[expect(
        clippy::needless_collect,
        reason = "items moves into split_items before registry ids resolve"
    )]
    let dispenser_actions: Vec<_> =
        items
            .iter()
            .filter_map(|(_, item)| item.dispense.map(|callback| (item.id.clone(), callback)))
            .chain(blocks.iter().filter_map(|(_, block)| {
                block.dispense.map(|callback| (block.id.clone(), callback))
            }))
            .collect();
    let item_ticks: Vec<_> =
        items
            .iter_mut()
            .filter_map(|(_, item)| item.item_tick.take().map(|hook| (item.id.clone(), hook)))
            .chain(blocks.iter_mut().filter_map(|(_, block)| {
                block.item_tick.take().map(|hook| (block.id.clone(), hook))
            }))
            .collect();
    let carried_item_ticks: Vec<_> = items
        .iter_mut()
        .filter_map(|(_, item)| {
            item.carried_item_tick
                .take()
                .map(|hook| (item.id.clone(), hook))
        })
        .chain(blocks.iter_mut().filter_map(|(_, block)| {
            block
                .carried_item_tick
                .take()
                .map(|hook| (block.id.clone(), hook))
        }))
        .collect();
    let nested_wearers: Vec<_> = items
        .iter()
        .filter(|(_, item)| item.nested_wearer.active())
        .map(|(_, item)| (item.id.clone(), item.nested_wearer))
        .chain(
            blocks
                .iter()
                .filter(|(_, block)| block.nested_wearer.active())
                .map(|(_, block)| (block.id.clone(), block.nested_wearer)),
        )
        .collect();
    // Names are resolved only after custom item registration allocates final runtime IDs.
    let fixed_potions: Vec<_> = items
        .iter()
        .filter(|(_, item)| item.fixed_potion_finish)
        .map(|(_, item)| item.id.clone())
        .collect();
    let mining_overflow: Vec<_> = items
        .iter_mut()
        .filter_map(|(_, item)| {
            item.mining_overflow
                .take()
                .map(|slots| (item.id.clone(), slots))
        })
        .collect();
    let (item_definitions, item_assets) = split_items(items);
    let fluids: Vec<_> = fluid_identities
        .iter()
        .filter_map(|pair| {
            let native = pair.native.as_ref()?;
            let props = native.properties.base;
            Some(content::FluidDefinition {
                source: pair.source.clone(),
                flowing: pair.flowing.clone(),
                block: native.block.clone(),
                bucket: pair.bucket.clone(),
                flow: pumpkin_data::fluid::FluidFlow {
                    tick_delay: props.tick_delay,
                    drop_off: props.level_decrease,
                    slope_find_distance: props.slope_find_distance,
                },
                source_conversion: props.source_conversion,
                physics: content::FluidPhysics {
                    light_level: native.properties.light_level,
                    fall_distance_modifier: native.properties.fall_distance_modifier,
                    can_push_entity: native.properties.can_push_entity,
                    can_swim: native.properties.can_swim,
                    can_drown: native.properties.can_drown,
                },
                experience_vaporize_on_placement: native
                    .properties
                    .experience_vaporize_on_placement,
            })
        })
        .collect();
    // Geometry classification uses the properties and shapes that move into the registry.
    let runtime_blocks: Vec<_> = {
        use rayon::prelude::*;
        blocks
            .par_iter_mut()
            .map(|(owner, block)| RuntimeBlock::from_registration(*owner, block))
            .collect()
    };
    let saved_ids = saved_ids
        .join()
        .map_err(|_| io::Error::other("saved registry id reader panicked"))??;
    if locked {
        let live: HashSet<&str> = blocks
            .iter()
            .map(|(_, block)| block.id.as_str())
            .chain(item_definitions.iter().map(|item| item.name.as_str()))
            .chain(
                fluids
                    .iter()
                    .flat_map(|fluid| [fluid.source.as_str(), fluid.flowing.as_str()]),
            )
            .collect();
        crate::pack_lock::check_saved_names(path, saved_ids.names(), &live)?;
    }
    crate::world_mods::record(path, loaded_mods)?;
    let registry = open_registry(path, saved_ids, &mut blocks, &item_definitions, &fluids)?;
    for item in &item_assets {
        tracing::info!("moddedmc: registered content item {}", item.id);
    }
    let mut runtime_block_entries = Vec::with_capacity(blocks.len());
    let mut runtime = Runtime {
        blocks: RuntimeBlockTable::default(),
        observable_states: ObservableStates::default(),
        active_entity_tick_types: HashSet::new(),
        collision_callbacks: HashMap::new(),
        landings: HashMap::new(),
        player_break_outputs,
        non_player_break_outputs,
        protected_breaks,
        piston_block_entity_policies,
        piston_connection_policies,
        overlays: Arc::new(content_pack::OverlayTable::default()),
        ticks,
        external_nbt_ticks,
        replaced,
        native_block_loot,
        content_block_loot,
        neighbor_shapes,
        survival,
        clone_items,
        entity_inside,
        use_on_block,
        pre_use_on_block,
        item_use,
        vanilla_use_on_block,
        bonemeal,
        use_item,
        use_living,
        pre_use_living,
        native_mob_ticks,
        player_placed,
        block_item_placed,
        player_block_placements,
        player_block_mining,
        player_block_permission,
        melee_damage,
        use_block,
        conversion,
        player_will_destroy,
        player_destroyed,
        redstone,
        item_owners: ItemOwnerTable::default(),
        dispenser_actions: HashMap::new(),
        item_ticks: HashMap::new(),
        fixed_potion_finish: HashSet::new(),
        carried_item_ticks: HashMap::new(),
        nested_wearers: HashMap::new(),
        fluid_reactions: ResidentFluidReactions::default(),
    };
    let mut assets = Vec::with_capacity(blocks.len());
    let mut registered_state_ids = Vec::new();
    for ((_, block), runtime_block) in blocks.into_iter().zip(runtime_blocks) {
        let entry = registry
            .block(&block.id)
            .ok_or_else(|| io::Error::other("custom block missing after registration"))?;
        for (state, definition) in entry.states.iter().zip(&block.states) {
            registered_state_ids.push(state.id);
            if let Some(scales) = definition.landing {
                runtime.landings.insert(state.id.as_u32(), scales);
            }
            if let Some(callback) = definition.collision_callback {
                runtime
                    .collision_callbacks
                    .insert(state.id.as_u32(), callback);
            }
        }
        if block.active_entity_tick_end.is_some() {
            runtime
                .active_entity_tick_types
                .insert(block.entity.clone());
        }
        runtime_block_entries.push((entry.id.as_u16(), runtime_block));
        tracing::info!(
            "moddedmc: registered content block {} ({} states)",
            block.id,
            entry.states.len()
        );
        assets.push(content_pack::BlockAssets {
            id: block.id,
            item_model: block.item_model,
            has_item: block.item_alias.is_none(),
            model_tints: block.model_tints,
            player_restitution: block.landing_bounce.map(|[living, _]| living.to_bits()),
            states: block.states.into_iter().map(|state| state.visual).collect(),
        });
    }
    runtime.blocks = RuntimeBlockTable::from_entries(runtime_block_entries);
    registry.install()?;
    runtime.fluid_reactions = resolve_fluid_reactions(&fluid_identities)?;
    crate::brewing::install()?;
    crate::worldgen_piece_chests::install()?;
    crate::worldgen_structure_replacements::install()?;
    install_fish_buckets(fish_buckets)?;
    install_spawn_eggs(spawn_eggs)?;
    install_arrow_ammo(arrow_ammo)?;
    let ranged_profiles = ranged_profiles
        .into_iter()
        .map(|(id, profile)| {
            Item::from_registry_key(&id)
                .map(|item| (item.id, profile))
                .ok_or_else(|| io::Error::other("ranged item missing after registration"))
        })
        .collect::<io::Result<HashMap<_, _>>>()?;
    if !ranged_profiles.is_empty()
        && !pumpkin_core::item::items::ranged_profile::install(ranged_profiles)
    {
        return Err(io::Error::other(
            "invalid or repeated ranged item registration",
        ));
    }
    let mining_overflow = mining_overflow
        .into_iter()
        .map(|(id, slots)| {
            Item::from_registry_key(&id)
                .map(|item| (item.id, slots))
                .ok_or_else(|| io::Error::other("mining overflow item missing after registration"))
        })
        .collect::<io::Result<BTreeMap<_, _>>>()?;
    if !pumpkin_core::entity::player::mining_overflow::install(mining_overflow) {
        return Err(io::Error::other("repeated mining overflow registration"));
    }
    let item_owners: Vec<(u16, usize)> = owners
        .into_iter()
        .filter_map(|(id, owner)| Some((Item::from_registry_key(&id)?.id, owner)))
        .collect();
    crate::equipment::install_slot_tags(item_owners.iter().map(|&(id, _)| id))?;
    runtime.item_owners = ItemOwnerTable::from_entries(item_owners);
    runtime.dispenser_actions = dispenser_actions
        .into_iter()
        .filter_map(|(id, callback)| Some((Item::from_registry_key(&id)?.id, callback)))
        .collect();
    for (key, (max_y_exclusive, callback)) in item_ticks {
        let item_id = Item::from_registry_key(&key)
            .ok_or_else(|| io::Error::other("ticking item missing after registration"))?
            .id;
        runtime.item_ticks.insert(
            item_id,
            crate::stacks::ItemTick::new(item_id, key, max_y_exclusive, callback),
        );
    }
    for key in fixed_potions {
        let item = Item::from_registry_key(&key).ok_or_else(|| {
            io::Error::other("registered fixed potion missing after item registration")
        })?;
        runtime.fixed_potion_finish.insert(item.id);
    }
    for (key, callback) in carried_item_ticks {
        let item = Item::from_registry_key(&key)
            .ok_or_else(|| io::Error::other("carried ticking item missing after registration"))?;
        runtime.carried_item_ticks.insert(item.id, callback);
    }
    for (key, hooks) in nested_wearers {
        let item = Item::from_registry_key(&key)
            .ok_or_else(|| io::Error::other("nested wearer item missing after registration"))?;
        runtime.nested_wearers.insert(item.id, hooks);
    }
    runtime.overlays = content_pack::configure(
        &config.networking.java.address,
        &mut config.resource_pack.java,
        &assets,
        &item_assets,
        &fluid_identities
            .iter()
            .filter_map(|pair| pair.native.as_ref())
            .map(|native| content_pack::FluidAssets {
                block: &native.block,
                still: &native.still_texture,
                flow: &native.flow_texture,
            })
            .collect::<Vec<_>>(),
    )?;
    runtime.observable_states = ObservableStates::from_states(
        registered_state_ids
            .into_iter()
            .filter(|&state| {
                if state.is_vanilla() {
                    return false;
                }
                should_observe_state(
                    state.to_state().block_entity_type == content::CUSTOM_ENTITY_TYPE,
                    content::is_lazy_entity(state),
                    runtime.overlays.contains_key(state.as_u32()),
                    runtime.blocks.get(state.to_block().id.as_u16()),
                    &runtime.ticks,
                )
            })
            .map(BlockStateId::as_u32),
    );
    if FLUID_IDENTITIES.set(fluid_identities).is_err() {
        return Err(io::Error::other("fluid identities already installed"));
    }
    install_runtime(runtime)
}

fn piston_block_entity_policy(state: &BlockState) -> bool {
    RUNTIME.get().is_some_and(|runtime| {
        runtime.piston_block_entity_policies.iter().any(|policy| {
            // SAFETY: this callback remains loaded with the host runtime.
            unsafe { policy(state.id.as_u32()) }
        })
    })
}

fn piston_connection_policy(
    from: &BlockState,
    to: &BlockState,
    face: pumpkin_data::BlockDirection,
) -> pumpkin_core::block::blocks::piston::PistonConnection {
    use pumpkin_core::block::blocks::piston::PistonConnection;
    let Some(runtime) = RUNTIME.get() else {
        return PistonConnection::Default;
    };
    let mut decision = PistonConnection::Default;
    for policy in &runtime.piston_connection_policies {
        // SAFETY: the callback remains loaded for this world's host runtime.
        match unsafe { policy(from.id.as_u32(), to.id.as_u32(), face.to_index()) } {
            2 => return PistonConnection::Deny,
            1 => decision = PistonConnection::Connect,
            _ => {}
        }
    }
    decision
}

fn resolve_fluid_reactions(fluids: &[FluidIdentity]) -> io::Result<ResidentFluidReactions> {
    let mut rules = ResidentFluidReactions::default();
    let family = |key| Fluid::from_registry_key(key).map(|fluid| fluid.to_flowing().id);
    let product = |key| {
        let state = Block::from_registry_key(key)?.default_state.id;
        Fluid::fluid_state_of(state).1.is_empty.then_some(state)
    };
    for (pair, native) in fluids
        .iter()
        .filter_map(|pair| Some((pair, pair.native.as_ref()?)))
    {
        if let Some(after) = native.after_fluid_update {
            let id = family(&pair.source).ok_or_else(|| {
                io::Error::other(format!("fluid update family {} missing", pair.source))
            })?;
            rules.after_update.insert(id, after);
        }
        for rule in &native.reactions {
            let (Some(resident), Some(neighbor), Some(source), Some(flowing)) = (
                family(&rule.resident),
                family(&rule.neighbor),
                product(&rule.source_product),
                product(&rule.flowing_product),
            ) else {
                return Err(io::Error::other(format!(
                    "unresolved fluid reaction {rule:?}"
                )));
            };
            if rules
                .products
                .entry(resident)
                .or_default()
                .insert(neighbor, ResidentFluidProducts { source, flowing })
                .is_some()
            {
                return Err(io::Error::other(format!(
                    "duplicate fluid reaction {rule:?}"
                )));
            }
        }
    }
    Ok(rules)
}

fn after_resident_fluid_update(world: &Arc<World>, pos: BlockPos, family: u16) {
    let Some(after) = RUNTIME
        .get()
        .and_then(|runtime| runtime.fluid_reactions.after_update.get(&family))
    else {
        return;
    };
    // SAFETY: the installed package remains loaded; this world is borrowed through the call.
    unsafe { after(ptr::from_ref(world.as_ref()).cast(), abi_pos(pos)) };
}

fn install_runtime(runtime: Runtime) -> io::Result<()> {
    let has_item_ticks = !runtime.item_ticks.is_empty();
    let has_carried_item_ticks = !runtime.carried_item_ticks.is_empty()
        || runtime
            .nested_wearers
            .values()
            .any(|hooks| hooks.container_slots.is_some());
    let has_piston_block_entity_policies = !runtime.piston_block_entity_policies.is_empty();
    let has_piston_connection_policies = !runtime.piston_connection_policies.is_empty();
    let has_conversion = !runtime.conversion.is_empty();
    let has_native_block_loot =
        !runtime.native_block_loot.is_empty() || !runtime.content_block_loot.is_empty();
    let has_collision_callbacks = !runtime.collision_callbacks.is_empty();
    let has_fluid_reactions = !runtime.fluid_reactions.products.is_empty()
        || !runtime.fluid_reactions.after_update.is_empty();
    if RUNTIME.set(runtime).is_err()
        || (has_fluid_reactions
            && !pumpkin_core::block::fluid::resident_reactions::install(
                pumpkin_core::block::fluid::resident_reactions::ResidentFluidHooks {
                    has_rules: |family| {
                        RUNTIME
                            .get()
                            .is_some_and(|r| r.fluid_reactions.products.contains_key(&family))
                    },
                    product: |resident, neighbor, source| {
                        let products = RUNTIME
                            .get()?
                            .fluid_reactions
                            .products
                            .get(&resident)?
                            .get(&neighbor)?;
                        Some(if source {
                            products.source
                        } else {
                            products.flowing
                        })
                    },
                    after_update: after_resident_fluid_update,
                },
            ))
        || (has_piston_block_entity_policies
            && !pumpkin_core::block::blocks::piston::piston::install_piston_block_entity_policy(
                piston_block_entity_policy,
            ))
        || (has_piston_connection_policies
            && !pumpkin_core::block::blocks::piston::install_piston_connection_policy(
                piston_connection_policy,
            ))
        || !install_content_behaviour(Arc::new(Behaviour))
        || !install_native_upper_placement(select_upper_placement)
        || !pumpkin_core::item::items::bucket::install_native_fluid_placement_hook(
            native_fluid_placement,
        )
        || (has_item_ticks
            && !pumpkin_core::entity::item::install_item_tick_hooks(crate::stacks::item_tick_hook))
        || (has_carried_item_ticks
            && !pumpkin_core::item::registry::install_inventory_tick_hook(
                has_carried_item_tick,
                carried_item_tick,
            ))
        || !crate::interaction::install()
        || !install_entity_added_hook(on_entity_added)
        || !pumpkin_core::world::entity_tracker::install_java_pairing_hook(|client, entity| {
            crate::mob_presentation::send_identity(client, entity);
            crate::display_spin::send_on_pairing(client, entity);
        })
        || !crate::private_container::install()
        || !pumpkin_core::entity::falling::install_content_landing(crate::falling_blocks::land)
        || !pumpkin_core::entity::falling::install_stateless_falling(
            pumpkin_core::entity::falling::StatelessFallingHooks {
                placement: stateless_fall_placement,
                contact: |world, flight| stateless_fall_contact(world, &flight),
            },
        )
        || (has_collision_callbacks
            && !pumpkin_core::world::install_entity_collision_shape(entity_collision_shape))
        || !pumpkin_core::world::game_event::install_game_event_observer(
            crate::entities::observe_game_event,
        )
        || !crate::mobs::install_structure_mobs()
        || !crate::mobs::install_natural_spawns()
        || !crate::mobs::install_breeding()
        || !crate::mobs::install_egg_laying()
        || (has_conversion && !container_conversion::install(propose_container_conversion))
        || (has_native_block_loot
            && !pumpkin_core::block::install_block_loot_transform(transform_native_block_loot))
        || !engine::observe(observe)
        || !engine::observe_chunks(observe_chunk)
    {
        return Err(io::Error::other("content hooks already installed"));
    }
    Ok(())
}

fn transform_native_block_loot(
    world: &World,
    position: BlockPos,
    state: BlockStateId,
    entity: Option<&NbtCompound>,
    stacks: Vec<ItemStack>,
) -> Vec<ItemStack> {
    let Some(runtime) = RUNTIME.get() else {
        return stacks;
    };
    let content_callback = owner(state).and_then(|owner| runtime.content_block_loot.get(&owner));
    if content_callback.is_none() && runtime.native_block_loot.is_empty() {
        return stacks;
    }
    let entity = entity.map(|saved| Nbt::from(saved.clone()).write_canonical());
    if entity
        .as_ref()
        .is_some_and(|bytes| bytes.len() > abi::MAX_BLOCK_ENTITY_BYTES)
    {
        return stacks;
    }
    let entity = entity.as_deref().unwrap_or_default();
    let raw = ptr::from_ref(world).cast();
    let pos = abi_pos(position);
    let mut drops = Vec::with_capacity(stacks.len());
    for stack in stacks {
        let replacement = content_callback.and_then(|callback| {
            replace_content_drop(raw, pos, state.as_u32(), entity, &stack, *callback)
        });
        let originals = std::iter::once(stack).take(usize::from(replacement.is_none()));
        for stack in originals.chain(replacement.into_iter().flatten()) {
            if let Some(stack) = transform_native_stack(
                raw,
                pos,
                state.as_u32(),
                entity,
                stack,
                runtime.native_block_loot.values().copied(),
            ) {
                drops.push(stack);
            }
        }
    }
    drops
}

fn replace_content_drop(
    world: WorldRef,
    position: Pos,
    state: u32,
    entity: &[u8],
    original: &ItemStack,
    callback: abi::ContentBlockLootFn,
) -> Option<Vec<ItemStack>> {
    let stack = Nbt::from(original.to_nbt()?).write_canonical();
    if stack.len() > abi::MAX_STACK_BYTES {
        return None;
    }
    let mut replacement = Some(Vec::<ItemStack>::new());
    let sink = Sink {
        ctx: ptr::from_mut(&mut replacement).cast(),
        put: collect_content_drops,
    };
    // SAFETY: the world, inputs and sink are borrowed synchronously.
    if unsafe {
        callback(
            world,
            position,
            state,
            Str::new(entity),
            Str::new(&stack),
            sink,
        )
    } {
        replacement
    } else {
        None
    }
}

unsafe extern "C" fn collect_content_drops(ctx: *mut c_void, key: u64, bytes: Str) {
    // SAFETY: the host supplied this live result slot for the callback.
    let output = unsafe { &mut *ctx.cast::<Option<Vec<ItemStack>>>() };
    let Some(stacks) = output else { return };
    if key == stacks.len() as u64
        && stacks.len() < abi::MAX_BLOCK_BREAK_DROPS
        && let Some(stack) = crate::stacks::read_stack(bytes)
            .filter(|stack| !stack.is_empty() && stack.item_count <= stack.get_max_stack_size())
    {
        stacks.push(stack);
    } else {
        *output = None;
    }
}

fn transform_native_stack(
    world: WorldRef,
    position: Pos,
    state: u32,
    entity: &[u8],
    mut stack: ItemStack,
    callbacks: impl IntoIterator<Item = abi::NativeBlockLoot>,
) -> Option<ItemStack> {
    for callback in callbacks {
        let Some(saved) = stack.to_nbt() else {
            break;
        };
        let bytes = Nbt::from(saved).write_canonical();
        if bytes.len() > abi::MAX_STACK_BYTES {
            break;
        }
        let mut replacement: Result<Option<ItemStack>, ()> = Ok(None);
        let sink = Sink {
            ctx: ptr::from_mut(&mut replacement).cast(),
            put: collect_native_stack,
        };
        // SAFETY: all inputs and the output sink are borrowed synchronously.
        match unsafe {
            callback(
                world,
                position,
                state,
                Str::new(entity),
                Str::new(&bytes),
                sink,
            )
        } {
            1 => {
                if let Ok(Some(item)) = replacement {
                    stack = item;
                }
            }
            2 => return None,
            _ => {}
        }
    }
    Some(stack)
}

pub unsafe extern "C" fn collect_native_stack(ctx: *mut c_void, key: u64, bytes: Str) {
    // SAFETY: the callback's sink points to the live result slot.
    let output = unsafe { &mut *ctx.cast::<Result<Option<ItemStack>, ()>>() };
    if key != 0 || !matches!(output, Ok(None)) {
        *output = Err(());
        return;
    }
    *output = crate::stacks::read_stack(bytes)
        .filter(|stack| !stack.is_empty() && stack.item_count <= stack.get_max_stack_size())
        .map(Some)
        .ok_or(());
}

pub static CONTAINER_CONVERSION: abi::ContainerConversionV1 = abi::ContainerConversionV1 {
    size: size_of::<abi::ContainerConversionV1>(),
    register: register_container_conversion,
    extended_families: conversion_extended_families,
    register_ignoring_world_border: register_conversion_ignoring_world_border,
    queue_loaded: queue_loaded_conversion,
    convert_populated,
    queue_populated,
};

unsafe extern "C" fn convert_populated(
    raw: WorldRef,
    owner: Str,
    bounds: *const [Pos; 2],
    callback: abi::ContainerConversionFn,
) -> i32 {
    // SAFETY: the caller borrows the world, owner string and optional corners.
    let (Some(world), Some(runtime)) = (unsafe { world(raw) }, RUNTIME.get()) else {
        return -1;
    };
    if !(1..=128).contains(&owner.len) || owner.ptr.is_null() {
        return -1;
    }
    // SAFETY: the borrowed owner descriptor has a checked pointer and length.
    let owner = unsafe { owner.str() };
    let Some(owner_index) = conversion_owner(runtime, owner) else {
        return -1;
    };
    // SAFETY: a non-null bounds pointer refers to two borrowed positions.
    let bounds = unsafe { bounds.as_ref() }.map(|[lo, hi]| (block_pos(*lo), block_pos(*hi)));
    let positions = if let Some((lo, hi)) = bounds
        && lo == hi
    {
        vec![lo]
    } else {
        container_conversion::loaded_positions(world, bounds)
    };
    let count = positions
        .into_iter()
        .filter(|pos| populated_at(world, owner_index, *pos, callback))
        .count();
    i32::try_from(count).unwrap_or(i32::MAX)
}

fn conversion_owner(runtime: &Runtime, owner: &str) -> Option<usize> {
    runtime
        .conversion
        .keys()
        .copied()
        .find(|&index| crate::module(index).is_some_and(|native| native.id == owner))
}

fn populated_at(
    world: &World,
    owner: usize,
    pos: BlockPos,
    callback: abi::ContainerConversionFn,
) -> bool {
    container_conversion::populated(world, pos, |state, source| {
        let bytes = Nbt::from(source.clone()).write_canonical();
        if bytes.len() > abi::MAX_BLOCK_ENTITY_BYTES {
            return None;
        }
        let candidate = abi::ConversionCandidate {
            world: ptr::from_ref(world).cast(),
            position: abi_pos(pos),
            state: state.as_u32(),
            nbt: Str::new(&bytes),
        };
        let mut output: Result<Option<(BlockStateId, NbtCompound)>, ()> = Ok(None);
        let sink = Sink {
            ctx: ptr::from_mut(&mut output).cast(),
            put: collect_container_conversion,
        };
        // SAFETY: the descriptors borrow the source and output for this call.
        if unsafe { callback(&raw const candidate, sink) } != abi::CONVERSION_REPLACE {
            return None;
        }
        output.ok().flatten().filter(|(state, _)| {
            runtime_block(state.to_block().id).is_some_and(|block| block.owner() == owner)
        })
    })
}

unsafe extern "C" fn queue_populated(
    raw: WorldRef,
    owner: Str,
    bounds: *const [Pos; 2],
    callback: abi::ContainerConversionFn,
) -> bool {
    static JOB: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    // SAFETY: world and descriptors are borrowed only for submission.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    let (Some(server), Some(runtime)) = (world.server.upgrade(), RUNTIME.get()) else {
        return false;
    };
    if !(1..=128).contains(&owner.len) || owner.ptr.is_null() || server.stop_token.is_cancelled() {
        return false;
    }
    // SAFETY: both descriptors are checked or nullable and copied for the job.
    let owner = unsafe { owner.str() };
    let Some(owner_index) = conversion_owner(runtime, owner) else {
        return false;
    };
    // SAFETY: a non-null bounds pointer refers to two borrowed positions.
    let bounds = unsafe { bounds.as_ref() }.map(|[lo, hi]| (block_pos(*lo), block_pos(*hi)));
    let Ok(permit) = JOB.try_acquire() else {
        return false;
    };
    let owner_name = owner.to_owned();
    let stop = server.stop_token.clone();
    server.spawn_task(async move {
        let _permit = permit;
        let mut converted = 0usize;
        for pos in container_conversion::loaded_positions(&world, bounds) {
            if stop.is_cancelled() { return; }
            converted += usize::from(populated_at(&world, owner_index, pos, callback));
            tokio::task::yield_now().await;
        }
        let chunks = match world.level.saved_chunk_positions().await {
            Ok(chunks) => chunks,
            Err(error) => {
                tracing::warn!(owner = %owner_name, converted, %error, "could not finish populated container conversion");
                return;
            }
        };
        for chunk in chunks {
            if stop.is_cancelled() { return; }
            if bounds.is_some_and(|(lo, hi)| {
                let (lo, hi) = (lo.chunk_position(), hi.chunk_position());
                !(lo.x..=hi.x).contains(&chunk.x) || !(lo.y..=hi.y).contains(&chunk.y)
            }) {
                continue;
            }
            let (positions, needs_neighbors) = match world.level.read_chunk_snapshot(chunk, |data, _| {
                (
                    container_conversion::saved_populated_positions(data, bounds),
                    data.has_pending_post_processing(),
                )
            }).await {
                Ok(Some((positions, needs_neighbors))) if !positions.is_empty() => (positions, needs_neighbors),
                Ok(_) => continue,
                Err(error) => {
                    tracing::warn!(owner = %owner_name, ?chunk, %error, "skipping unavailable container conversion chunk");
                    continue;
                }
            };
            let _ticket = world.chunk_load_ticket(chunk, false);
            // Generation post-processing waits for a full 3-by-3 neighborhood.
            let mut neighbor_tickets = Vec::new();
            if needs_neighbors {
                for dx in -1..=1 {
                    for dz in -1..=1 {
                        if (dx, dz) != (0, 0) {
                            neighbor_tickets.push(world.chunk_load_ticket(
                                Vector2::new(chunk.x + dx, chunk.y + dz),
                                false,
                            ));
                        }
                    }
                }
            }
            let ready = async {
                while !world.level.read_chunk_sync(&chunk, |chunk| !chunk.has_pending_post_processing()).unwrap_or(false) {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            };
            tokio::select! {
                () = stop.cancelled() => return,
                result = tokio::time::timeout(std::time::Duration::from_secs(20), ready) => {
                    if result.is_err() {
                        tracing::warn!(owner = %owner_name, ?chunk, "populated container conversion chunk did not become ready");
                        continue;
                    }
                }
            }
            for pos in positions {
                converted += usize::from(populated_at(&world, owner_index, pos, callback));
            }
            drop(neighbor_tickets);
            tokio::task::yield_now().await;
        }
        tracing::info!(owner = %owner_name, dimension = %world.dimension.minecraft_name, converted, "finished populated container conversion");
    });
    true
}

unsafe extern "C" fn queue_loaded_conversion(raw: WorldRef, pos: Pos, radius: i32) -> i32 {
    // SAFETY: the world is borrowed for the call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let area = match radius {
        -1 => None,
        0.. => Some((block_pos(pos).chunk_position(), radius as u32)),
        _ => return -1,
    };
    i32::try_from(world.queue_loaded_block_entity_migrations(area)).unwrap_or(i32::MAX)
}

const unsafe extern "C" fn conversion_extended_families() -> bool {
    true
}

unsafe extern "C" fn register_container_conversion(
    reg: Reg,
    callback: abi::ContainerConversionFn,
) -> i32 {
    // SAFETY: the ABI caller supplies the current staging registration.
    unsafe { stage_container_conversion(reg, callback, false) }
}

unsafe extern "C" fn register_conversion_ignoring_world_border(
    reg: Reg,
    callback: abi::ContainerConversionFn,
) -> i32 {
    // SAFETY: the ABI caller supplies the current staging registration.
    unsafe { stage_container_conversion(reg, callback, true) }
}

unsafe fn stage_container_conversion(
    reg: Reg,
    callback: abi::ContainerConversionFn,
    ignore_world_border: bool,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration handle is borrowed for this call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.conversion;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(ConversionHook {
        callback,
        ignore_world_border,
    });
    code::OK
}

fn propose_container_conversion(
    world: &World,
    pos: BlockPos,
    state: BlockStateId,
    source: &NbtCompound,
) -> container_conversion::Proposal {
    use container_conversion::Proposal;

    let Some(runtime) = RUNTIME.get() else {
        return Proposal::Pass;
    };
    let bytes = Nbt::from(source.clone()).write_canonical();
    if bytes.len() > abi::MAX_BLOCK_ENTITY_BYTES {
        return Proposal::Pass;
    }
    let candidate = abi::ConversionCandidate {
        world: ptr::from_ref(world).cast(),
        position: abi_pos(pos),
        state: state.as_u32(),
        nbt: Str::new(&bytes),
    };
    for (&owner, hook) in &runtime.conversion {
        let mut output: Result<Option<(BlockStateId, NbtCompound)>, ()> = Ok(None);
        let sink = Sink {
            ctx: ptr::from_mut(&mut output).cast(),
            put: collect_container_conversion,
        };
        // SAFETY: the candidate and sink are borrowed for the synchronous callback.
        match unsafe { (hook.callback)(&raw const candidate, sink) } {
            abi::CONVERSION_PASS => {}
            abi::CONVERSION_REPLACE => {
                if let Ok(Some((state, nbt))) = output
                    && runtime_block(state.to_block().id)
                        .is_some_and(|block| block.owner() == owner)
                {
                    return if hook.ignore_world_border {
                        Proposal::ReplaceIgnoringBorder(state, nbt)
                    } else {
                        Proposal::Replace(state, nbt)
                    };
                }
                return Proposal::Defer;
            }
            _ => return Proposal::Defer,
        }
    }
    Proposal::Pass
}

unsafe extern "C" fn collect_container_conversion(ctx: *mut c_void, key: u64, bytes: Str) {
    // SAFETY: the synchronous proposal supplied a live output slot.
    let output = unsafe { &mut *ctx.cast::<Result<Option<(BlockStateId, NbtCompound)>, ()>>() };
    if !matches!(output, Ok(None)) || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&bytes.len) {
        *output = Err(());
        return;
    }
    let state = u32::try_from(key)
        .ok()
        .and_then(BlockStateId::from_runtime_id);
    // SAFETY: the mod lends the replacement NBT to the sink for this call.
    *output = state
        .zip(read_nbt(unsafe { bytes.bytes() }))
        .map(Some)
        .ok_or(());
}

fn on_entity_added(_world: &World, entity: &Arc<dyn EntityBase>) {
    crate::mob_ai::attach(entity);
    crate::native_entity::attach(entity);
}

struct Behaviour;

fn native_chest_behaviour(block: &Block) -> Option<&'static dyn BlockBehaviour> {
    let template = registered_chest_template(block)?;
    if template == &Block::TRAPPED_CHEST {
        Some(&TrappedChestBlock)
    } else {
        Some(&ChestBlock)
    }
}

fn native_container_behaviour(block: &Block) -> Option<&'static dyn BlockBehaviour> {
    if is_registered_furnace(block) {
        return Some(&FurnaceBlock);
    }
    native_chest_behaviour(block)
}

#[allow(clippy::too_many_arguments)]
fn placement_context(
    world: &World,
    block: &Block,
    existing: BlockStateId,
    position: BlockPos,
    player: &Player,
    packet: &SUseItemOn,
    replacing_same: bool,
    water_source: bool,
) -> Option<abi::PlacementContext> {
    let hit = [
        packet.cursor_pos.x,
        packet.cursor_pos.y,
        packet.cursor_pos.z,
    ];
    if hit.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let face = BlockDirection::try_from(packet.face.0).ok()?;
    let entity = player.get_entity();
    Some(abi::PlacementContext {
        world: ptr::from_ref(world).cast(),
        default_state: block.default_state.id.as_u32(),
        existing_state: existing.as_u32(),
        position: abi_pos(position),
        clicked_position: abi_pos(packet.position),
        hit,
        clicked_face: face.to_index(),
        sneak: entity.is_sneaking(),
        yaw: entity.yaw.load(),
        pitch: entity.pitch.load(),
        replacing_same,
        water_source,
    })
}

/// Inspect registration metadata without opening the provider's live output view.
pub fn declares_item_handler(block: &Block) -> bool {
    runtime_block(block.id)
        .and_then(RuntimeBlock::callbacks)
        .is_some_and(|callbacks| {
            callbacks.item_input.is_some()
                || callbacks.item_output.is_some_and(|(slots, _)| slots != 0)
                || callbacks.item_output_view.is_some()
        })
}

fn item_input(block: &Block) -> Option<abi::ItemInputFn> {
    RUNTIME
        .get()?
        .blocks
        .get(block.id.as_u16())?
        .callbacks()?
        .item_input
}

pub fn item_insert_plan(block: &Block) -> Option<abi::ContainerInsertPlanFn> {
    runtime_block(block.id)?.callbacks()?.item_insert_plan
}

pub fn item_extract_plan(block: &Block) -> Option<abi::ContainerExtractPlanFn> {
    runtime_block(block.id)?.callbacks()?.item_extract_plan
}

#[derive(Clone, Copy)]
struct HopperDebitFrame {
    world: WorldRef,
    owner: usize,
    transfer: *const abi::HopperTransfer,
}

thread_local! {
    static HOPPER_DEBIT_FRAME: Cell<Option<HopperDebitFrame>> = const { Cell::new(None) };
}

pub fn admits_hopper_archive_debit(
    world: WorldRef,
    owner: usize,
    native: &abi::LinkedItemSlot,
    removed: Str,
    cells: &[crate::menu_checkpoint::transfer::block::ContentEntitySettlement],
) -> bool {
    let Some(active) = HOPPER_DEBIT_FRAME.get() else {
        return false;
    };
    if active.world != world || active.owner != owner || native.face != abi::NO_FACE {
        return false;
    }
    // SAFETY: this private scope's native descriptor lives through the Hopper callback.
    let transfer = unsafe { &*active.transfer };
    transfer.output_slot < 0
        && native.position == transfer.hopper
        && native.state == transfer.hopper_state
        && native.slot == transfer.hopper_slot
        && hopper_snapshots::same_bytes(transfer.expected, native.expected)
        && hopper_snapshots::same_bytes(transfer.item, removed)
        && cells.iter().any(|cell| {
            cell.position == block_pos(transfer.position)
                && cell.expected.state.as_u32() == transfer.state
        })
}

pub fn item_snapshot_view(block: &Block) -> Option<abi::ContainerSnapshotViewFn> {
    runtime_block(block.id)?.callbacks()?.item_snapshot_view
}

pub fn item_snapshot_capacity(block: &Block) -> Option<abi::ContainerSnapshotCapacityFn> {
    runtime_block(block.id)?.callbacks()?.item_snapshot_capacity
}

/// A pure read/quote may use a different loaded dimension of the active
/// save. It still does not grant entry to that world's legacy callbacks.
pub fn cross_mod_snapshot(world: &World, block: BlockId) -> bool {
    in_save_tick(world)
        && runtime_block(block).is_some_and(|block| {
            TICK_OWNER.with(|owner| owner.get().is_some_and(|owner| owner != block.owner()))
        })
}

pub fn item_output_view(block: &Block) -> Option<(abi::ItemOutputPageFn, abi::ItemOutputLimitFn)> {
    runtime_block(block.id)?.callbacks()?.item_output_view
}

pub fn item_stack_access(
    block: &Block,
) -> Option<(abi::ContentStackInsertFn, abi::ContentStackExtractFn)> {
    runtime_block(block.id)?.callbacks()?.item_stack_access
}

/// Passage observer for this exact frozen registered block (unregistered IDs have none).
pub fn native_rail_callback(block: &Block) -> Option<abi::NativeRailPassFn> {
    runtime_block(block.id)?.callbacks()?.native_rail_pass
}

fn runtime_block(id: BlockId) -> Option<&'static RuntimeBlock> {
    RUNTIME.get()?.blocks.get(id.as_u16())
}

pub fn dispenser_target_callback(state: BlockStateId) -> Option<abi::DispenseTargetFn> {
    runtime_block(state.to_block().id)?
        .callbacks()?
        .dispense_target
}

pub fn owns_content_item(owner: usize, item: u16) -> bool {
    RUNTIME
        .get()
        .is_some_and(|runtime| runtime.item_owners.get(item) == Some(owner))
}

pub fn block_owner(block: &Block) -> Option<&'static str> {
    crate::module(runtime_block(block.id)?.owner()).map(|module| module.id)
}

pub fn tooltip_provider(state: BlockStateId) -> Option<moddedmc_api::block_tooltips::Read> {
    let entry = content::state(state.as_u32())?;
    runtime_block(entry.block.id)?.callbacks()?.tooltip
}

fn survival_callback(block: BlockId) -> Option<abi::ContentCanSurvive> {
    RUNTIME
        .get()?
        .survival
        .get(&runtime_block(block)?.owner())
        .copied()
}

fn native_survives(
    world: &World,
    pos: BlockPos,
    state: BlockStateId,
    callback: Option<abi::ContentCanSurvive>,
) -> bool {
    callback.is_none_or(|callback| {
        // SAFETY: the world is borrowed for this synchronous call and the mod stays loaded.
        unsafe { callback(ptr::from_ref(world).cast(), abi_pos(pos), state.as_u32()) }
    })
}

fn native_neighbor_shape(
    args: &GetStateForNeighborUpdateArgs<'_>,
    callback: abi::ContentNeighborShape,
) -> Option<BlockStateId> {
    let query = abi::NeighborShape {
        world: ptr::from_ref(args.world).cast(),
        position: abi_pos(*args.position),
        state: args.state_id.as_u32(),
        neighbor_position: abi_pos(*args.neighbor_position),
        neighbor_state: args.neighbor_state_id.as_u32(),
        direction: args.direction as u8,
    };
    // SAFETY: query and world are borrowed for the synchronous callback; the mod stays loaded.
    BlockStateId::from_runtime_id(unsafe { callback(&raw const query) })
}

mod farmland_path;

struct DefaultBlockBehaviour;

impl BlockBehaviour for DefaultBlockBehaviour {}

fn has_native_template_tag(block: &Block, template_tag: &'static tag::Tag) -> bool {
    content::physical_state(block.default_state.id)
        .to_block()
        .has_tag(template_tag)
}

fn uses_redstone_lamp(block: &Block) -> bool {
    content::state(block.default_state.id.as_u32())
        .is_some_and(|state| state.physical_state.to_block() == &Block::REDSTONE_LAMP)
}

fn land_on_content(args: OnLandedUponArgs<'_>, multiplier: Option<f32>) {
    if let Some(multiplier) = multiplier {
        args.entity
            .cause_fall_damage(args.entity, args.fall_distance, multiplier);
    } else {
        DefaultBlockBehaviour.on_landed_upon(args);
    }
}

fn is_sign(block: &Block) -> bool {
    sign_kind(block).is_some()
}

pub fn sign_kind(block: &Block) -> Option<&'static str> {
    // Match the engine-backed entity kind, while retaining the registered block ID.
    match content::state(block.default_state.id.as_u32())?.entity? {
        "minecraft:sign" => Some("sign"),
        "minecraft:hanging_sign" => Some("hanging_sign"),
        _ => None,
    }
}

fn initialize_sign_text(world: &World, position: &BlockPos, colors: [Option<DyeColor>; 2]) {
    if colors == [None; 2] {
        return;
    }
    let Some(entity) = world.get_block_entity(position) else {
        return;
    };
    let Some(sign) = SignEntityRef::from_block_entity(&*entity) else {
        return;
    };
    for (front, color) in [false, true].into_iter().zip(colors) {
        if let Some(color) = color {
            sign.get_text(front).set_color(color);
        }
    }
}

impl BlockBehaviour for Behaviour {
    fn on_synced_block_event(&self, args: OnSyncedBlockEventArgs<'_>) -> bool {
        native_chest_behaviour(args.block).is_some_and(|chest| chest.on_synced_block_event(args))
    }

    fn get_screen_handler_factory(
        &self,
        args: GetScreenHandlerFactoryArgs<'_>,
    ) -> Option<Box<dyn pumpkin_inventory::screen_handler::ScreenHandlerFactory>> {
        native_container_behaviour(args.block)?.get_screen_handler_factory(args)
    }

    fn clone_item(
        &self,
        world: &World,
        position: BlockPos,
        state: BlockStateId,
        include_data: bool,
    ) -> Option<ItemStack> {
        let owner = runtime_block(Block::from_state_id(state).id)?.owner();
        let callback = RUNTIME.get()?.clone_items.get(&owner)?;
        let mut replacement: Result<Option<ItemStack>, ()> = Ok(None);
        let sink = Sink {
            ctx: ptr::from_mut(&mut replacement).cast(),
            put: collect_native_stack,
        };
        // SAFETY: the world and sink are borrowed synchronously.
        match unsafe {
            callback(
                ptr::from_ref(world).cast(),
                abi_pos(position),
                state.as_u32(),
                include_data,
                sink,
            )
        } {
            0 => None,
            1 => Some(
                replacement
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| ItemStack::EMPTY.clone()),
            ),
            _ => Some(ItemStack::EMPTY.clone()),
        }
    }

    fn allows_sneak_use(&self, block: &Block) -> bool {
        runtime_block(block.id).is_some_and(RuntimeBlock::allows_sneak_use)
    }

    fn on_landed_upon(&self, args: OnLandedUponArgs<'_>) {
        let block = runtime_block(args.block.id);
        if let Some(callback) = block.and_then(|block| block.callbacks()?.land) {
            let entity = args.entity;
            // SAFETY: the world and entity are borrowed for this synchronous callback.
            unsafe {
                callback(
                    ptr::from_ref(args.world.as_ref()).cast(),
                    abi_pos(args.position),
                    args.state_id.as_u32(),
                    ptr::from_ref(&entity).cast(),
                    args.fall_distance,
                );
            }
        }
        if let Some(scales) = RUNTIME
            .get()
            .and_then(|runtime| runtime.landings.get(&args.state_id.as_u32()))
        {
            args.entity.cause_fall_damage(
                args.entity,
                args.fall_distance * f64::from(scales.distance),
                scales.damage,
            );
            return;
        }
        let multiplier = block.and_then(|block| {
            let cb = block.callbacks()?;
            if cb.landing_bounce.is_some() && args.entity.get_entity().is_sneaking() {
                None
            } else {
                cb.landing_damage_multiplier
            }
        });
        land_on_content(args, multiplier);
    }

    fn update_entity_movement_after_fall_on(
        &self,
        args: pumpkin_core::block::UpdateEntityMovementAfterFallOnArgs<'_>,
    ) {
        let Some([living, nonliving]) =
            runtime_block(args.block.id).and_then(|block| block.callbacks()?.landing_bounce)
        else {
            DefaultBlockBehaviour.update_entity_movement_after_fall_on(args);
            return;
        };
        let entity = args.entity.get_entity();
        let mut velocity = entity.velocity.load();
        if entity.is_sneaking() {
            velocity.y = 0.0;
        } else if velocity.y < 0.0 {
            let restitution = if args.entity.get_living_entity().is_some() {
                living
            } else {
                nonliving
            };
            velocity.y *= -restitution;
        }
        entity.velocity.store(velocity);
    }

    fn is_pathfindable(&self, state: &BlockState, computation: PathComputationType) -> bool {
        if let Some(chest) = native_chest_behaviour(state.id.to_block()) {
            return chest.is_pathfindable(state, computation);
        }
        if has_gate_properties(state.id.to_block()) {
            return FenceGateBlock.is_pathfindable(state, computation);
        }
        let id = state.id.to_block().id;
        if content::flower_pot_plant(id).is_some() {
            return FlowerPotBlock.is_pathfindable(state, computation);
        }
        match runtime_block(id) {
            Some(block) if block.stairs() => StairBlock.is_pathfindable(state, computation),
            Some(block) if block.wall() => WallBlock.is_pathfindable(state, computation),
            Some(block) if block.pane() => IronBarsBlock.is_pathfindable(state, computation),
            Some(block) if block.registered_door() => {
                content_doors::is_pathfindable(state.id, computation)
            }
            Some(block) if block.trapdoor() => {
                crate::content_trapdoors::is_pathfindable(state, computation)
            }
            Some(block) if block.slab.is_some() => SlabBlock.is_pathfindable(state, computation),
            _ => farmland_path::fallback(state, computation),
        }
    }

    fn rotate(
        &self,
        block: &Block,
        state: BlockStateId,
        rotation: Rotation,
    ) -> &'static BlockState {
        if runtime_block(block.id).is_some_and(RuntimeBlock::stairs) {
            StairBlock.rotate(block, state, rotation)
        } else {
            block.rotate(state, rotation)
        }
    }

    fn mirror(&self, block: &Block, state: BlockStateId, mirror: Mirror) -> &'static BlockState {
        if runtime_block(block.id).is_some_and(RuntimeBlock::stairs) {
            StairBlock.mirror(block, state, mirror)
        } else {
            block.mirror(state, mirror)
        }
    }

    fn random_tick_sampled(&self, args: RandomTickArgs<'_>, state: BlockStateId) {
        let Some(block) = runtime_block(args.block.id) else {
            return;
        };
        if block.weathering() {
            change_over_time(args.world, args.position, args.block);
            return;
        }
        let Some(callback) = block.callbacks().and_then(|cb| cb.random_tick) else {
            if has_native_template_tag(args.block, &tag::Block::MINECRAFT_LEAVES) {
                LeavesBlock.random_tick(args);
            }
            return;
        };
        // SAFETY: the world is borrowed and the library stays loaded during ordered dispatch.
        unsafe {
            callback(
                ptr::from_ref(args.world.as_ref()).cast(),
                abi_pos(*args.position),
                state.as_u32(),
            );
        }
    }

    fn has_hopper_transfer(&self, block: &Block) -> bool {
        runtime_block(block.id)
            .and_then(|entry| entry.callbacks()?.hopper_transfer)
            .is_some()
    }

    fn has_hopper_entity_transfer(&self, block: &Block) -> bool {
        runtime_block(block.id)
            .and_then(|entry| entry.callbacks()?.hopper_entity_output)
            .is_some()
    }

    fn transfer_hopper(&self, args: pumpkin_core::block::HopperTransferArgs<'_>) -> bool {
        if let Some(cart) = args.hopper_entity {
            return hopper_snapshots::dispatch(
                args.world,
                None,
                hopper_snapshots::Phase::Read,
                || transfer_into_hopper_entity(&args, cart),
            );
        }
        let Some(hopper_state) = args.world.get_block_state_id_if_loaded(&args.hopper) else {
            return false;
        };
        let Some(callback) = runtime_block(Block::from_state_id(args.state).id)
            .and_then(|entry| entry.callbacks()?.hopper_transfer)
        else {
            return false;
        };
        let native = hopper_state.to_block();
        let supported =
            native == &Block::HOPPER || native == &Block::DROPPER && args.output_slot.is_none();
        if !supported || args.world.get_block_state_id_if_loaded(&args.position) != Some(args.state)
        {
            return false;
        }
        let Some(item) = args
            .item
            .to_nbt()
            .map(|stack| Nbt::from(stack).write_canonical())
        else {
            return false;
        };
        let expected = args
            .expected
            .to_nbt()
            .map(|stack| Nbt::from(stack).write_canonical());
        if item.len() > abi::MAX_STACK_BYTES
            || expected
                .as_ref()
                .is_some_and(|bytes| bytes.len() > abi::MAX_STACK_BYTES)
        {
            return false;
        }
        let transfer = abi::HopperTransfer {
            hopper: abi_pos(args.hopper),
            hopper_state: hopper_state.as_u32(),
            hopper_slot: args.hopper_slot as u32,
            expected: expected.as_deref().map_or(Str::EMPTY, Str::new),
            item: Str::new(&item),
            position: abi_pos(args.position),
            state: args.state.as_u32(),
            face: args.face.to_index(),
            output_slot: args.output_slot.map_or(-1, |slot| slot as i32),
        };
        let world = ptr::from_ref(args.world).cast();
        // Only actual native Hopper pushes grant the exact opposite callback
        // scope. Other transfers do not inherit it during nested dispatch.
        let hopper_owner = (native == &Block::HOPPER)
            .then(|| owner(args.state))
            .flatten();
        let debit = hopper_owner
            .filter(|_| transfer.output_slot < 0)
            .map(|owner| HopperDebitFrame {
                world,
                owner,
                transfer: &raw const transfer,
            });
        let previous = HOPPER_DEBIT_FRAME.replace(debit);
        let result = hopper_snapshots::dispatch(
            args.world,
            hopper_owner,
            hopper_snapshots::Phase::Transfer(&raw const transfer),
            // SAFETY: the descriptor and stack bytes live through synchronous dispatch.
            || unsafe { callback(world, &raw const transfer) },
        );
        HOPPER_DEBIT_FRAME.set(previous);
        result
    }

    fn has_item_input(&self, block: &Block) -> bool {
        item_input(block).is_some()
    }

    fn insert_item(&self, args: ItemInputArgs<'_>) -> u8 {
        if args.world.get_block_state_id(&args.position) != args.state {
            return 0;
        }
        let (Some(receive), Some(saved)) = (
            item_input(Block::from_state_id(args.state)),
            args.stack.to_nbt(),
        ) else {
            return 0;
        };
        let bytes = Nbt::from(saved).write_canonical();
        if bytes.len() > abi::MAX_STACK_BYTES {
            return 0;
        }
        let offered = Str::new(&bytes);
        let hopper_owner = (args.simulate && self.has_hopper_transfer(args.state.to_block()))
            .then(|| owner(args.state))
            .flatten();
        let accepted = hopper_snapshots::dispatch(
            args.world,
            hopper_owner,
            hopper_snapshots::Phase::Preview(offered),
            // SAFETY: the callback borrows the exact world and saved stack for this call.
            || unsafe {
                receive(
                    ptr::from_ref(args.world).cast(),
                    abi_pos(args.position),
                    args.state.as_u32(),
                    args.face.to_index(),
                    offered,
                    args.simulate,
                )
            },
        );
        accepted.min(u32::from(args.stack.item_count)) as u8
    }

    fn item_output_slots(&self, block: &Block) -> u32 {
        runtime_block(block.id)
            .and_then(|entry| entry.callbacks()?.item_output)
            .map_or(0, |(slots, _)| slots)
    }

    fn item_output_candidates(&self, args: ItemOutputCandidatesArgs<'_>) -> Option<Vec<u32>> {
        let block = runtime_block(args.state.to_block().id)?;
        let callbacks = block.callbacks()?;
        let candidates = callbacks.item_output_candidates?;
        if args.world.get_block_state_id(&args.position) != args.state {
            return Some(Vec::new());
        }
        let mut slots = Vec::<u32>::new();
        let sink = Sink {
            ctx: ptr::from_mut(&mut slots).cast(),
            put: collect_item_output_candidate,
        };
        hopper_snapshots::dispatch(
            args.world,
            callbacks.hopper_transfer.map(|_| block.owner()),
            hopper_snapshots::Phase::Read,
            // SAFETY: the callback and sink borrow the world and output vector.
            || unsafe {
                candidates(
                    ptr::from_ref(args.world).cast(),
                    abi_pos(args.position),
                    args.state.as_u32(),
                    args.face.to_index(),
                    sink,
                );
            },
        );
        slots.sort_unstable();
        slots.dedup();
        Some(slots)
    }

    fn extract_item(&self, args: ItemOutputArgs<'_>) -> Option<ItemStack> {
        if args.world.get_block_state_id(&args.position) != args.state {
            return None;
        }
        let block = runtime_block(Block::from_state_id(args.state).id)?;
        let cb = block.callbacks()?;
        let (slots, take) = cb.item_output?;
        let slots = if cb.item_output_candidates.is_some() {
            abi::MAX_SPARSE_ITEM_OUTPUT_SLOTS
        } else {
            slots
        };
        if args.slot >= slots {
            return None;
        }
        let expected = match args.expected {
            Some(stack) => Nbt::from(stack.to_nbt()?).write_canonical(),
            None => bytes::Bytes::new(),
        };
        if expected.len() > abi::MAX_STACK_BYTES {
            return None;
        }
        let mut output: Option<ItemStack> = None;
        let sink = Sink {
            ctx: ptr::from_mut(&mut output).cast(),
            put: collect_item_output,
        };
        let hopper_owner =
            (args.expected.is_none() && cb.hopper_transfer.is_some()).then(|| block.owner());
        let ok = hopper_snapshots::dispatch(
            args.world,
            hopper_owner,
            hopper_snapshots::Phase::Read,
            // SAFETY: the callback borrows the world, expected stack and sink.
            || unsafe {
                take(
                    ptr::from_ref(args.world).cast(),
                    abi_pos(args.position),
                    args.state.as_u32(),
                    args.face.to_index(),
                    args.slot,
                    Str::new(&expected),
                    sink,
                )
            },
        );
        output.filter(|item| ok && item.item_count == 1 && !item.is_empty())
    }

    fn can_place_at(&self, args: CanPlaceAtArgs<'_>) -> bool {
        if is_sign(args.block) {
            return SignBlock.can_place_at(args);
        }
        if args.block.has_tag(&tag::Block::MINECRAFT_CANDLES) {
            return CandleBlock.can_place_at(args);
        }
        // Player placement checks the final candidate in player_block_permission,
        // after state selection and item component overrides.
        if (args.player.is_none() || args.use_item_on.is_none())
            && args.world.is_some_and(|world| {
                !native_survives(
                    world,
                    *args.position,
                    args.state.id,
                    survival_callback(args.block.id),
                )
            })
        {
            return false;
        }
        if runtime_block(args.block.id).is_some_and(RuntimeBlock::registered_door) {
            return content_doors::can_place_at(&args);
        }
        if runtime_block(args.block.id).is_some_and(RuntimeBlock::ladder) {
            return crate::content_ladders::can_place_at(args);
        }
        if has_native_template_tag(args.block, &tag::Block::MINECRAFT_SAPLINGS) {
            return SaplingBlock.can_place_at(args);
        }
        true
    }

    fn extends_scaffolding(&self, block: &Block) -> bool {
        runtime_block(block.id).is_some_and(RuntimeBlock::scaffolding)
    }

    fn can_update_at(&self, args: CanUpdateAtArgs<'_>) -> bool {
        if args.block.has_tag(&tag::Block::MINECRAFT_CANDLES) {
            return CandleBlock.can_update_at(args);
        }
        if let Some(placement) =
            runtime_block(args.block.id).and_then(|block| block.callbacks()?.native_placement)
        {
            let Some(context) = placement_context(
                args.world,
                args.block,
                args.state_id,
                *args.position,
                args.player,
                args.use_item_on,
                true,
                false,
            ) else {
                return false;
            };
            // SAFETY: the context is live and the registered library remains loaded.
            return unsafe { (placement.replace)(&raw const context) };
        }
        runtime_block(args.block.id)
            .and_then(|block| block.slab)
            .is_some_and(|slab| crate::content_slab::can_update_at(&args, slab))
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        if is_sign(args.block) {
            return SignBlock.get_state_for_neighbor_update(args);
        }
        if args.block.has_tag(&tag::Block::MINECRAFT_CANDLES) {
            return CandleBlock.get_state_for_neighbor_update(args);
        }
        let Some(block) = runtime_block(args.block.id) else {
            return args.state_id;
        };
        if !native_survives(
            args.world,
            *args.position,
            args.state_id,
            survival_callback(args.block.id),
        ) {
            return BlockStateId::AIR;
        }
        if block
            .callbacks()
            .and_then(|cb| cb.native_placement)
            .is_some_and(|placement| placement.schedule_water)
            && args.state_id.is_waterlogged()
        {
            args.world.schedule_fluid_tick(
                &Fluid::WATER,
                *args.position,
                Fluid::WATER.flow.tick_delay,
                TickPriority::Normal,
            );
        }
        if block.falling() {
            #[expect(
                clippy::unnecessary_struct_initialization,
                reason = "falling consumes the arguments and native shape dispatch still borrows them"
            )]
            let falling_state = FallingBlock
                .get_state_for_neighbor_update(GetStateForNeighborUpdateArgs { ..args });
            if falling_state != args.state_id {
                return falling_state;
            }
        }
        if let Some(callback) = RUNTIME
            .get()
            .and_then(|runtime| runtime.neighbor_shapes.get(&block.owner()))
            && let Some(state) = native_neighbor_shape(&args, *callback)
        {
            return state;
        }
        if let Some((behavior, properties)) = shape_template(block) {
            return apply_shape_template(
                args.block,
                args.state_id,
                properties,
                |block, state_id| {
                    behavior.get_state_for_neighbor_update(GetStateForNeighborUpdateArgs {
                        block,
                        state_id,
                        ..args
                    })
                },
            );
        }
        if block.pane() {
            return IronBarsBlock.get_state_for_neighbor_update(args);
        }
        if block.ladder() {
            return crate::content_ladders::neighbor_update(args);
        }
        if block.scaffolding() {
            return crate::content_scaffolding::neighbor_update(&args);
        }
        if block.registered_door() {
            return content_doors::neighbor_shape(&args);
        }
        if block.trapdoor() {
            return crate::content_trapdoors::neighbor_shape(&args);
        }
        if has_gate_properties(args.block) {
            return FenceGateBlock.get_state_for_neighbor_update(args);
        }
        if has_native_template_tag(args.block, &tag::Block::MINECRAFT_FENCES) {
            return FenceBlock.get_state_for_neighbor_update(args);
        }
        if has_native_template_tag(args.block, &tag::Block::MINECRAFT_LEAVES) {
            return LeavesBlock.get_state_for_neighbor_update(args);
        }
        if has_native_template_tag(args.block, &tag::Block::MINECRAFT_SAPLINGS) {
            return SaplingBlock.get_state_for_neighbor_update(args);
        }
        block.slab.map_or(args.state_id, |slab| {
            crate::content_slab::neighbor_update(&args, slab)
        })
    }

    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        if let Some(chest) = native_chest_behaviour(args.block) {
            return chest.on_place(args);
        }
        if args.block.has_tag(&tag::Block::MINECRAFT_CANDLES) {
            return CandleBlock.on_place(args);
        }
        let default = args.block.default_state.id;
        let Some(block) = RUNTIME
            .get()
            .and_then(|r| r.blocks.get(args.block.id.as_u16()))
        else {
            return default;
        };
        if let Some(wall) = block
            .callbacks()
            .and_then(|cb| cb.sign_wall.as_deref())
            .and_then(Block::from_registry_key)
        {
            return SignBlock::place_with_wall(&args, wall.id);
        }
        if let Some(placement) = block.callbacks().and_then(|cb| cb.native_placement) {
            let Some(context) = placement_context(
                args.world,
                args.block,
                args.world.get_block_state_id(args.position),
                *args.position,
                args.player,
                args.use_item_on,
                matches!(args.replacing, BlockIsReplacing::Itself(_)),
                args.replacing.water_source(),
            ) else {
                return BlockStateId::AIR;
            };
            // SAFETY: the context is live and the registered library remains loaded.
            let selected = unsafe { (placement.select)(&raw const context) };
            return BlockStateId::from_runtime_id(selected)
                .filter(|id| id.to_block().id == args.block.id)
                .unwrap_or(BlockStateId::AIR);
        }
        if block.registered_door() {
            return content_doors::on_place(&args);
        }
        let Some(callback) = block.callbacks().and_then(|cb| cb.placement) else {
            if uses_redstone_lamp(args.block) {
                return RedstoneLamp.on_place(args);
            }
            if has_gate_properties(args.block) {
                return FenceGateBlock.on_place(args);
            }
            if has_native_template_tag(args.block, &tag::Block::MINECRAFT_FENCES) {
                return FenceBlock.on_place(args);
            }
            if has_native_template_tag(args.block, &tag::Block::MINECRAFT_LEAVES) {
                return LeavesBlock.on_place(args);
            }
            if block.scaffolding() {
                return crate::content_scaffolding::on_place(&args);
            }
            if block.trapdoor() {
                return crate::content_trapdoors::on_place(&args);
            }
            if let Some((behavior, properties)) = shape_template(block) {
                return apply_shape_template(args.block, default, properties, |block, _| {
                    behavior.on_place(OnPlaceArgs { block, ..args })
                });
            }
            if block.pane() {
                return IronBarsBlock.on_place(args);
            }
            if block.ladder() {
                return crate::content_ladders::on_place(args);
            }
            return block
                .slab
                .map_or(default, |slab| crate::content_slab::on_place(args, slab));
        };
        let entity = args.player.get_entity();
        let placement = abi::Placement {
            world: ptr::from_ref(args.world).cast(),
            state: default.as_u32(),
            position: abi_pos(*args.position),
            face: args.direction as u8,
            sneak: entity.is_sneaking(),
            yaw: entity.yaw.load(),
            pitch: entity.pitch.load(),
        };
        // SAFETY: arguments live through the callback and the library stays loaded.
        let selected = unsafe { callback(&raw const placement) };
        BlockStateId::from_runtime_id(selected)
            .filter(|id| id.to_block().id == args.block.id)
            .unwrap_or_else(|| {
                if block.ladder() {
                    crate::content_ladders::on_place(args)
                } else {
                    default
                }
            })
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        if let Some(container) = native_container_behaviour(args.block) {
            container.placed(args);
            return;
        }
        let Some(block) = runtime_block(args.block.id) else {
            return;
        };
        if let Some(callback) = block
            .callbacks()
            .and_then(|cb| cb.scheduled_tick)
            .and_then(|callbacks| callbacks.placed)
        {
            // SAFETY: the mod is loaded and the world is live for the callback.
            unsafe {
                callback(
                    ptr::from_ref(args.world.as_ref()).cast(),
                    abi_pos(*args.position),
                    args.state_id.as_u32(),
                );
            }
        }
        if block.falling() {
            FallingBlock.placed(args);
        } else if block.registered_door() {
            content_doors::placed(&args);
        }
    }

    fn on_scheduled_tick(&self, args: OnScheduledTickArgs<'_>) {
        let Some(block) = runtime_block(args.block.id) else {
            return;
        };
        if let Some(callbacks) = block.callbacks().and_then(|cb| cb.scheduled_tick) {
            let state = args.world.get_block_state_id(args.position);
            if state.to_block().id != args.block.id {
                return;
            }
            let raw = ptr::from_ref(args.world.as_ref()).cast();
            // SAFETY: the mod is loaded and the world is live for the callback.
            let run = || unsafe {
                (callbacks.tick)(raw, abi_pos(*args.position), state.as_u32());
            };
            if block
                .callbacks()
                .is_some_and(|cb| cb.stateless_falling.is_some())
            {
                with_tick_owner(raw, block.owner(), run);
            } else {
                run();
            }
        } else if block.falling()
            && block
                .callbacks()
                .and_then(|cb| cb.falling_landing)
                .is_some()
        {
            crate::falling_blocks::takeoff(args.world, *args.position, args.block);
        } else if block.falling() {
            FallingBlock.on_scheduled_tick(args);
        } else if block.registered_door() {
            content_doors::scheduled_tick(&args);
        } else if uses_redstone_lamp(args.block) {
            RedstoneLamp.on_scheduled_tick(args);
        } else if has_native_template_tag(args.block, &tag::Block::MINECRAFT_LEAVES) {
            LeavesBlock.on_scheduled_tick(args);
        }
    }

    fn needs_serial_scheduled_tick(&self, block: &Block) -> bool {
        runtime_block(block.id)
            .is_some_and(|block| block.callbacks().and_then(|cb| cb.scheduled_tick).is_some())
    }

    fn player_placed(&self, args: PlayerPlacedArgs<'_>) {
        if is_sign(args.block) {
            if let Some(block) = runtime_block(args.block.id) {
                let colors = block
                    .callbacks()
                    .map_or([None, None], |cb| cb.sign_text_colors);
                initialize_sign_text(args.world, args.position, colors);
            }
            SignBlock.player_placed(args);
            return;
        }
        if runtime_block(args.block.id).is_some_and(RuntimeBlock::registered_door) {
            content_doors::player_placed(&args);
        }
        let Some(runtime) = RUNTIME.get() else { return };
        let Some(callback) = runtime
            .blocks
            .get(args.block.id.as_u16())
            .and_then(|block| runtime.player_placed.get(&block.owner()))
        else {
            return;
        };
        let player: &dyn EntityBase = args.player;
        // SAFETY: the borrowed world and player outlive this synchronous callback.
        unsafe {
            callback(
                ptr::from_ref(args.world.as_ref()).cast(),
                ptr::from_ref(&player).cast(),
                abi_pos(*args.position),
                args.state_id.as_u32(),
            );
        }
    }

    fn on_entity_step(&self, args: OnEntityStepArgs<'_>) {
        let Some(callback) = runtime_block(args.block.id).and_then(|block| block.callbacks()?.step)
        else {
            return;
        };
        let entity = args.entity;
        // SAFETY: the world and the entity reference outlive this synchronous callback.
        unsafe {
            callback(
                ptr::from_ref(args.world.as_ref()).cast(),
                abi_pos(*args.position),
                args.state.id.as_u32(),
                ptr::from_ref(&entity).cast(),
                entity.is_stepping_carefully(),
            );
        }
    }

    fn on_entity_collision(&self, args: OnEntityCollisionArgs<'_>) {
        let Some(runtime) = RUNTIME.get() else { return };
        let Some(callback) = runtime
            .blocks
            .get(args.block.id.as_u16())
            .and_then(|block| runtime.entity_inside.get(&block.owner()))
        else {
            return;
        };
        let entity: &dyn EntityBase = args.entity;
        // SAFETY: the world and the entity reference outlive this synchronous callback.
        unsafe {
            callback(
                ptr::from_ref(args.world.as_ref()).cast(),
                abi_pos(*args.position),
                args.state.id.as_u32(),
                ptr::from_ref(&entity).cast(),
            );
        }
    }

    fn emits_redstone_power(&self, args: EmitsRedstonePowerArgs<'_>) -> bool {
        if let Some(chest) = native_chest_behaviour(args.block) {
            return chest.emits_redstone_power(args);
        }
        redstone_callbacks(args.block).is_some_and(|(_, connects)| {
            // SAFETY: a pure callback with plain arguments.
            unsafe { connects(args.state.id.as_u32(), args.direction.to_index()) }
        })
    }

    fn get_weak_redstone_power(&self, args: GetRedstonePowerArgs<'_>) -> u8 {
        if let Some(chest) = native_chest_behaviour(args.block) {
            return chest.get_weak_redstone_power(args);
        }
        redstone_signal(&args, false)
    }

    fn get_strong_redstone_power(&self, args: GetRedstonePowerArgs<'_>) -> u8 {
        if let Some(chest) = native_chest_behaviour(args.block) {
            return chest.get_strong_redstone_power(args);
        }
        redstone_signal(&args, true)
    }

    fn get_comparator_output(&self, args: GetComparatorOutputArgs<'_>) -> Option<u8> {
        if let Some(container) = native_container_behaviour(args.block) {
            return container.get_comparator_output(args);
        }
        if let Some(callback) =
            runtime_block(args.block.id).and_then(|block| block.callbacks()?.comparator_output)
        {
            // SAFETY: the world is borrowed for the synchronous read-only callback.
            let strength = unsafe {
                callback(
                    ptr::from_ref(args.world).cast(),
                    abi_pos(*args.position),
                    args.state.id.as_u32(),
                )
            };
            return Some(strength.min(15));
        }
        content::state(args.state.id.as_u32())?.comparator_output
    }

    fn player_will_destroy(&self, args: PlayerWillDestroyArgs<'_>) {
        if runtime_block(args.block.id).is_some_and(RuntimeBlock::registered_door) {
            content_doors::player_will_destroy(&args);
        }
        let Some(callback) = RUNTIME.get().and_then(|runtime| {
            let owner = runtime.blocks.get(args.block.id.as_u16())?.owner();
            runtime.player_will_destroy.get(&owner).copied()
        }) else {
            return;
        };
        let world: &World = args.world;
        let entity: &dyn EntityBase = args.player.as_ref();
        // SAFETY: the world and player outlive this synchronous callback.
        unsafe {
            callback(
                ptr::from_ref(world).cast(),
                ptr::from_ref(&entity).cast(),
                abi_pos(*args.position),
                args.state.id.as_u32(),
                args.player.is_creative(),
            );
        }
    }

    fn broken(&self, args: BrokenArgs<'_>) {
        let (world, position, state, player) = (args.world, args.position, args.state, args.player);
        let block = args.block;
        if let Some(container) = native_container_behaviour(args.block) {
            container.broken(args);
        }
        let Some(callback) = RUNTIME.get().and_then(|runtime| {
            let owner = runtime.blocks.get(block.id.as_u16())?.owner();
            runtime.player_destroyed.get(&owner).copied()
        }) else {
            return;
        };
        let world: &World = world;
        let entity: &dyn EntityBase = player.as_ref();
        // SAFETY: the world and player outlive this synchronous callback.
        unsafe {
            callback(
                ptr::from_ref(world).cast(),
                ptr::from_ref(&entity).cast(),
                abi_pos(*position),
                state.id.as_u32(),
                player.is_creative(),
            );
        }
    }

    fn use_with_item(&self, args: UseWithItemArgs<'_>) -> BlockActionResult {
        if content::flower_pot_plant(args.block.id).is_some() {
            return FlowerPotBlock.use_with_item(args);
        }
        if is_sign(args.block) {
            return SignBlock.use_with_item(args);
        }
        if args.block.has_tag(&tag::Block::MINECRAFT_CANDLES) {
            if args.item_stack.is_empty()
                && args
                    .block
                    .is_tagged_with("moddedmc:candles_without_hand_extinguish")
                    .unwrap_or_default()
            {
                return BlockActionResult::PassToDefaultBlockAction;
            }
            return CandleBlock.use_with_item(args);
        }
        let Some(callback) = use_block_callback(args.block) else {
            return BlockActionResult::PassToDefaultBlockAction;
        };
        let context = use_context(
            args.world,
            *args.position,
            args.hit,
            args.player,
            args.equipment_slot == &EquipmentSlot::MAIN_HAND,
            true,
        );
        let hand = if args.equipment_slot == &EquipmentSlot::MAIN_HAND {
            Hand::Right
        } else {
            Hand::Left
        };
        let stack = (args.item_stack, Some(hand));
        let (result, hand_committed) =
            interaction::use_block(callback, args.world, args.player, stack, &context, 0);
        if hand_committed {
            return BlockActionResult::ConsumeWithHandCommit;
        }
        match result {
            abi::USE_SUCCESS => BlockActionResult::Success,
            abi::USE_CONSUME => BlockActionResult::Consume,
            abi::USE_FAIL => BlockActionResult::Fail,
            abi::USE_PASS => BlockActionResult::Pass,
            _ => BlockActionResult::PassToDefaultBlockAction,
        }
    }

    fn set_door_open(&self, world: &Arc<World>, pos: &BlockPos, block: &Block, open: bool) {
        if runtime_block(block.id).is_some_and(RuntimeBlock::registered_door) {
            content_doors::set_open(world, *pos, block, open);
        }
    }

    fn normal_use(&self, args: NormalUseArgs<'_>) -> BlockActionResult {
        if let Some(container) = native_container_behaviour(args.block) {
            return container.normal_use(args);
        }
        if has_gate_properties(args.block) {
            return FenceGateBlock.normal_use(args);
        }
        if has_native_template_tag(args.block, &tag::Block::MINECRAFT_FENCES) {
            return FenceBlock.normal_use(args);
        }
        if content::flower_pot_plant(args.block.id).is_some() {
            return FlowerPotBlock.normal_use(args);
        }
        if is_sign(args.block) {
            return SignBlock.normal_use(args);
        }
        if runtime_block(args.block.id).is_some_and(RuntimeBlock::registered_door) {
            return content_doors::normal_use(&args);
        }
        if runtime_block(args.block.id).is_some_and(RuntimeBlock::trapdoor) {
            return crate::content_trapdoors::normal_use(&args);
        }
        let Some(callback) = use_block_callback(args.block) else {
            return BlockActionResult::Pass;
        };
        let context = use_context(
            args.world,
            *args.position,
            args.hit,
            args.player,
            true,
            false,
        );
        let mut empty = ItemStack::EMPTY.clone();
        let stack = (&mut empty, None);
        match interaction::use_block(callback, args.world, args.player, stack, &context, 0).0 {
            abi::USE_SUCCESS => BlockActionResult::Success,
            abi::USE_CONSUME => BlockActionResult::Consume,
            abi::USE_FAIL => BlockActionResult::Fail,
            _ => BlockActionResult::Pass,
        }
    }

    fn explode(&self, args: ExplodeArgs<'_>) {
        if args.block.has_tag(&tag::Block::MINECRAFT_CANDLES) {
            if !args
                .block
                .is_tagged_with("moddedmc:candles_without_wind_extinguish")
                .unwrap_or_default()
            {
                CandleBlock.explode(args);
            }
            return;
        }
        if runtime_block(args.block.id).is_some_and(RuntimeBlock::registered_door) {
            content_doors::explode(&args);
        }
        if runtime_block(args.block.id).is_some_and(RuntimeBlock::trapdoor) {
            crate::content_trapdoors::explode(&args);
        }
    }

    fn on_projectile_hit(&self, args: OnProjectileHitArgs<'_>) {
        if args.block.has_tag(&tag::Block::MINECRAFT_CANDLES) {
            CandleBlock.on_projectile_hit(args);
        }
    }

    fn on_neighbor_update(&self, args: OnNeighborUpdateArgs<'_>) {
        let (world, position) = (args.world, *args.position);
        if runtime_block(args.block.id).is_some_and(RuntimeBlock::registered_door) {
            content_doors::neighbor_update(&args);
        }
        if runtime_block(args.block.id).is_some_and(RuntimeBlock::trapdoor) {
            crate::content_trapdoors::neighbor_update(&args);
        }
        if uses_redstone_lamp(args.block) {
            RedstoneLamp.on_neighbor_update(args);
        } else if has_gate_properties(args.block) {
            FenceGateBlock.on_neighbor_update(args);
        }
        let state = world.get_block_state_id(&position);
        if let Some(callback) = runtime_block(state.to_block().id)
            .and_then(|block| block.callbacks()?.scheduled_tick)
            .and_then(|callbacks| callbacks.neighbor)
        {
            // SAFETY: the world, position and live state are borrowed during synchronous dispatch.
            unsafe {
                callback(
                    ptr::from_ref(world.as_ref()).cast(),
                    abi_pos(position),
                    state.as_u32(),
                );
            }
        }
        let state = world.get_block_state_id(&position);
        queue(world, position, state, state, abi::NEIGHBOR_CHANGED);
    }
}

fn observe(world: &World, pos: BlockPos, change: Change) {
    match change {
        Change::State(old, state) => queue(world, pos, old, state, abi::STATE_CHANGED),
        Change::Moved(old, state) => queue(world, pos, old, state, abi::MOVED_STATE_CHANGED),
        Change::Loaded(state) => queue(world, pos, BlockStateId::AIR, state, abi::LOADED),
        Change::ExternalNbtEdited(state, incarnation) => {
            if let Some(owner) = owner(state)
                && RUNTIME
                    .get()
                    .is_some_and(|runtime| runtime.external_nbt_ticks.contains(&owner))
            {
                HAS_PENDING_WORK.store(true, std::sync::atomic::Ordering::Release);
                lock(&WORLDS).entry(world.uuid).or_default().events.push((
                    owner,
                    event(pos, state, state, abi::EXTERNAL_NBT_CHANGED),
                    Some(incarnation),
                ));
            }
        }
        Change::Unloaded => {
            let mut worlds = lock(&WORLDS);
            if let Some(w) = worlds.get_mut(&world.uuid)
                && let Some(old) = w.remove_block(pos)
            {
                w.unload_block(pos, old);
            }
        }
    }
}

fn is_empty_lazy_content_entity(data: &pumpkin_nbt::compound::NbtCompound) -> bool {
    data.child_tags
        .keys()
        .all(|key| matches!(key.as_ref(), "id" | "x" | "y" | "z"))
}

fn should_keep_pending_block_entity(
    id: &str,
    state: Option<BlockStateId>,
    data: &pumpkin_nbt::compound::NbtCompound,
) -> bool {
    if !id.contains(':') || id.starts_with("minecraft:") {
        return true;
    }
    let Some(entry) = state.and_then(|state| content::state(state.as_u32())) else {
        return false;
    };
    if entry.entity != Some(id) {
        return false;
    }
    if entry.lazy_entity && is_empty_lazy_content_entity(data) {
        return false;
    }
    true
}

#[cfg(test)]
fn prune_stale_pending_block_entities(chunk: &pumpkin_world::chunk::ChunkData) -> usize {
    prune_and_collect_pending_block_entities(chunk, false).0
}

fn prune_and_collect_pending_block_entities(
    chunk: &pumpkin_world::chunk::ChunkData,
    collect_positions: bool,
) -> (usize, HashSet<BlockPos>) {
    let mut pending = chunk
        .pending_block_entities
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let before = pending.len();
    if before == 0 {
        return (0, HashSet::new());
    }
    pending.retain(|pos, data| {
        data.get_string("id").is_none_or(|id| {
            let state = chunk.section.get_block_absolute_y(
                (pos.0.x & 15) as usize,
                pos.0.y,
                (pos.0.z & 15) as usize,
            );
            should_keep_pending_block_entity(id, state, data)
        })
    });
    let dropped = before - pending.len();
    if dropped > 0 {
        pending.shrink_to_fit();
        pumpkin_world::chunk::io::Dirtiable::mark_dirty(chunk, true);
    }
    let positions = if collect_positions && !pending.is_empty() {
        pending.keys().copied().collect()
    } else {
        HashSet::new()
    };
    (dropped, positions)
}

fn should_observe_state(
    is_custom_entity: bool,
    is_lazy_entity: bool,
    has_overlay: bool,
    block: Option<&RuntimeBlock>,
    ticks: &BTreeMap<usize, abi::ContentTick>,
) -> bool {
    // Non-lazy custom block entities are already tracked via `observe_block_entity`.
    // Lazy default-entity blocks still obey overlays, doors, and `skip_tick_events`.
    if is_custom_entity && !is_lazy_entity {
        return false;
    }
    has_overlay
        || block.is_some_and(|block| {
            block.registered_door()
                || (!block.skip_tick_events() && ticks.contains_key(&block.owner()))
        })
}

#[allow(clippy::too_many_lines)]
fn observe_chunk(world: &World, chunk_pos: Vector2<i32>, loaded: bool) {
    if !loaded {
        if let Some(state) = lock(&WORLDS).get_mut(&world.uuid) {
            state.unload_chunk(chunk_pos);
        }
        return;
    }

    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let has_observable = !runtime.observable_states.is_empty();
    let Some(blocks) = world.level.read_chunk_sync(&chunk_pos, |chunk| {
        let (dropped, pending_positions) =
            prune_and_collect_pending_block_entities(chunk, has_observable);
        if dropped > 0 {
            tracing::debug!(
                chunk_x = chunk_pos.x,
                chunk_z = chunk_pos.y,
                dropped,
                "moddedmc: pruned stale pending block entities on chunk load"
            );
        }
        if !has_observable {
            return Vec::new();
        }
        let needs_observe = |state: BlockStateId| runtime.observable_states.contains(state);
        let sections = chunk
            .section
            .block_sections
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let mut blocks = Vec::new();
        let chunk_x = chunk.x * 16;
        let chunk_z = chunk.z * 16;
        for (section, palette) in sections.iter().enumerate() {
            let y_base = chunk.section.min_y + section as i32 * 16;
            palette.for_each_matching(needs_observe, |x, y, z, state| {
                let pos = BlockPos(Vector3::new(
                    chunk_x + x as i32,
                    y_base + y as i32,
                    chunk_z + z as i32,
                ));
                if pending_positions.is_empty() || !pending_positions.contains(&pos) {
                    blocks.push((pos, state));
                }
            });
        }
        blocks
    }) else {
        return;
    };
    if blocks.is_empty() {
        return;
    }
    let mut worlds = lock(&WORLDS);
    let w = worlds.entry(world.uuid).or_default();
    let has_animations = !w.animations.is_empty();
    let has_static_offsets = !w.static_offsets.is_empty();
    let mut has_active_ticks = w.active_tick_blocks.contains_key(&chunk_pos);
    let mut has_existing_overlays = !w.overlay_blocks.is_empty();
    let mut inserted_any = false;
    let mut chunk_blocks = w.blocks.remove(&chunk_pos).unwrap_or_default();
    chunk_blocks.reserve(blocks.len());
    for (pos, state) in blocks {
        let local = ChunkBlockPos::from_world(pos);
        if chunk_blocks.get(&local) == Some(&state) {
            continue;
        }
        let Some(after) = owner(state) else {
            continue;
        };
        if runtime
            .blocks
            .get(state.to_block().id.as_u16())
            .is_some_and(RuntimeBlock::registered_door)
        {
            content_doors::track_motion(
                &mut w.door_motions,
                pos,
                BlockStateId::AIR,
                state,
                state.to_block(),
            );
            if !w.door_motions.is_empty() {
                HAS_PENDING_WORK.store(true, std::sync::atomic::Ordering::Release);
            }
        }
        chunk_blocks.insert(local, state);
        inserted_any = true;
        if has_active_ticks
            && let Entry::Occupied(mut entry) = w.active_tick_blocks.entry(chunk_pos)
        {
            entry.get_mut().remove(&pos);
            if entry.get().is_empty() {
                entry.remove();
                has_active_ticks = false;
            }
        }
        let has_overlay = runtime.overlays.contains_key(state.as_u32());
        if has_overlay {
            if w.overlay_blocks.get(&pos) != Some(&state) {
                Arc::make_mut(&mut w.overlay_blocks).insert(pos, state);
                w.overlays_dirty = true;
                has_existing_overlays = true;
                HAS_OVERLAY_WORK.store(true, std::sync::atomic::Ordering::Release);
            }
        } else if has_existing_overlays && w.overlay_blocks.contains_key(&pos) {
            Arc::make_mut(&mut w.overlay_blocks).remove(&pos);
            w.overlays_dirty = true;
            has_existing_overlays = !w.overlay_blocks.is_empty();
        }
        if has_animations {
            w.clear_animation(pos);
        }
        if has_static_offsets {
            w.clear_static_offset(pos);
        }
        if wants_tick_events(state) {
            HAS_PENDING_WORK.store(true, std::sync::atomic::Ordering::Release);
            w.events.push((
                after,
                event(pos, BlockStateId::AIR, state, abi::LOADED),
                None,
            ));
        }
    }
    if inserted_any || !chunk_blocks.is_empty() {
        w.blocks.insert(chunk_pos, chunk_blocks);
    }
}

fn wants_tick_events(id: BlockStateId) -> bool {
    if id.is_vanilla() {
        return false;
    }
    RUNTIME.get().is_some_and(|runtime| {
        runtime
            .blocks
            .get(id.to_block().id.as_u16())
            .is_some_and(|block| !block.skip_tick_events())
    })
}

pub fn owner(id: BlockStateId) -> Option<usize> {
    let entry = content::state(id.as_u32())?;
    Some(RUNTIME.get()?.blocks.get(entry.block.id.as_u16())?.owner())
}

pub unsafe extern "C" fn on_player_block_permission(
    reg: Reg,
    callback: abi::PlayerBlockPermissionFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration staging is borrowed for this call.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .player_block_permission;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn player_block_permission(
    world: &World,
    player: &Player,
    pos: BlockPos,
    state: BlockStateId,
    placing: bool,
) -> bool {
    if placing && !native_survives(world, pos, state, survival_callback(state.to_block().id)) {
        return false;
    }
    let Some(callback) =
        owner(state).and_then(|owner| RUNTIME.get()?.player_block_permission.get(&owner))
    else {
        return true;
    };
    let entity: &dyn EntityBase = player;
    // SAFETY: the world and player remain borrowed for this synchronous callback.
    unsafe {
        callback(
            ptr::from_ref(world).cast(),
            ptr::from_ref(&entity).cast(),
            abi_pos(pos),
            state.as_u32(),
            placing,
            player.is_creative(),
            player.get_entity().is_sneaking(),
        )
    }
}

#[derive(Clone, Copy)]
pub enum ProtectedBreakHook {
    Legacy(abi::ProtectedBreakFn),
    WithContext(abi::ProtectedBreakContextFn),
}

pub unsafe extern "C" fn protect_cells(reg: Reg, callback: abi::ProtectedBreakFn) -> i32 {
    stage_protected_break(reg, ProtectedBreakHook::Legacy(callback))
}

pub unsafe extern "C" fn protect_cells_with_context(
    reg: Reg,
    callback: abi::ProtectedBreakContextFn,
) -> i32 {
    stage_protected_break(reg, ProtectedBreakHook::WithContext(callback))
}

fn stage_protected_break(reg: Reg, hook: ProtectedBreakHook) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration staging is borrowed for this call.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .protected_break;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(hook);
    code::OK
}

pub unsafe extern "C" fn on_player_break_output(
    reg: Reg,
    callback: abi::PlayerBreakOutputFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration staging is borrowed for this call.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .player_break_output;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn has_player_break_output(state: BlockStateId) -> bool {
    owner(state).is_some_and(|owner| {
        RUNTIME
            .get()
            .is_some_and(|runtime| runtime.player_break_outputs.contains_key(&owner))
    })
}

pub fn player_break_output(
    args: &pumpkin_core::world::PlayerBreakRequest<'_>,
) -> pumpkin_core::world::PlayerBreakOutcome {
    use pumpkin_core::world::PlayerBreakOutcome;
    let Some(callback) =
        owner(args.state).and_then(|owner| RUNTIME.get()?.player_break_outputs.get(&owner))
    else {
        return PlayerBreakOutcome::Pass;
    };
    let player: &dyn EntityBase = args.player;
    let actor = ptr::from_ref(&player).cast();
    let decision = crate::block_output::player_split::scoped(args, actor, || {
        // SAFETY: world and player handles are borrowed through this synchronous callback.
        unsafe {
            callback(
                ptr::from_ref(args.world).cast(),
                actor,
                abi_pos(args.position),
                args.state.as_u32(),
                args.allowed,
                args.drop,
                args.player.get_entity().is_sneaking(),
            )
        }
    });
    match decision {
        abi::PLAYER_BREAK_COMMITTED if args.allowed => PlayerBreakOutcome::Broken,
        abi::PLAYER_BREAK_PASS => PlayerBreakOutcome::Pass,
        _ => PlayerBreakOutcome::Denied,
    }
}

pub unsafe extern "C" fn on_non_player_break_output(
    reg: Reg,
    callback: abi::NonPlayerBreakOutputFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration staging is borrowed for this call.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .non_player_break_output;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn has_non_player_break_output(state: BlockStateId) -> bool {
    owner(state).is_some_and(|owner| {
        RUNTIME
            .get()
            .is_some_and(|runtime| runtime.non_player_break_outputs.contains_key(&owner))
    })
}

unsafe extern "C" fn non_player_break_loot_at(
    context: *const c_void,
    pos: Pos,
    state: u32,
    out: Sink,
) -> bool {
    use pumpkin_core::world::NonPlayerBreakRequest;
    if !crate::block_output::secondary::preview(context) {
        return false;
    }
    // SAFETY: the current callback owns this exact request for its scope.
    let (Some(request), Some(state)) = (
        unsafe { context.cast::<NonPlayerBreakRequest<'_>>().as_ref() },
        BlockStateId::from_runtime_id(state),
    ) else {
        return false;
    };
    if owner(state).is_none() || owner(state) != owner(request.state) {
        return false;
    }
    let Some(drops) = request.collect_drops_at(block_pos(pos), state) else {
        return false;
    };
    for (index, stack) in (0u64..).zip(drops) {
        if let Some(saved) = stack.to_nbt() {
            let bytes = Nbt::from(saved).write_canonical();
            // SAFETY: sink and serialized stack remain borrowed for the call.
            unsafe { (out.put)(out.ctx, index, Str::new(&bytes)) };
        }
    }
    true
}

pub fn non_player_break_output(
    request: &pumpkin_core::world::NonPlayerBreakRequest<'_>,
) -> pumpkin_core::world::NonPlayerBreakOutcome {
    use pumpkin_core::world::NonPlayerBreakOutcome;
    let Some(callback) =
        owner(request.state).and_then(|owner| RUNTIME.get()?.non_player_break_outputs.get(&owner))
    else {
        return NonPlayerBreakOutcome::Pass;
    };
    let context = abi::NonPlayerBreakContext {
        world: ptr::from_ref(request.world.as_ref()).cast(),
        position: abi_pos(request.position),
        state: request.state.as_u32(),
        drop_items: request.drop_items,
        explosion: request.explosion,
        explosion_radius: request.loot.explosion_radius.unwrap_or(0.0),
        loot_context: ptr::from_ref(request).cast(),
        loot_at: non_player_break_loot_at,
    };
    let decision = crate::block_output::secondary::scoped(&context, || {
        // SAFETY: request, world and context live for the synchronous callback.
        unsafe { callback(&raw const context) }
    });
    match decision {
        abi::PLAYER_BREAK_COMMITTED => NonPlayerBreakOutcome::Broken,
        abi::PLAYER_BREAK_PASS => NonPlayerBreakOutcome::Pass,
        _ => NonPlayerBreakOutcome::Denied,
    }
}

pub fn protected_cell(state: BlockStateId) -> bool {
    owner(state).is_some_and(|owner| {
        RUNTIME
            .get()
            .is_some_and(|r| r.protected_breaks.contains_key(&owner))
    })
}

pub fn protected_break(world: &World, pos: BlockPos, state: BlockStateId) -> bool {
    protected_break_context(world, pos, state, None, true)
}

pub fn protected_break_context(
    world: &World,
    pos: BlockPos,
    state: BlockStateId,
    player: Option<&Arc<Player>>,
    drop_items: bool,
) -> bool {
    let Some(callback) = owner(state).and_then(|owner| RUNTIME.get()?.protected_breaks.get(&owner))
    else {
        return false;
    };
    let raw = ptr::from_ref(world).cast();
    // SAFETY: the world and optional player are borrowed through the synchronous callback.
    unsafe {
        match callback {
            ProtectedBreakHook::Legacy(callback) => callback(raw, abi_pos(pos), state.as_u32()),
            ProtectedBreakHook::WithContext(callback) => callback(
                raw,
                abi_pos(pos),
                state.as_u32(),
                player.map_or(abi::PlayerRef(ptr::null()), native::player_ref),
                drop_items,
            ),
        }
    }
}

const fn event(pos: BlockPos, old: BlockStateId, state: BlockStateId, reason: u8) -> ContentEvent {
    ContentEvent {
        position: abi_pos(pos),
        previous: old.as_u32(),
        state: state.as_u32(),
        reason,
    }
}

fn queue(world: &World, pos: BlockPos, old: BlockStateId, state: BlockStateId, reason: u8) {
    if old.to_block().id != state.to_block().id
        && runtime_block(state.to_block().id).is_some_and(|block| {
            block.falling()
                && block
                    .callbacks()
                    .and_then(|cb| cb.falling_landing)
                    .is_some()
        })
    {
        world.schedule_block_tick(state.to_block(), pos, 2, TickPriority::Normal);
    }
    let (before, after) = (owner(old), owner(state));
    if before.is_none() && after.is_none() {
        return;
    }
    let event = event(pos, old, state, reason);
    if let Some(owner) = before
        && matches!(reason, abi::STATE_CHANGED | abi::MOVED_STATE_CHANGED)
        && let Some(callback) = RUNTIME
            .get()
            .and_then(|runtime| runtime.replaced.get(&owner))
        && Block::from_state_id(old) != Block::from_state_id(state)
    {
        let raw = ptr::from_ref(world).cast();
        let previous = REPLACED_ENTITY.with(|current| current.replace(Some((raw, pos))));
        // SAFETY: the world and event are borrowed for this synchronous callback.
        unsafe { callback(raw, &raw const event) };
        REPLACED_ENTITY.with(|current| current.set(previous));
    }
    let state_info = |id: BlockStateId, is_owned: bool| -> (bool, bool, bool, bool) {
        if !is_owned {
            return (false, false, false, false);
        }
        RUNTIME
            .get()
            .map_or((false, false, false, false), |runtime| {
                let block = runtime.blocks.get(id.to_block().id.as_u16());
                let registered_door = block.is_some_and(RuntimeBlock::registered_door);
                let wants_events = block.is_some_and(|b| !b.skip_tick_events());
                let has_overlay = runtime.overlays.contains_key(id.as_u32());
                let active_tick = !runtime.active_entity_tick_types.is_empty()
                    && content::state(id.as_u32())
                        .and_then(|entry| entry.entity)
                        .is_some_and(|entity| runtime.active_entity_tick_types.contains(entity));
                (registered_door, wants_events, has_overlay, active_tick)
            })
    };
    let (old_door, old_wants_events, old_overlay, old_active_tick) =
        state_info(old, before.is_some());
    let (new_door, new_wants_events, new_overlay, new_active_tick) =
        state_info(state, after.is_some());
    let old_tracked = old_door || old_wants_events || old_overlay || old_active_tick;
    let new_tracked = new_door || new_wants_events || new_overlay || new_active_tick;
    if !old_tracked && !new_tracked {
        return;
    }
    let mut worlds = lock(&WORLDS);
    let w = worlds.entry(world.uuid).or_default();
    if reason != abi::NEIGHBOR_CHANGED {
        if new_door {
            content_doors::track_motion(&mut w.door_motions, pos, old, state, state.to_block());
            if !w.door_motions.is_empty() {
                HAS_PENDING_WORK.store(true, std::sync::atomic::Ordering::Release);
            }
        } else if old_door {
            w.door_motions.remove(&pos);
        }
    }
    if new_tracked {
        w.track_block(pos, state, new_overlay, new_active_tick);
        if Block::from_state_id(old) != Block::from_state_id(state) {
            w.clear_animation(pos);
        }
        if old != state || reason == abi::MOVED_STATE_CHANGED {
            w.clear_static_offset(pos);
        }
    } else {
        w.remove_block(pos);
        w.clear_static_offset(pos);
        w.clear_rotation(pos);
        w.clear_animation(pos);
    }
    let before_event = before.filter(|_| old_wants_events);
    let after_event = after.filter(|_| new_wants_events);
    if let Some(before) = before_event.filter(|before| Some(*before) != after_event) {
        HAS_PENDING_WORK.store(true, std::sync::atomic::Ordering::Release);
        w.events.push((before, event, None));
    }
    if let Some(after) = after_event {
        HAS_PENDING_WORK.store(true, std::sync::atomic::Ordering::Release);
        w.events.push((after, event, None));
    }
}

thread_local! {
    static TICK_WORLD: Cell<WorldRef> = const { Cell::new(ptr::null()) };
    static TICK_OWNER: Cell<Option<usize>> = const { Cell::new(None) };
    static REPLACED_ENTITY: Cell<Option<(WorldRef, BlockPos)>> = const { Cell::new(None) };
}

/// Whether this thread is dispatching the serial content tick for this world.
pub fn in_world_tick(world: WorldRef) -> bool {
    TICK_WORLD.with(|current| current.get() == world && !world.is_null())
}

/// True only for this module's ordinary serial callback in the exact world.
pub fn in_owned_tick(world: WorldRef, owner: usize) -> bool {
    in_world_tick(world) && TICK_OWNER.with(|current| current.get() == Some(owner))
}

/// The bound archive namespace must match the currently dispatched owner.
pub fn in_named_owner_tick(world: WorldRef, namespace: &str) -> bool {
    in_world_tick(world)
        && TICK_OWNER.with(|owner| {
            owner
                .get()
                .and_then(crate::module)
                .is_some_and(|module| module.id == namespace)
        })
}

/// A saved archive is shared by dimensions in one save. This does not grant
/// tick ownership of a foreign world. Its inventory still needs its own guards.
pub fn in_save_tick(target: &World) -> bool {
    let active = TICK_WORLD.with(Cell::get);
    !active.is_null()
        && target.server.upgrade().is_some_and(|server| {
            server.worlds.load().iter().any(|source| {
                ptr::from_ref(source.as_ref()).cast() == active
                    && source.level.level_folder.root_folder
                        == target.level.level_folder.root_folder
            })
        })
}

/// Cross-mod automation is dispatched only from a different owner's serial content tick.
pub fn cross_mod_automation(world: WorldRef, block: BlockId) -> bool {
    in_world_tick(world)
        && runtime_block(block).is_some_and(|block| {
            TICK_OWNER.with(|owner| owner.get().is_some_and(|owner| owner != block.owner()))
        })
}

pub fn owns_block_in_tick(world: WorldRef, state: BlockStateId) -> bool {
    in_world_tick(world)
        && owner(state).is_some_and(|owner| TICK_OWNER.with(|current| current.get() == Some(owner)))
}

/// Lend a pure foreign proposal without inheriting the calling machine's authority.
pub fn without_tick_owner<R>(call: impl FnOnce() -> R) -> R {
    struct Restore(WorldRef, Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TICK_OWNER.set(self.1);
            TICK_WORLD.set(self.0);
        }
    }

    let _restore = Restore(TICK_WORLD.replace(ptr::null()), TICK_OWNER.replace(None));
    call()
}

/// Set the same owner and dimension guards for a queued menu callback
/// as for that mod's ordinary content tick.
pub fn with_tick_owner(world: WorldRef, owner: usize, run: impl FnOnce()) {
    let previous_world = TICK_WORLD.with(|current| current.replace(world));
    let previous_owner = TICK_OWNER.with(|current| current.replace(Some(owner)));
    run();
    TICK_OWNER.with(|current| current.set(previous_owner));
    TICK_WORLD.with(|current| current.set(previous_world));
}

pub fn tick(server: &Arc<Server>, time: u64) {
    crate::inventory_menu::presentation::transfer::tick(server);
    crate::inventory_menu::presentation::panel::tick();
    let Some(runtime) = RUNTIME.get() else { return };
    // A mod may only subscribe to world ticks (e.g. save-global data) without
    // registering any custom blocks. It still needs its callback every tick.
    if runtime.blocks.is_empty() && runtime.ticks.is_empty() {
        return;
    }
    let check_pending = HAS_PENDING_WORK.swap(false, std::sync::atomic::Ordering::AcqRel);
    // New registrations can arrive on chunk load or inside a tick callback.
    // Consume only old work here; a later producer must remain visible.
    let check_overlays = HAS_OVERLAY_WORK.swap(false, std::sync::atomic::Ordering::AcqRel);
    let mut still_pending = false;
    let mut overlays_remain = false;
    for world in server.worlds.load().iter() {
        let mut queued = Vec::new();
        let mut closed_doors = Vec::new();
        if check_pending && let Some(w) = lock(&WORLDS).get_mut(&world.uuid) {
            queued = std::mem::take(&mut w.events);
            w.door_motions.retain(|&pos, motion| {
                if !motion.tick() {
                    return true;
                }
                if !motion.open
                    && let Some(state) = WorldState::block(&w.blocks, pos)
                {
                    closed_doors.push((pos, state));
                }
                false
            });
            if !w.door_motions.is_empty() || !w.events.is_empty() {
                still_pending = true;
            }
        }
        let mut events: BTreeMap<usize, Vec<ContentEvent>> = BTreeMap::new();
        for (event_owner, mut event, incarnation) in queued {
            if let Some(incarnation) = incarnation {
                // No world access while holding WORLDS. A later edit, unload or
                // replacement may have superseded the committed record.
                let Some((state, current, _)) =
                    world.content_entity_snapshot(&block_pos(event.position))
                else {
                    continue;
                };
                if current != incarnation || owner(state) != Some(event_owner) {
                    continue;
                }
                event.state = state.as_u32();
                event.previous = event.state;
            }
            events.entry(event_owner).or_default().push(event);
        }
        for (pos, state) in closed_doors {
            content_doors::finish_close(world, pos, state);
        }
        for (owner, callback) in &runtime.ticks {
            let events = if events.is_empty() {
                &[][..]
            } else {
                events.get(owner).map_or(&[][..], Vec::as_slice)
            };
            let raw = ptr::from_ref(world.as_ref()).cast();
            with_tick_owner(raw, *owner, || {
                // SAFETY: the world and event array are live for this synchronous callback.
                unsafe { callback(raw, time, events.as_ptr(), events.len()) };
            });
        }
        if check_overlays || HAS_OVERLAY_WORK.load(std::sync::atomic::Ordering::Acquire) {
            overlays_remain |= render(world, runtime, time);
        }
    }
    if still_pending {
        HAS_PENDING_WORK.store(true, std::sync::atomic::Ordering::Release);
    }
    if overlays_remain {
        HAS_OVERLAY_WORK.store(true, std::sync::atomic::Ordering::Release);
    }
}

pub fn attach_active_entity_tick_end(server: &Arc<Server>) {
    let Some(runtime) = RUNTIME.get() else { return };
    if runtime.active_entity_tick_types.is_empty() {
        return;
    }
    let clock = Arc::new(ActiveEntityTickClock::default());
    server
        .plugin_manager
        .register_blocking::<ServerTickStartEvent, _>(clock.clone(), EventPriority::Lowest, None);
    server
        .plugin_manager
        .register_blocking::<ServerTickEndEvent, _>(clock, EventPriority::Normal, None);
}

#[derive(Default)]
struct ActiveEntityTickClock(Mutex<Option<i64>>);

impl ActiveEntityTickClock {
    fn finish(&self, game_time: i64) -> Option<i64> {
        lock(&self.0).take().filter(|&start| game_time > start)?;
        Some(game_time)
    }
}

impl EventRwHandler<ServerTickStartEvent> for ActiveEntityTickClock {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        _event: &'a mut ServerTickStartEvent,
    ) -> BoxFuture<'a, ()> {
        *lock(&self.0) = Some(
            server
                .get_world_from_dimension(&Dimension::OVERWORLD)
                .get_world_age(),
        );
        Box::pin(async {})
    }
}

impl EventRwHandler<ServerTickEndEvent> for ActiveEntityTickClock {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        _event: &'a mut ServerTickEndEvent,
    ) -> BoxFuture<'a, ()> {
        let game_time = server
            .get_world_from_dimension(&Dimension::OVERWORLD)
            .get_world_age();
        if let Some(game_time) = self.finish(game_time)
            && let Some(runtime) = RUNTIME.get()
        {
            for world in server.worlds.load().iter() {
                dispatch_active_entity_tick_end(world, game_time, runtime);
            }
        }
        Box::pin(async {})
    }
}

fn active_content_entities(
    world: &World,
    types: &HashSet<String>,
) -> Vec<(BlockPos, Arc<dyn BlockEntity>)> {
    if types.is_empty() {
        return Vec::new();
    }
    let tracked: Vec<(Vector2<i32>, Vec<BlockPos>)> = {
        let worlds = lock(&WORLDS);
        let Some(state) = worlds.get(&world.uuid) else {
            return Vec::new();
        };
        if state.active_tick_blocks.is_empty() {
            return Vec::new();
        }
        let active = crate::read(&world.active_chunks);
        state
            .active_tick_blocks
            .iter()
            .filter(|(chunk, _)| active.contains(chunk))
            .map(|(&chunk, positions)| (chunk, positions.iter().copied().collect()))
            .collect()
    };
    let mut candidates = Vec::new();
    for (chunk_pos, positions) in tracked {
        let Some(chunk) = world.block_entities.get(&chunk_pos) else {
            continue;
        };
        for pos in positions {
            if let Some(entity) = chunk.get(&pos)
                && entity.as_any().is::<ContentBlockEntity>()
                && types.contains(entity.resource_location())
            {
                candidates.push((pos, Arc::clone(entity)));
            }
        }
    }
    candidates
}

fn live_active_content_state(
    world: &World,
    pos: BlockPos,
    expected: &Arc<dyn BlockEntity>,
) -> Option<(BlockStateId, u64)> {
    let entity = expected.as_any().downcast_ref::<ContentBlockEntity>()?;
    let (chunk_pos, relative) = pos.chunk_and_chunk_relative_position();
    if !crate::read(&world.active_chunks).contains(&chunk_pos) {
        return None;
    }
    world.level.read_chunk_sync(&chunk_pos, |chunk| {
        let entities = world.block_entities.get(&chunk_pos)?;
        if !Arc::ptr_eq(entities.get(&pos)?, expected) {
            return None;
        }
        let state = chunk.section.get_block_absolute_y(
            relative.x as usize,
            relative.y,
            relative.z as usize,
        )?;
        (content::state(state.as_u32()).and_then(|entry| entry.entity)
            == Some(entity.resource_location()))
        .then_some((state, entity.incarnation()))
    })?
}

fn dispatch_active_entity_tick_end(world: &World, game_time: i64, runtime: &Runtime) {
    for (pos, expected) in active_content_entities(world, &runtime.active_entity_tick_types) {
        let Some((state, incarnation)) = live_active_content_state(world, pos, &expected) else {
            continue;
        };
        let Some(block) = runtime.blocks.get(state.to_block().id.as_u16()) else {
            continue;
        };
        let Some(callback) = block.callbacks().and_then(|cb| cb.active_entity_tick_end) else {
            continue;
        };
        let raw = ptr::from_ref(world).cast();
        with_tick_owner(raw, block.owner(), || {
            // SAFETY: the world is borrowed synchronously, with all engine guards released.
            unsafe { callback(raw, game_time, abi_pos(pos), state.as_u32(), incarnation) };
        });
    }
}

fn update_overlay_clip(overlay: &mut Overlay, clip: &str) {
    if overlay.clip == clip {
        return;
    }
    let mut stack = overlay.entity.get_item();
    let mut custom = stack
        .get_data_component::<CustomDataImpl>()
        .map_or_else(NbtCompound::new, |data| data.data.clone());
    if clip.is_empty() {
        custom.child_tags.remove("moddedmc:rig_clip");
    } else {
        custom.put_string("moddedmc:rig_clip", clip.to_owned());
    }
    if custom.is_empty() {
        stack.remove_data_component(DataComponent::CustomData);
    } else {
        stack.set_data_component(CustomDataImpl::new(custom));
    }
    overlay.entity.set_item(stack);
    clip.clone_into(&mut overlay.clip);
}

fn remove_overlay(world: &World, overlay: &Overlay) {
    world.remove_entity(overlay.entity.as_ref());
    if let Some(body) = &overlay.body {
        world.remove_entity(body.as_ref());
    }
}

#[derive(Clone, Copy)]
enum OverlayItemTransform {
    Default,
    Fixed,
    Rescaled,
}

impl OverlayItemTransform {
    const fn from_model(rescaled: bool, fixed_context: bool) -> Self {
        if rescaled {
            Self::Rescaled
        } else if fixed_context {
            Self::Fixed
        } else {
            Self::Default
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn overlay_display(
    world: &Arc<World>,
    pos: BlockPos,
    id: &str,
    orientation: [f32; 4],
    bounded: bool,
    transform: OverlayItemTransform,
    selector: Option<content_pack::OverlaySelector>,
    position_tint: bool,
) -> Arc<ItemDisplayEntity> {
    let y_offset = if bounded { 0.0 } else { 0.5 };
    let center = Vector3::new(
        f64::from(pos.0.x) + 0.5,
        f64::from(pos.0.y) + y_offset,
        f64::from(pos.0.z) + 0.5,
    );
    let entity = Entity::new(world.clone(), center, &EntityType::ITEM_DISPLAY);
    entity.set_has_no_gravity(true);
    let display = ItemDisplayEntity::transient(entity);
    display.init_data_tracker();
    let mut stack = ItemStack::new(1, &Item::PAPER);
    stack.set_data_component(ItemModelImpl {
        id: Cow::Owned(id.to_owned()),
    });
    // Both static bodies and rotating shafts represent exposed block geometry,
    // but their display origins lie inside a potentially opaque carrier.
    // Sample the surrounding world light rather than forcing full brightness.
    let mut custom = NbtCompound::new();
    custom.put_bool("moddedmc:display_light_exterior", true);
    if position_tint {
        custom.put(
            "moddedmc:block_tint_pos",
            NbtTag::IntArray(vec![pos.0.x, pos.0.y, pos.0.z]),
        );
    }
    stack.set_data_component(CustomDataImpl::new(custom));
    if let Some(content_pack::OverlaySelector::Wall(wall)) = selector {
        stack.set_data_component(wall.component());
        // Keep the wall render just outside the matching stock carrier.
        display.display.set_scale(Vector3::new(
            content_walls::WALL_OVERLAY_SCALE,
            content_walls::WALL_OVERLAY_SCALE,
            content_walls::WALL_OVERLAY_SCALE,
        ));
    }
    if let Some(content_pack::OverlaySelector::Multipart(parts)) = selector {
        stack.set_data_component(CustomModelDataImpl {
            floats: Vec::new(),
            flags: (0..u64::BITS)
                .map(|index| parts & (1 << index) != 0)
                .collect(),
            strings: Vec::new(),
            colors: Vec::new(),
        });
        display.set_item_display_mode(FIXED_DISPLAY_CONTEXT);
    }
    display.set_item(stack);
    display.display.set_right_rotation(orientation);
    if matches!(
        transform,
        OverlayItemTransform::Fixed | OverlayItemTransform::Rescaled
    ) {
        // Apply the model's Fixed transform for scale or per-part orientation.
        display.set_item_display_mode(FIXED_DISPLAY_CONTEXT);
    }
    if bounded {
        // Java anchors its culling box at the entity's lower Y.
        display.display.set_translation(Vector3::new(0.0, 0.5, 0.0));
        let extent = if matches!(transform, OverlayItemTransform::Rescaled) {
            6.0
        } else {
            1.0
        };
        display.display.set_display_width(extent);
        display.display.set_display_height(extent);
        // New trackers receive the initial non-default metadata when they pair.
        display.get_entity().synched_data.clear_dirty();
    }
    display
}

/// Supply the baked item projection when the pack cannot draw a state on a stock block display.
pub fn moving_block_overlay(
    world: &Arc<World>,
    pos: BlockPos,
    state: BlockStateId,
) -> Option<Arc<ItemDisplayEntity>> {
    let entry = content::state(state.as_u32())?;
    let model = RUNTIME.get()?.overlays.get(state.as_u32())?;
    let (id, orientation, rescaled, fixed, selector, tint) = if let Some(body) = model.body {
        (body.id, body.orientation, body.rescaled, false, None, false)
    } else if model.static_display {
        (
            model.id,
            model.orientation,
            model.rescaled,
            model.fixed_context,
            model.selector,
            model.position_tint,
        )
    } else {
        return None;
    };
    if entry.block_display_carrier.is_some() && !rescaled {
        return None;
    }
    let item = overlay_display(
        world,
        pos,
        id,
        orientation,
        true,
        OverlayItemTransform::from_model(rescaled, fixed),
        selector,
        tint,
    );
    let mut stack = item.get_item();
    let mut custom = stack
        .get_data_component::<CustomDataImpl>()
        .map_or_else(NbtCompound::new, |data| data.data.clone());
    custom.child_tags.remove("moddedmc:display_light_exterior");
    custom.put_bool("moddedmc:block_display_origin", true);
    stack.set_data_component(CustomDataImpl::new(custom));
    item.set_item(stack);
    // The owner's interpolated translation can put the model anywhere relative to its anchor.
    item.display.set_display_width(0.0);
    item.display.set_display_height(0.0);
    Some(item)
}

fn spawn_overlay(
    world: &Arc<World>,
    pos: BlockPos,
    state: BlockStateId,
    model: content_pack::OverlayModelRef<'_>,
    clip: &str,
    offset: f32,
) -> Overlay {
    let display = overlay_display(
        world,
        pos,
        model.id,
        model.orientation,
        model.bounded,
        OverlayItemTransform::from_model(model.rescaled, model.fixed_context),
        model.selector,
        model.position_tint,
    );
    let body = model.body.map(|body| {
        let display = overlay_display(
            world,
            pos,
            body.id,
            body.orientation,
            true,
            OverlayItemTransform::from_model(body.rescaled, false),
            None,
            false,
        );
        world.spawn_entity_non_save(display.clone());
        display
    });
    let mut overlay = Overlay {
        entity: display,
        body,
        phase: 0.0,
        state,
        moving: true,
        last_interval: -1,
        clip: String::new(),
        static_offset: 0.0,
    };
    // Initial trackers must receive the transition clip with the model,
    // rather than briefly rendering the destination's idle pose.
    update_overlay_clip(&mut overlay, clip);
    overlay.set_static_offset(offset);
    world.spawn_entity_non_save(overlay.entity.clone());
    overlay
}

fn tick_overlay_rotation(overlay: &mut Overlay, axis: u8, rpm: f32, tick: u64) {
    let delta = rpm * std::f32::consts::TAU / 1200.0;
    let interval = (1.5 / delta.abs()).clamp(1.0, 5.0) as u64;
    overlay.phase = (overlay.phase + delta).rem_euclid(std::f32::consts::TAU);
    let moving = rpm != 0.0;
    if moving != overlay.moving || (moving && tick.is_multiple_of(interval)) {
        let (sin, cos) = f32::midpoint(overlay.phase, delta * interval as f32).sin_cos();
        let mut spin = [0.0, 0.0, 0.0, cos];
        spin[usize::from(axis)] = sin;
        let interval_i32 = interval as i32;
        if overlay.last_interval != interval_i32 {
            overlay
                .entity
                .display
                .set_interpolation_duration(interval_i32);
            overlay.last_interval = interval_i32;
        }
        overlay.entity.display.set_left_rotation(spin);
        overlay
            .entity
            .display
            .set_interpolation_start_delta_ticks(0);
        overlay.moving = moving;
    }
}

// Return whether the world still has registered overlays or displays to clean up.
fn render(world: &Arc<World>, runtime: &Runtime, tick: u64) -> bool {
    if world.players.load().is_empty() {
        let (displays, has_overlays) =
            lock(&WORLDS)
                .get_mut(&world.uuid)
                .map_or_else(Default::default, |state| {
                    if !state.displays.is_empty() {
                        state.overlays_dirty = true;
                    }
                    (
                        std::mem::take(&mut state.displays),
                        !state.overlay_blocks.is_empty(),
                    )
                });
        for overlay in displays.into_values() {
            remove_overlay(world, &overlay);
        }
        return has_overlays;
    }
    let mut has_overlays = false;
    let Some((blocks, rotation, animations, static_offsets, mut displays, dirty)) = ({
        lock(&WORLDS).get_mut(&world.uuid).and_then(|w| {
            if w.overlay_blocks.is_empty() && w.displays.is_empty() {
                return None;
            }
            has_overlays = !w.overlay_blocks.is_empty();
            if !w.overlays_dirty && w.rotation.is_empty() {
                return None;
            }
            Some((
                Arc::clone(&w.overlay_blocks),
                Arc::clone(&w.rotation),
                Arc::clone(&w.animations),
                Arc::clone(&w.static_offsets),
                std::mem::take(&mut w.displays),
                std::mem::take(&mut w.overlays_dirty),
            ))
        })
    }) else {
        return has_overlays;
    };

    if dirty {
        displays.retain(|pos, overlay| {
            let keep = blocks.get(pos) == Some(&overlay.state);
            if !keep {
                remove_overlay(world, overlay);
            }
            keep
        });
        for (&pos, &state) in blocks.iter() {
            let Some(model) = runtime.overlays.get(state.as_u32()) else {
                continue;
            };
            let offset = if model.static_display {
                static_offsets.get(&pos).copied().unwrap_or_default()
            } else {
                0.0
            };
            let clip = animations.get(&pos).map_or("", String::as_str);
            let overlay = displays
                .entry(pos)
                .or_insert_with(|| spawn_overlay(world, pos, state, model, clip, offset));
            overlay.set_static_offset(offset);
            update_overlay_clip(overlay, clip);
            if model.bounded {
                continue;
            }
            let (axis, rpm) = rotation.get(&pos).copied().unwrap_or((1, 0.0));
            tick_overlay_rotation(overlay, axis, rpm, tick);
        }
    } else {
        for (&pos, &(axis, rpm)) in rotation.iter() {
            if let Some(overlay) = displays.get_mut(&pos) {
                tick_overlay_rotation(overlay, axis, rpm, tick);
            }
        }
    }
    if let Some(w) = lock(&WORLDS).get_mut(&world.uuid) {
        w.displays = displays;
    }
    has_overlays
}

impl Overlay {
    fn set_static_offset(&mut self, offset: f32) {
        if self.static_offset != offset {
            // The bounded overlay is centered at y + 0.5 by overlay_display.
            self.entity
                .display
                .set_translation(Vector3::new(0.0, 0.5 + offset, 0.0));
            self.static_offset = offset;
        }
    }
}

pub const unsafe fn world<'a>(world: WorldRef) -> Option<&'a World> {
    // SAFETY: the caller keeps the world alive for the operation.
    unsafe { world.cast::<World>().as_ref() }
}

unsafe extern "C" fn read(raw: WorldRef, pos: *const Pos, out: *mut u32, count: usize) -> bool {
    if count > MAX_BATCH || pos.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: world and both arrays are live for the call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    for i in 0..count {
        // SAFETY: i is in bounds of both caller-provided arrays.
        unsafe {
            *out.add(i) = world
                .get_block_state_id_if_loaded(&block_pos(*pos.add(i)))
                .map_or(abi::UNLOADED_STATE, BlockStateId::as_u32);
        }
    }
    true
}

/// The server's owning handle for a borrowed world, for engine calls that need an `Arc`.
pub fn shared(world: &World) -> Option<Arc<World>> {
    let server = native::SERVER.get()?;
    server
        .worlds
        .load()
        .iter()
        .find(|w| w.uuid == world.uuid)
        .cloned()
}

fn native_write_flags(flags: u8) -> Option<BlockFlags> {
    if flags & !(abi::UPDATE_ALL | abi::UPDATE_MOVED | abi::UPDATE_KNOWN_SHAPE) != 0 {
        return None;
    }
    let mut native = BlockFlags::from_bits(u32::from(flags & abi::UPDATE_ALL))?;
    if flags & abi::UPDATE_MOVED != 0 {
        native |= BlockFlags::MOVED
            | BlockFlags::SKIP_DROPS
            | BlockFlags::SKIP_BLOCK_ENTITY_REPLACED_CALLBACK;
    }
    if flags & abi::UPDATE_KNOWN_SHAPE != 0 {
        native |= BlockFlags::UPDATE_KNOWN_SHAPE;
    }
    Some(native)
}

unsafe extern "C" fn write(raw: WorldRef, updates: *const BlockUpdate, count: usize) -> usize {
    if count > MAX_BATCH || updates.is_null() {
        return 0;
    }
    // SAFETY: world and update list are live for the call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return 0;
    };
    // SAFETY: the caller provides count consecutive updates.
    let updates = unsafe { std::slice::from_raw_parts(updates, count) };
    let Some(validated) = updates
        .iter()
        .map(|update| {
            let pos = block_pos(update.position);
            let state = BlockStateId::from_runtime_id(update.state)?;
            let flags = native_write_flags(update.flags & !abi::UPDATE_FROM_NEIGHBOR_SHAPES)?;
            world.get_block_state_id_if_loaded(&pos)?;
            let resolve_shape = update.flags & abi::UPDATE_FROM_NEIGHBOR_SHAPES != 0;
            Some((pos, state, flags, resolve_shape))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return 0;
    };
    for (pos, mut state, flags, resolve_shape) in validated {
        if resolve_shape {
            state = world.update_from_neighbor_shapes(state, &pos);
        }
        world.set_block_state(&pos, state, flags);
    }
    count
}

unsafe extern "C" fn command_world(source: *const c_void) -> WorldRef {
    // SAFETY: the command context is live for the full callback.
    unsafe { source.cast::<CommandContext<'_>>().as_ref() }
        .and_then(|source| source.source.world.as_deref())
        .map_or(ptr::null(), |world| ptr::from_ref(world).cast())
}

fn empty_lazy_entity_nbt(
    world: &World,
    pos: &BlockPos,
) -> Option<pumpkin_nbt::compound::NbtCompound> {
    let state = world.get_block_state_id_if_loaded(pos)?;
    let entry = content::state(state.as_u32())?;
    if !entry.lazy_entity {
        return None;
    }
    let id = entry.entity?;
    let mut nbt = pumpkin_nbt::compound::NbtCompound::new();
    nbt.put_string("id", id.to_owned());
    nbt.put_int("x", pos.0.x);
    nbt.put_int("y", pos.0.y);
    nbt.put_int("z", pos.0.z);
    Some(nbt)
}

unsafe extern "C" fn read_entity(raw: WorldRef, pos: Pos, out: Sink) -> bool {
    // SAFETY: world and sink are borrowed for the operation.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(pos);
    let nbt = if let Some(entity) = world.get_block_entity(&pos) {
        if !entity.as_any().is::<ContentBlockEntity>() {
            return false;
        }
        let Some(nbt) = world.get_block_entity_nbt(&pos) else {
            return false;
        };
        nbt
    } else {
        let Some(nbt) = empty_lazy_entity_nbt(world, &pos) else {
            return false;
        };
        nbt
    };
    let bytes = Nbt::from(nbt).write_canonical();
    // SAFETY: bytes are valid until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn chest_blocked(raw: WorldRef, pos: Pos) -> i32 {
    // SAFETY: the world is borrowed for the synchronous callback.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return -1;
    }
    i32::from(pumpkin_core::block::blocks::chests::is_chest_blocked(
        world, &pos,
    ))
}

unsafe extern "C" fn content_entity_snapshot(
    raw: WorldRef,
    pos: Pos,
    state: *mut u32,
    incarnation: *mut u64,
    out: Sink,
) -> bool {
    // SAFETY: the callback borrows the world and distinct output slots.
    let (Some(world), Some(state), Some(incarnation)) =
        (unsafe { (world(raw), state.as_mut(), incarnation.as_mut()) })
    else {
        return false;
    };
    if world.level.cancel_token.is_cancelled()
        || world
            .get_block_state_id_if_loaded(&block_pos(pos))
            .is_none()
    {
        return false;
    }
    let Some((current, identity, nbt)) = world.content_entity_snapshot(&block_pos(pos)) else {
        return false;
    };
    let bytes = Nbt::from(nbt).write_canonical();
    if bytes.len() > abi::MAX_BLOCK_ENTITY_BYTES {
        return false;
    }
    *state = current.as_u32();
    *incarnation = identity;
    // SAFETY: bytes and the sink are live until the synchronous call returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

fn valid_metadata_key(namespace: &str, key: &str) -> bool {
    let valid = |value: &str, path: bool| {
        !value.is_empty()
            && value.len() <= 128
            && value.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'_' | b'-' | b'.')
                    || (path && b == b'/')
            })
    };
    valid(namespace, false) && valid(key, true)
}

unsafe extern "C" fn native_block_metadata_snapshot(
    raw: WorldRef,
    pos: Pos,
    namespace: Str,
    key: Str,
    state: *mut u32,
    incarnation: *mut u64,
    out: Sink,
) -> bool {
    // SAFETY: the world, strings and distinct output slots are borrowed for this call.
    let (Some(world), namespace, key, Some(state), Some(incarnation)) = (unsafe {
        (
            world(raw),
            namespace.str(),
            key.str(),
            state.as_mut(),
            incarnation.as_mut(),
        )
    }) else {
        return false;
    };
    if world.level.cancel_token.is_cancelled() || !valid_metadata_key(namespace, key) {
        return false;
    }
    let Some((current, identity, value)) =
        world.native_block_metadata_snapshot(&block_pos(pos), namespace, key)
    else {
        return false;
    };
    let bytes = match value {
        None => Vec::new(),
        Some(pumpkin_nbt::tag::NbtTag::ByteArray(bytes))
            if !bytes.is_empty() && bytes.len() <= abi::MAX_BLOCK_ENTITY_METADATA_BYTES =>
        {
            bytes
                .iter()
                .map(|v| u8::from_ne_bytes(v.to_ne_bytes()))
                .collect()
        }
        Some(_) => return false,
    };
    *state = current.as_u32();
    *incarnation = identity;
    // SAFETY: the synchronous sink borrows the bytes until it returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn compare_native_block_metadata(
    raw: WorldRef,
    pos: Pos,
    state: u32,
    incarnation: u64,
    namespace: Str,
    key: Str,
    expected: Str,
    replacement: Str,
) -> bool {
    if expected.len > abi::MAX_BLOCK_ENTITY_METADATA_BYTES
        || replacement.len > abi::MAX_BLOCK_ENTITY_METADATA_BYTES
    {
        return false;
    }
    // SAFETY: the world and all strings/byte slices are borrowed for this call.
    let (Some(world), namespace, key, expected, replacement) = (unsafe {
        (
            world(raw),
            namespace.str(),
            key.str(),
            expected.bytes(),
            replacement.bytes(),
        )
    }) else {
        return false;
    };
    let Some(state) = BlockStateId::from_runtime_id(state) else {
        return false;
    };
    if world.level.cancel_token.is_cancelled() || !valid_metadata_key(namespace, key) {
        return false;
    }
    let tag = |bytes: &[u8]| {
        (!bytes.is_empty()).then(|| {
            pumpkin_nbt::tag::NbtTag::ByteArray(
                bytes
                    .iter()
                    .map(|b| i8::from_ne_bytes([*b]))
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            )
        })
    };
    world.compare_native_block_metadata(
        &block_pos(pos),
        (state, incarnation),
        namespace,
        key,
        tag(expected).as_ref(),
        tag(replacement),
    )
}

unsafe extern "C" fn native_sign_line_snapshot(
    raw: WorldRef,
    pos: Pos,
    front: bool,
    line: u8,
    state: *mut u32,
    incarnation: *mut u64,
    out: Sink,
) -> bool {
    // SAFETY: the world and distinct output slots are borrowed for this call.
    let (Some(world), Some(state), Some(incarnation)) =
        (unsafe { (world(raw), state.as_mut(), incarnation.as_mut()) })
    else {
        return false;
    };
    if world.level.cancel_token.is_cancelled() || line >= 4 {
        return false;
    }
    let Some((current, identity, messages)) =
        world.native_sign_line_snapshot(&block_pos(pos), front, usize::from(line))
    else {
        return false;
    };
    if messages
        .iter()
        .any(|line| line.len() > abi::MAX_SIGN_LINE_COMPONENT_BYTES)
    {
        return false;
    }
    *state = current.as_u32();
    *incarnation = identity;
    for (index, value) in (0u64..).zip(messages) {
        // SAFETY: each string is live until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, index, Str::new(value.as_bytes())) };
    }
    true
}

unsafe extern "C" fn compare_native_sign_line(
    raw: WorldRef,
    pos: Pos,
    state: u32,
    incarnation: u64,
    front: bool,
    line: u8,
    expected_raw: Str,
    expected_filtered: Str,
    replacement: Str,
) -> bool {
    if line >= 4
        || expected_raw.len > abi::MAX_SIGN_LINE_COMPONENT_BYTES
        || expected_filtered.len > abi::MAX_SIGN_LINE_COMPONENT_BYTES
        || replacement.len > 1536
    {
        return false;
    }
    // SAFETY: the world and strings are borrowed for this call.
    let (Some(world), Ok(expected_raw), Ok(expected_filtered), Ok(replacement)) = (unsafe {
        (
            world(raw),
            std::str::from_utf8(expected_raw.bytes()),
            std::str::from_utf8(expected_filtered.bytes()),
            std::str::from_utf8(replacement.bytes()),
        )
    }) else {
        return false;
    };
    let Some(state) = BlockStateId::from_runtime_id(state) else {
        return false;
    };
    if world.level.cancel_token.is_cancelled() || replacement.encode_utf16().count() > 384 {
        return false;
    }
    world.compare_native_sign_line(
        &block_pos(pos),
        (state, incarnation),
        front,
        usize::from(line),
        [expected_raw, expected_filtered],
        replacement,
    )
}

unsafe extern "C" fn lectern_book_snapshot(
    raw: WorldRef,
    pos: Pos,
    state: *mut u32,
    incarnation: *mut u64,
    page: *mut i32,
    out: Sink,
) -> bool {
    // SAFETY: the world and distinct output pointers are borrowed for the call.
    let (Some(world), Some(state), Some(incarnation), Some(page)) = (unsafe {
        (
            world(raw),
            state.as_mut(),
            incarnation.as_mut(),
            page.as_mut(),
        )
    }) else {
        return false;
    };
    if world.level.cancel_token.is_cancelled()
        || world
            .get_block_state_id_if_loaded(&block_pos(pos))
            .is_none()
    {
        return false;
    }
    let Some((current, identity, current_page, book)) =
        world.lectern_book_snapshot(&block_pos(pos))
    else {
        return false;
    };
    let bytes = Nbt::from(book).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    *state = current.as_u32();
    *incarnation = identity;
    *page = current_page;
    // SAFETY: the stack bytes are borrowed by the synchronous sink.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn compare_lectern_book(
    raw: WorldRef,
    pos: Pos,
    state: u32,
    incarnation: u64,
    expected_page: i32,
    expected: Str,
    replacement: Str,
    page: i32,
) -> bool {
    if expected.len > abi::MAX_STACK_BYTES || replacement.len > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: world and NBT are borrowed for this call.
    let (Some(world), Some(expected), Some(saved)) = (unsafe {
        (
            world(raw).and_then(shared),
            read_nbt(expected.bytes()),
            read_nbt(replacement.bytes()),
        )
    }) else {
        return false;
    };
    let (Some(state), Some(book)) = (
        BlockStateId::from_runtime_id(state),
        crate::stacks::read_stack(replacement),
    ) else {
        return false;
    };
    if world.level.cancel_token.is_cancelled() || book.to_nbt().as_ref() != Some(&saved) {
        return false;
    }
    world.compare_lectern_book(
        &block_pos(pos),
        state,
        incarnation,
        expected_page,
        &expected,
        book,
        page,
    )
}

unsafe extern "C" fn compare_content_entity(
    raw: WorldRef,
    pos: Pos,
    state: u32,
    incarnation: u64,
    expected: Str,
    replacement: Str,
) -> bool {
    if expected.len > abi::MAX_BLOCK_ENTITY_BYTES || replacement.len > abi::MAX_BLOCK_ENTITY_BYTES {
        return false;
    }
    // SAFETY: the caller borrows the world and both NBT inputs for this call.
    let (world, expected, replacement) = unsafe {
        (
            world(raw),
            read_nbt(expected.bytes()),
            read_nbt(replacement.bytes()),
        )
    };
    let state = BlockStateId::from_runtime_id(state);
    match (world, state, expected, replacement) {
        (Some(world), Some(state), Some(expected), Some(replacement))
            if !world.level.cancel_token.is_cancelled() =>
        {
            if let Some((checkpoint, committed)) = crate::saved_data::external_checkpoint() {
                return !committed
                    && crate::player_transactions::compare_managed_block(
                        world,
                        block_pos(pos),
                        pumpkin_core::world::BlockCellSnapshot {
                            state,
                            incarnation,
                            entity: Some(expected),
                        },
                        replacement,
                        checkpoint,
                    )
                    .is_some();
            }
            world.compare_content_entity(
                &block_pos(pos),
                state,
                incarnation,
                &expected,
                &replacement,
            )
        }
        _ => false,
    }
}

pub fn commit_content_entity_archive(
    path: &Path,
    archive: crate::menu_checkpoint::transfer::Edit,
    cell: crate::menu_checkpoint::transfer::Edit,
    storage: &mut impl crate::menu_checkpoint::transfer::Storage,
) -> crate::saved_data::TransferOutcome {
    commit_guarded_content_archive(path, archive, Some(cell), storage)
}

fn commit_guarded_content_archive(
    path: &Path,
    archive: crate::menu_checkpoint::transfer::Edit,
    cell: Option<crate::menu_checkpoint::transfer::Edit>,
    storage: &mut impl crate::menu_checkpoint::transfer::Storage,
) -> crate::saved_data::TransferOutcome {
    let transfer = crate::menu_checkpoint::transfer::Transfer {
        id: uuid::Uuid::new_v4(),
        edits: std::iter::once(archive).chain(cell).collect(),
    };
    crate::saved_data::commit_persisted_archive_transfer(path, &transfer, storage)
}

fn journal_content_entity_archive(
    world: &World,
    cell: &abi::ContentEntityEdit,
    archive: &abi::OutputArchiveEdit,
) -> Option<()> {
    use crate::menu_checkpoint::{
        self,
        transfer::block::{BlockStorage, LiveCellStorage},
    };
    use crate::saved_data::{self, TransferOutcome};
    use pumpkin_core::world::BlockCellSnapshot;

    if cell.incarnation == 0 || saved_data::external_checkpoint().is_some() {
        return None;
    }
    let state = BlockStateId::from_runtime_id(cell.state)?;
    let before = BlockCellSnapshot {
        state,
        incarnation: cell.incarnation,
        entity: Some(crate::block_output::optional_entity(cell.expected)??),
    };
    let after = crate::block_output::optional_entity(cell.replacement)??;
    let archive = crate::block_output::archive_edit(archive)?;
    let server = world.server.upgrade()?;
    let dimension = menu_checkpoint::dimension_key(world)?;
    let position = block_pos(cell.position);
    let pos = [position.0.x, position.0.y, position.0.z];
    let root = &world.level.level_folder.root_folder;
    let path = saved_data::world_save_path(world);
    let gate = world.try_entity_checkpoint()?;
    let ((), change) = world.with_block_checkpoint(&gate, position, |checkpoint| {
        let mut storage = BlockStorage {
            server: &server,
            root,
        };
        if before.entity.as_ref() == Some(&after) {
            if checkpoint.snapshot().as_ref() != Some(&before) {
                return None;
            }
            match commit_guarded_content_archive(&path, archive, None, &mut storage) {
                TransferOutcome::Rejected(_) => return None,
                TransferOutcome::Applied => return Some(()),
                TransferOutcome::CommittedPending(_) => {
                    saved_data::fail_stop("guarded archive compare requires recovery")
                }
            }
        }
        let (mut storage, edit) = LiveCellStorage::prepare(
            &server,
            checkpoint,
            dimension,
            pos,
            before,
            state,
            Some(after),
            storage,
        )?;
        match commit_content_entity_archive(&path, archive, edit?, &mut storage) {
            TransferOutcome::Rejected(_) => None,
            TransferOutcome::Applied => Some(()),
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("content entity archive compare requires recovery")
            }
        }
    })?;
    debug_assert!(change.is_none());
    Some(())
}

unsafe extern "C" fn compare_content_entity_archive(
    raw: WorldRef,
    cell: *const abi::ContentEntityEdit,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the ABI borrows the world and both descriptors for this call.
    let (Some(world), Some(cell), Some(archive)) =
        (unsafe { (world(raw), cell.as_ref(), archive.as_ref()) })
    else {
        return false;
    };
    journal_content_entity_archive(world, cell, archive).is_some()
}

unsafe extern "C" fn compare_replace_content_entity(
    raw: WorldRef,
    pos: Pos,
    expected_state: u32,
    incarnation: u64,
    expected: Str,
    destination: u32,
    replacement: Str,
) -> bool {
    if expected.len > abi::MAX_BLOCK_ENTITY_BYTES || replacement.len > abi::MAX_BLOCK_ENTITY_BYTES {
        return false;
    }
    // SAFETY: the caller borrows the world and both NBT inputs for this call.
    let (world, expected) = unsafe { (world(raw), read_nbt(expected.bytes())) };
    let state = BlockStateId::from_runtime_id(expected_state);
    let destination = BlockStateId::from_runtime_id(destination);
    let (Some(world), Some(state), Some(expected), Some(destination)) =
        (world.and_then(shared), state, expected, destination)
    else {
        return false;
    };
    if world.level.cancel_token.is_cancelled() {
        return false;
    }
    let replacement = if replacement.len == 0 {
        None
    } else {
        // SAFETY: replacement is a bounded borrowed byte string.
        let Some(nbt) = read_nbt(unsafe { replacement.bytes() }) else {
            return false;
        };
        Some(nbt)
    };
    world.compare_replace_content_entity(
        &block_pos(pos),
        state,
        incarnation,
        &expected,
        destination,
        replacement.as_ref(),
    )
}

pub fn commit_content_entity_replacement(
    path: &Path,
    archive: crate::menu_checkpoint::transfer::Edit,
    cell: crate::menu_checkpoint::transfer::Edit,
    storage: &mut impl crate::menu_checkpoint::transfer::Storage,
) -> crate::saved_data::TransferOutcome {
    let transfer = crate::menu_checkpoint::transfer::Transfer {
        id: uuid::Uuid::new_v4(),
        edits: vec![archive, cell],
    };
    crate::saved_data::commit_persisted_archive_transfer(path, &transfer, storage)
}

fn journal_content_entity_replacement(
    world: &World,
    cell: &abi::OutputCellEdit,
    archive: &abi::OutputArchiveEdit,
) -> Option<()> {
    use crate::menu_checkpoint::{
        self,
        transfer::block::{BlockStorage, LiveCellStorage},
    };
    use crate::saved_data::{self, TransferOutcome};
    use pumpkin_core::world::BlockCellSnapshot;

    if cell.incarnation == 0 || saved_data::external_checkpoint().is_some() {
        return None;
    }
    let state = BlockStateId::from_runtime_id(cell.state)?;
    let destination = BlockStateId::from_runtime_id(cell.replacement_state)?;
    if state == destination {
        return None;
    }
    let before = BlockCellSnapshot {
        state,
        incarnation: cell.incarnation,
        entity: Some(crate::block_output::optional_entity(cell.expected)??),
    };
    let after = crate::block_output::optional_entity(cell.replacement)?;
    let archive = crate::block_output::archive_edit(archive)?;
    let server = world.server.upgrade()?;
    let dimension = menu_checkpoint::dimension_key(world)?;
    let position = block_pos(cell.position);
    let pos = [position.0.x, position.0.y, position.0.z];
    let root = &world.level.level_folder.root_folder;
    let path = saved_data::world_save_path(world);
    let gate = world.try_entity_checkpoint()?;
    let ((), change) = world.with_block_checkpoint(&gate, position, |checkpoint| {
        let (mut storage, edit) = LiveCellStorage::prepare(
            &server,
            checkpoint,
            dimension,
            pos,
            before,
            destination,
            after,
            BlockStorage {
                server: &server,
                root,
            },
        )?;
        match commit_content_entity_replacement(&path, archive, edit?, &mut storage) {
            TransferOutcome::Rejected(_) => None,
            TransferOutcome::Applied => Some(()),
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("content entity replacement requires recovery")
            }
        }
    })?;
    drop(gate);
    if let Some(change) = change {
        change.publish(world);
    }
    Some(())
}

unsafe extern "C" fn compare_replace_content_entity_archive(
    raw: WorldRef,
    cell: *const abi::OutputCellEdit,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the ABI borrows the world and both descriptors for this call.
    let (Some(world), Some(cell), Some(archive)) =
        (unsafe { (world(raw), cell.as_ref(), archive.as_ref()) })
    else {
        return false;
    };
    journal_content_entity_replacement(world, cell, archive).is_some()
}

pub fn commit_entity_write_archive(
    path: &Path,
    archive: crate::menu_checkpoint::transfer::Edit,
    cell: crate::menu_checkpoint::transfer::Edit,
    storage: &mut impl crate::menu_checkpoint::transfer::Storage,
) -> crate::saved_data::TransferOutcome {
    let transfer = crate::menu_checkpoint::transfer::Transfer {
        id: uuid::Uuid::new_v4(),
        edits: vec![archive, cell],
    };
    crate::saved_data::commit_persisted_archive_transfer(path, &transfer, storage)
}

fn journal_entity_write(
    world: &World,
    pos: Pos,
    nbt: Str,
    archive: &abi::OutputArchiveEdit,
) -> Option<()> {
    use crate::menu_checkpoint::{
        self,
        transfer::block::{BlockStorage, LiveCellStorage},
    };
    use crate::saved_data::{self, TransferOutcome};

    if nbt.len > MAX_STATE_BYTES || saved_data::external_checkpoint().is_some() {
        return None;
    }
    let mut replacement = crate::block_output::optional_entity(nbt)??;
    let archive = crate::block_output::archive_edit(archive)?;
    let server = world.server.upgrade()?;
    let dimension = menu_checkpoint::dimension_key(world)?;
    let position = block_pos(pos);
    let coordinates = [position.0.x, position.0.y, position.0.z];
    let root = &world.level.level_folder.root_folder;
    let path = saved_data::world_save_path(world);
    let gate = world.try_entity_checkpoint()?;
    let ((), change) = world.with_block_checkpoint(&gate, position, |checkpoint| {
        let before = checkpoint.snapshot()?;
        let entity = before.entity.as_ref()?;
        let id = entity.get_string("id")?;
        replacement.put_string("id", id.to_owned());
        replacement.put_int("x", coordinates[0]);
        replacement.put_int("y", coordinates[1]);
        replacement.put_int("z", coordinates[2]);
        let state = before.state;
        let (mut storage, edit) = LiveCellStorage::prepare(
            &server,
            checkpoint,
            dimension,
            coordinates,
            before,
            state,
            Some(replacement),
            BlockStorage {
                server: &server,
                root,
            },
        )?;
        match commit_entity_write_archive(&path, archive, edit?, &mut storage) {
            TransferOutcome::Rejected(_) => None,
            TransferOutcome::Applied => Some(()),
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("content entity write requires recovery")
            }
        }
    })?;
    debug_assert!(change.is_none());
    Some(())
}

unsafe extern "C" fn write_entity_archive(
    raw: WorldRef,
    pos: Pos,
    nbt: Str,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the world and archive descriptor are borrowed for this call.
    let (Some(world), Some(archive)) = (unsafe { (world(raw), archive.as_ref()) }) else {
        return false;
    };
    journal_entity_write(world, pos, nbt, archive).is_some()
}

unsafe extern "C" fn write_entity(raw: WorldRef, pos: Pos, nbt: Str) -> bool {
    if nbt.len > MAX_STATE_BYTES {
        return false;
    }
    // SAFETY: the world and NBT are live for this call.
    let (Some(world), bytes) = (unsafe { world(raw) }, unsafe { nbt.bytes() }) else {
        return false;
    };
    let (Some(data), pos) = (read_nbt(bytes), block_pos(pos)) else {
        return false;
    };
    let Some(entity) = world.ensure_content_block_entity(&pos) else {
        return false;
    };
    let Some(entity) = entity.as_any().downcast_ref::<ContentBlockEntity>() else {
        return false;
    };
    entity.set_data(data);
    let mut saved = pumpkin_nbt::compound::NbtCompound::new();
    entity.write_internal(&mut saved);
    world.add_block_entity_nbt(pos, &saved);
    true
}

/// Named-root Java NBT that fills the whole input.
pub fn read_nbt(bytes: &[u8]) -> Option<pumpkin_nbt::compound::NbtCompound> {
    let mut reader = std::io::Cursor::new(bytes);
    let nbt = Nbt::read(&mut pumpkin_nbt::deserializer::NbtReadHelperJava::new(
        &mut reader,
    ))
    .ok()?;
    (reader.position() == bytes.len() as u64).then_some(nbt.root_tag)
}

unsafe extern "C" fn read_block_entity(raw: WorldRef, pos: Pos, out: Sink) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return false;
    }
    let nbt = world
        .get_block_entity_nbt(&pos)
        .or_else(|| {
            // After a state replacement, a saved but not yet instantiated entity
            // cannot be loaded against the new state. Its pending NBT remains
            // available until the synchronous replacement callback returns.
            if !REPLACED_ENTITY.with(|current| current.get() == Some((raw, pos))) {
                return None;
            }
            world
                .level
                .read_chunk_sync(&pos.chunk_position(), |chunk| {
                    world.get_block_entity_nbt_in_chunk(chunk, &pos)
                })
                .flatten()
        })
        .or_else(|| empty_lazy_entity_nbt(world, &pos));
    let Some(nbt) = nbt else {
        return false;
    };
    let bytes = Nbt::from(nbt).write_canonical();
    // SAFETY: bytes are valid until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn redstone_conductor(raw: WorldRef, pos: Pos) -> i32 {
    // SAFETY: the world is borrowed for this call.
    unsafe { world(raw) }
        .and_then(|world| world.get_block_state_id_if_loaded(&block_pos(pos)))
        .map_or(-1, |state| i32::from(state.to_state().is_solid_block()))
}

unsafe extern "C" fn apply_block_transformer(
    raw: WorldRef,
    origin: Pos,
    direction: u8,
    tool: Str,
) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(direction), Some(tool)) = (
        (unsafe { world(raw) }).and_then(shared),
        BlockDirection::all().get(usize::from(direction)).copied(),
        crate::stacks::read_stack(tool),
    ) else {
        return false;
    };
    let origin = block_pos(origin);
    let delta = direction.to_offset();
    let (Some(x), Some(y), Some(z)) = (
        origin.0.x.checked_add(delta.x),
        origin.0.y.checked_add(delta.y),
        origin.0.z.checked_add(delta.z),
    ) else {
        return false;
    };
    let end = BlockPos(Vector3::new(x, y, z));
    if world.get_block_state_id_if_loaded(&origin).is_none()
        || world.get_block_state_id_if_loaded(&end).is_none()
    {
        return false;
    }
    let Some((pos, face, _)) =
        world.ray_trace_block(origin.to_centered_f64(), end.to_centered_f64(), false)
    else {
        return false;
    };
    pumpkin_core::item::items::hoe::apply_block_transformer(
        &world,
        &tool,
        pos,
        face,
        world.get_block(&pos),
    )
    .is_some()
}

unsafe extern "C" fn harvest_replant(
    raw: WorldRef,
    source: abi::EntityRef,
    pos: Pos,
    mature: u32,
    replanted: u32,
    main_hand: bool,
) -> bool {
    use pumpkin_core::{
        plugin::api::events::player::player_harvest_block::PlayerHarvestBlockEvent,
        world::game_event::GameEventContext,
    };
    use pumpkin_data::{game_event::GameEvent, world::WorldEvent};

    // SAFETY: the world and actor are borrowed through this call.
    let (Some(world), Some(player)) = (
        unsafe { world(raw) }.and_then(shared),
        unsafe { entity(source) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    let (Some(mature), Some(replanted)) = (
        BlockStateId::from_runtime_id(mature),
        BlockStateId::from_runtime_id(replanted),
    ) else {
        return false;
    };
    let pos = block_pos(pos);
    let crop = mature.to_block();
    if mature == replanted
        || crop != replanted.to_block()
        || crop.is_air()
        || mature.to_state().block_entity_type != u16::MAX
        || replanted.to_state().block_entity_type != u16::MAX
        || pumpkin_core::world::is_protected_cell(mature)
        || !Arc::ptr_eq(&world, &player.world())
        || player.is_spectator()
        || !player.living_entity.is_alive()
        || world.get_block_state_id_if_loaded(&pos) != Some(mature)
        || world.is_in_spawn_protection(player, &pos)
    {
        return false;
    }
    if !world.worldborder.lock().is_ok_and(|border| {
        let center = pos.to_centered_f64();
        border.is_within_bounds(center.x, center.z, 0.0)
    }) || !interaction::dispatch_global_block_permission(&world, player, pos, mature, false)
        || !player_block_permission(&world, player, pos, mature, false)
    {
        return false;
    }
    let hand = if main_hand { Hand::Right } else { Hand::Left };
    let tool = player.inventory().get_stack_in_hand(hand);
    let params = LootContextParameters {
        world: Some(world.as_ref()),
        tool: Some(tool),
        block_state: Some(mature.to_state()),
        position: Some(pos.to_centered_f64()),
        this_entity: Some(player),
        ..Default::default()
    };
    let mut drops = pumpkin_core::block::collect_loot(&world, crop, &pos, &params);
    if let Some(seed) = drops.iter_mut().find(|stack| stack.item.id == crop.item_id) {
        seed.decrement(1);
    }
    let (Some(player_arc), Some(server)) = (
        world.get_player_by_uuid(player.gameprofile.id),
        world.server.upgrade(),
    ) else {
        return false;
    };
    drops.retain(|stack| !stack.is_empty());
    let event = server.plugin_manager.fire_blocking(
        &server,
        PlayerHarvestBlockEvent {
            player: player_arc,
            block_pos: pos,
            harvested_items: drops,
            cancelled: false,
        },
    );
    if event.cancelled {
        return false;
    }
    if world
        .set_block_state_if(&pos, replanted, BlockFlags::NOTIFY_ALL, |current| {
            current == mature
        })
        .is_none()
    {
        return false;
    }
    if world.level_info.load().game_rules.block_drops {
        for stack in event.harvested_items {
            world.drop_stack(&pos, stack);
        }
    }
    world.sync_world_event(
        WorldEvent::ParticlesDestroyBlock,
        pos,
        i32::from(replanted.vanilla_view().as_u16()),
    );
    world.emit_game_event_with_context(
        GameEvent::BlockDestroy.name(),
        pos.to_centered_f64(),
        &GameEventContext {
            source_entity: Some(player),
        },
    );
    true
}

unsafe extern "C" fn block_drops(raw: WorldRef, pos: Pos, tool: Str, out: Sink) -> bool {
    // SAFETY: the world is borrowed for this call.
    unsafe { world(raw) }
        .and_then(shared)
        .is_some_and(|world| collect_block_drops(&world, block_pos(pos), tool, &out, None))
}

unsafe extern "C" fn block_drops_with_player_actor(
    raw: WorldRef,
    pos: Pos,
    tool: Str,
    out: Sink,
) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return false;
    }
    let actor = Entity::new(world.clone(), pos.to_centered_f64(), &EntityType::PLAYER);
    collect_block_drops(&world, pos, tool, &out, Some(&actor))
}

fn collect_block_drops(
    world: &Arc<World>,
    pos: BlockPos,
    tool: Str,
    out: &Sink,
    actor: Option<&dyn EntityBase>,
) -> bool {
    let Some(id) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    let tool = if tool.len == 0 {
        None
    } else {
        let Some(tool) = crate::stacks::read_stack(tool) else {
            return false;
        };
        Some(tool)
    };
    let params = LootContextParameters {
        world: Some(world.as_ref()),
        tool,
        block_state: Some(BlockState::from_id(id)),
        position: Some(pos.to_f64()),
        this_entity: actor,
        ..Default::default()
    };
    let drops = pumpkin_core::block::collect_loot(world, Block::from_state_id(id), &pos, &params);
    for (index, stack) in (0u64..).zip(drops) {
        if let Some(saved) = stack.to_nbt() {
            let bytes = Nbt::from(saved).write_canonical();
            // SAFETY: bytes are valid until the synchronous sink returns.
            unsafe { (out.put)(out.ctx, index, Str::new(&bytes)) };
        }
    }
    true
}

unsafe extern "C" fn restore_block_entity(raw: WorldRef, pos: Pos, nbt: Str) -> bool {
    if nbt.len > abi::MAX_BLOCK_ENTITY_BYTES {
        return false;
    }
    // SAFETY: the world and NBT are live for this call.
    let (Some(world), bytes) = (unsafe { world(raw) }, unsafe { nbt.bytes() }) else {
        return false;
    };
    let pos = block_pos(pos);
    let (Some(state), Some(mut saved)) =
        (world.get_block_state_id_if_loaded(&pos), read_nbt(bytes))
    else {
        return false;
    };
    // The placed destination block already made its own entity (or is a lazy content entity),
    // so a matching id is vanilla's `BlockEntityType.isValid(state)`.
    let existing = world.get_block_entity(&pos);
    let expected_id = existing.as_ref().map_or_else(
        || {
            content::state(state.as_u32())
                .filter(|entry| entry.lazy_entity)
                .and_then(|entry| entry.entity)
        },
        |current| Some(current.resource_location()),
    );
    let Some(expected_id) = expected_id else {
        return false;
    };
    if saved.get_string("id") != Some(expected_id) {
        return false;
    }
    if existing.is_none() && is_empty_lazy_content_entity(&saved) {
        return true;
    }
    saved.put_int("x", pos.0.x);
    saved.put_int("y", pos.0.y);
    saved.put_int("z", pos.0.z);
    let Some(entity) = pumpkin_core::block::entities::block_entity_from_nbt(&saved) else {
        return false;
    };
    world.add_block_entity(entity);
    true
}

unsafe extern "C" fn rotate(raw: WorldRef, pos: Pos, axis: u8, rpm: f32) -> bool {
    if axis > 2 || !rpm.is_finite() || rpm.abs() > 1024.0 {
        return false;
    }
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(pos);
    let mut worlds = lock(&WORLDS);
    let Some(w) = worlds.get_mut(&world.uuid) else {
        return false;
    };
    if !w.overlay_blocks.get(&pos).is_some_and(|state| {
        RUNTIME
            .get()
            .and_then(|runtime| runtime.overlays.get(state.as_u32()))
            .is_some_and(|model| !model.bounded)
    }) {
        return false;
    }
    w.set_rotation(pos, axis, rpm);
    true
}

pub unsafe extern "C" fn block_animation(raw: WorldRef, pos: Pos, clip: Str) -> bool {
    // SAFETY: the world and clip are borrowed for this call.
    let (Some(world), clip) = (unsafe { world(raw) }, unsafe { clip.str() }) else {
        return false;
    };
    if clip.len() > 256 || clip.chars().any(char::is_control) {
        return false;
    }
    let pos = block_pos(pos);
    let mut worlds = lock(&WORLDS);
    let Some(w) = worlds.get_mut(&world.uuid) else {
        return false;
    };
    if !w.overlay_blocks.contains_key(&pos) {
        return false;
    }
    if clip.is_empty() {
        w.clear_animation(pos);
    } else {
        w.set_animation(pos, clip);
    }
    true
}

pub unsafe extern "C" fn set_static_display_offset(
    raw: WorldRef,
    pos: Pos,
    expected: u32,
    offset: f32,
) -> bool {
    // SAFETY: the caller lends the world during this synchronous operation.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    if !offset.is_finite() || !(-4.0..=4.0).contains(&offset) {
        return false;
    }
    if RUNTIME
        .get()
        .and_then(|runtime| runtime.overlays.get(expected))
        .is_none_or(|model| !model.static_display)
    {
        return false;
    }
    let pos = block_pos(pos);
    if world
        .get_block_state_id_if_loaded(&pos)
        .is_none_or(|state| state.as_u32() != expected)
    {
        return false;
    }
    let mut worlds = lock(&WORLDS);
    let Some(w) = worlds.get_mut(&world.uuid) else {
        return false;
    };
    w.set_static_offset(pos, expected, offset)
}

unsafe extern "C" fn has_neighbor_signal(raw: WorldRef, pos: Pos) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(pos);
    world.get_block_state_id_if_loaded(&pos).is_some() && block_receives_redstone_power(world, &pos)
}

unsafe extern "C" fn best_neighbor_signal(raw: WorldRef, pos: Pos) -> u8 {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return 0;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return 0;
    }
    let mut best = 0;
    for direction in BlockDirection::all() {
        let neighbor = pos.offset(direction.to_offset());
        let (block, state) = world.get_block_and_state(&neighbor);
        best = best.max(get_redstone_power(
            block, state, world, &neighbor, direction,
        ));
        if best >= 15 {
            return 15;
        }
    }
    best
}

unsafe extern "C" fn signal(raw: WorldRef, pos: Pos, direction: u8) -> u8 {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(direction)) = (
        unsafe { world(raw) },
        BlockDirection::all().get(usize::from(direction)).copied(),
    ) else {
        return 0;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return 0;
    }
    let (block, state) = world.get_block_and_state(&pos);
    get_redstone_power(block, state, world, &pos, direction)
}

unsafe extern "C" fn update_neighbors(raw: WorldRef, pos: Pos) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return false;
    }
    world.update_neighbors(&pos, None);
    true
}

unsafe extern "C" fn update_comparator_output(raw: WorldRef, pos: Pos) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    let pos = block_pos(pos);
    let Some(state) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    world.update_neighbour_for_output_signal(&pos, state.to_block());
    true
}

unsafe extern "C" fn destroy(raw: WorldRef, pos: Pos, drop: bool) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return false;
    }
    let mut flags = BlockFlags::NOTIFY_ALL;
    if !drop {
        flags.insert(BlockFlags::SKIP_DROPS);
    }
    world.break_block_naturally(&pos, None, true, flags)
}

unsafe extern "C" fn break_block_as_entity(
    raw: WorldRef,
    source: abi::EntityRef,
    pos: Pos,
    expected: u32,
    drop: bool,
) -> i32 {
    use pumpkin_core::{
        plugin::api::events::entity::entity_change_block::EntityChangeBlockEvent,
        world::game_event::GameEventContext,
    };
    use pumpkin_data::game_event::GameEvent;

    // SAFETY: the world is borrowed for this synchronous call.
    let Some(borrowed) = (unsafe { world(raw) }) else {
        return -1;
    };
    // SAFETY: the entity is borrowed for this synchronous call.
    let Some(source) = (unsafe { entity(source) }) else {
        return -1;
    };
    let actor = source.get_entity();
    let world = actor.world.load_full();
    if !actor.is_alive() || !ptr::eq(borrowed, world.as_ref()) {
        return -1;
    }
    let Some(expected) = BlockStateId::from_runtime_id(expected) else {
        return -1;
    };
    let pos = block_pos(pos);
    let Some(state) = world.get_block_state_id_if_loaded(&pos) else {
        return -1;
    };
    if state != expected
        || BlockState::from_id(state).is_air()
        || !world.level_info.load().game_rules.mob_griefing
    {
        return 0;
    }
    let Some(server) = world.server.upgrade() else {
        return -1;
    };
    let event = server.plugin_manager.fire_blocking(
        &server,
        EntityChangeBlockEvent::new(actor.entity_id, pos, "minecraft:air".to_owned()),
    );
    if event.cancelled
        || world.get_block_state_id_if_loaded(&pos) != Some(expected)
        || !world.level_info.load().game_rules.mob_griefing
    {
        return 0;
    }
    let mut flags = BlockFlags::NOTIFY_ALL;
    if !drop {
        flags.insert(BlockFlags::SKIP_DROPS);
    }
    // Native destruction delegates protected cells to their transactional break hook;
    // a rejected hook must never fall through to ordinary removal.
    if !world.break_block_naturally(&pos, None, true, flags) {
        return 0;
    }
    world.emit_game_event_with_context(
        GameEvent::BlockDestroy.name(),
        pos.to_f64(),
        &GameEventContext {
            source_entity: Some(source),
        },
    );
    1
}

unsafe extern "C" fn face_sturdy(raw: WorldRef, pos: Pos, face: u8) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(face)) = (
        unsafe { world(raw) },
        BlockDirection::all().get(usize::from(face)).copied(),
    ) else {
        return false;
    };
    world
        .get_block_state_id_if_loaded(&block_pos(pos))
        .is_some_and(|id| BlockState::from_id(id).is_side_solid(face))
}

unsafe extern "C" fn selection_shape(
    raw: WorldRef,
    pos: Pos,
    out: *mut abi::CollisionBox,
    capacity: usize,
) -> i32 {
    // SAFETY: the caller lends the world and room for capacity boxes.
    unsafe { read_block_boxes(raw, pos, out, capacity, true) }
}

unsafe extern "C" fn collision_shape(
    raw: WorldRef,
    pos: Pos,
    out: *mut abi::CollisionBox,
    capacity: usize,
) -> i32 {
    // SAFETY: the caller lends the world and room for capacity boxes.
    unsafe { read_block_boxes(raw, pos, out, capacity, false) }
}

unsafe fn read_block_boxes(
    raw: WorldRef,
    pos: Pos,
    out: *mut abi::CollisionBox,
    capacity: usize,
    selection: bool,
) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let pos = block_pos(pos);
    let Some(id) = world.get_block_state_id_if_loaded(&pos) else {
        return -1;
    };
    let state = BlockState::from_id(id);
    let mut count = 0;
    let mut write = |shape: pumpkin_util::math::boundingbox::BoundingBox| {
        if count < capacity && !out.is_null() {
            let (min, max) = (shape.min, shape.max);
            // SAFETY: `out` has room for `capacity` boxes and `count` is below it.
            unsafe {
                out.add(count).write(abi::CollisionBox {
                    min: [min.x, min.y, min.z],
                    max: [max.x, max.y, max.z],
                });
            }
        }
        count += 1;
    };
    if selection {
        state
            .get_block_selection_shapes_at(&pos)
            .for_each(&mut write);
    } else {
        state
            .get_block_collision_shapes_at(&pos)
            .for_each(&mut write);
    }
    i32::try_from(count).unwrap_or(i32::MAX)
}

unsafe extern "C" fn support_face_shape(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    out: *mut abi::CollisionBox,
    capacity: usize,
) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(face)) = (
        unsafe { world(raw) },
        BlockDirection::all().get(usize::from(face)).copied(),
    ) else {
        return -1;
    };
    let pos = block_pos(pos);
    let Some(boxes) = world.support_face_shape_if_loaded(&pos, face) else {
        return -1;
    };
    if !out.is_null() {
        for (index, shape) in boxes.iter().take(capacity).enumerate() {
            // SAFETY: the caller supplies capacity writable boxes.
            unsafe {
                out.add(index).write(abi::CollisionBox {
                    min: [shape.min.x, shape.min.y, shape.min.z],
                    max: [shape.max.x, shape.max.y, shape.max.z],
                });
            }
        }
    }
    i32::try_from(boxes.len()).unwrap_or(i32::MAX)
}

unsafe extern "C" fn center_support(raw: WorldRef, pos: Pos, face: u8) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(face)) = (
        unsafe { world(raw) },
        BlockDirection::all().get(usize::from(face)).copied(),
    ) else {
        return -1;
    };
    let pos = block_pos(pos);
    world
        .center_support_if_loaded(&pos, face, false)
        .map_or(-1, i32::from)
}

unsafe extern "C" fn can_support_center(raw: WorldRef, pos: Pos, face: u8) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(face)) = (
        unsafe { world(raw) },
        BlockDirection::all().get(usize::from(face)).copied(),
    ) else {
        return -1;
    };
    let pos = block_pos(pos);
    world
        .center_support_if_loaded(&pos, face, true)
        .map_or(-1, i32::from)
}

extern "C" fn state_light_emission(state: u32) -> i32 {
    BlockStateId::from_runtime_id(state).map_or(-1, |id| i32::from(id.to_state().luminance))
}

#[test]
fn native_emission_distinguishes_states_of_the_same_block() {
    // SAFETY: the static selectors are readable for the whole call.
    let unlit = unsafe { state("minecraft:redstone_lamp[lit=false]".into()) };
    // SAFETY: the static selector is readable for the whole call.
    let lit = unsafe { state("minecraft:redstone_lamp[lit=true]".into()) };
    // SAFETY: the static selector is readable for the whole call.
    let stone = unsafe { state("minecraft:stone".into()) };
    assert_ne!(unlit, lit);
    assert_eq!(state_light_emission(unlit), 0);
    assert_eq!(state_light_emission(lit), 15);
    assert_eq!(state_light_emission(stone), 0);
    assert_eq!(state_light_emission(u32::MAX), -1);
}

/// Writes the selector `state` parses back: content properties in their stored order, vanilla
/// ones in the block's definition order.
unsafe extern "C" fn describe_state(state: u32, out: Sink) -> bool {
    let Some(id) = BlockStateId::from_runtime_id(state) else {
        return false;
    };
    let (name, properties): (&str, Vec<(&str, &str)>) = content::state(id.as_u32()).map_or_else(
        || {
            let block = Block::from_state_id(id);
            let properties = block.properties(id).map_or_else(Vec::new, |props| {
                props
                    .to_props()
                    .into_iter()
                    .map(|p| (p.key().to_str(), p.value_str()))
                    .collect()
            });
            (block.name, properties)
        },
        |entry| {
            let properties = entry.properties.iter();
            (entry.block.name, properties.collect())
        },
    );
    let mut selector = if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    };
    if !properties.is_empty() {
        let pairs: Vec<String> = properties.iter().map(|(k, v)| format!("{k}={v}")).collect();
        selector = format!("{selector}[{}]", pairs.join(","));
    }
    // SAFETY: the selector is live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(selector.as_bytes())) };
    true
}

unsafe extern "C" fn day_time(raw: WorldRef, out: *mut abi::DayTime) -> bool {
    // SAFETY: the world and `out` are live for this call.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    // Level.getOverworldClockTime: every dimension reads the overworld's live clock.
    let overworld = world
        .server
        .upgrade()
        .map(|server| server.get_world_from_dimension(&Dimension::OVERWORLD));
    let clock = overworld.as_deref().unwrap_or(world);
    let ticks = lock(&clock.level_time).time_of_day;
    *out = abi::DayTime {
        ticks,
        fixed_time: world.dimension.has_fixed_time,
    };
    true
}

unsafe extern "C" fn game_time(raw: WorldRef, out: *mut i64) -> bool {
    // SAFETY: the caller borrows the world and a writable output slot.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let overworld = world
        .server
        .upgrade()
        .map(|server| server.get_world_from_dimension(&Dimension::OVERWORLD));
    *out = overworld.as_deref().unwrap_or(world).get_world_age();
    true
}

unsafe extern "C" fn destroy_speed(raw: WorldRef, pos: Pos, out: *mut f32) -> bool {
    // SAFETY: the world and `out` are live for this call.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let Some(id) = world.get_block_state_id_if_loaded(&block_pos(pos)) else {
        return false;
    };
    *out = BlockState::from_id(id).hardness;
    true
}

unsafe extern "C" fn blast_resistance(raw: WorldRef, pos: Pos, out: *mut f32) -> bool {
    // SAFETY: the world and output are borrowed for this call.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let Some(id) = world.get_block_state_id_if_loaded(&block_pos(pos)) else {
        return false;
    };
    *out = Block::from_state_id(id).blast_resistance;
    true
}

unsafe extern "C" fn tnt_explosion(
    raw: WorldRef,
    center: abi::Vec3,
    power: f32,
    fire: bool,
) -> bool {
    use pumpkin_core::world::explosion::{Explosion, ExplosionInteraction};
    let [x, y, z] = center.0;
    // Keep synchronous explosions bounded; reject rather than silently
    // clamp a mod's configuration.
    if !power.is_finite()
        || power <= 0.0
        || power > 64.0
        || ![x, y, z].into_iter().all(f64::is_finite)
    {
        return false;
    }
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    if !world.is_loaded(&BlockPos::floored(x, y, z)) {
        return false;
    }
    let blast = Explosion::new(
        power,
        Vector3::new(x, y, z),
        world.get_block_interaction(ExplosionInteraction::Tnt),
    )
    .with_fire(fire);
    world.run_explosion(&blast);
    true
}

unsafe extern "C" fn mob_explosion_from(
    raw: WorldRef,
    source: abi::EntityRef,
    center: abi::Vec3,
    power: f32,
    fire: bool,
) -> bool {
    use pumpkin_core::world::explosion::{Explosion, ExplosionInteraction};
    let [x, y, z] = center.0;
    if !power.is_finite()
        || power <= 0.0
        || power > 64.0
        || ![x, y, z].into_iter().all(f64::is_finite)
    {
        return false;
    }
    // SAFETY: both handles are borrowed for the call.
    let (Some(world), Some(source)) = ((unsafe { world(raw) }).and_then(shared), unsafe {
        entity(source)
    }) else {
        return false;
    };
    if source.get_entity().is_removed()
        || !Arc::ptr_eq(&world, &source.get_entity().world.load())
        || !world.is_loaded(&BlockPos::floored(x, y, z))
    {
        return false;
    }
    let blast = Explosion::new(
        power,
        Vector3::new(x, y, z),
        world.get_block_interaction(ExplosionInteraction::Mob),
    )
    .with_source(source)
    .with_fire(fire);
    world.run_explosion(&blast);
    true
}

unsafe extern "C" fn fall_block(raw: WorldRef, pos: Pos, expected: u32) -> i32 {
    use pumpkin_core::entity::falling::FallingEntity;
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return -1;
    };
    let Some(expected) = BlockStateId::from_runtime_id(expected) else {
        return -1;
    };
    FallingEntity::fall_exact(&world, block_pos(pos), expected)
        .map_or(-1, |entity| entity.get_entity().entity_id)
}

unsafe extern "C" fn fall_block_upward(raw: WorldRef, pos: Pos, expected: u32) -> i32 {
    use pumpkin_core::entity::falling::FallingEntity;
    // SAFETY: the callback borrows the world for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return -1;
    };
    let Some(expected) = BlockStateId::from_runtime_id(expected) else {
        return -1;
    };
    FallingEntity::fall_exact_upward(&world, block_pos(pos), expected)
        .map_or(-1, |entity| entity.get_entity().entity_id)
}

unsafe extern "C" fn can_survive(raw: WorldRef, pos: Pos, state: u32) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let Some(id) = BlockStateId::from_runtime_id(state) else {
        return -1;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return -1;
    }
    i32::from(candidate_survives(
        &world.block_registry,
        Some(world),
        world,
        &pos,
        id,
    ))
}

/// Dispatch the proposed state, not the state currently occupying the target.
fn candidate_survives(
    registry: &pumpkin_core::block::registry::BlockRegistry,
    world: Option<&World>,
    accessor: &dyn pumpkin_world::world::BlockAccessor,
    pos: &BlockPos,
    id: BlockStateId,
) -> bool {
    registry.can_place_at(
        None,
        world,
        accessor,
        None,
        Block::from_state_id(id),
        BlockState::from_id(id),
        pos,
        None,
        None,
    )
}

unsafe extern "C" fn block_item(state: u32, out: Sink) -> bool {
    let Some(id) = BlockStateId::from_runtime_id(state) else {
        return false;
    };
    let block = Block::from_state_id(id);
    let name = Item::from_id(block.item_id)
        .filter(|_| block.item_id != 0)
        .map_or("air", |item| item.registry_key);
    let id = if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    };
    // SAFETY: the id is live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(id.as_bytes())) };
    true
}

unsafe extern "C" fn fluid_id(raw: WorldRef, pos: Pos, out: Sink) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(pos);
    let Some(state_id) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    if state_id == BlockStateId::AIR {
        // SAFETY: the id is live until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, 0, Str::new(b"minecraft:empty")) };
        return true;
    }
    // Pumpkin reports fluid families by their flowing member; vanilla's type is the source one
    // for source states, waterlogged blocks included.
    let (fluid, state) = Fluid::fluid_state_of(state_id);
    let id = if fluid.matches_type(&Fluid::WATER) {
        if state.is_source {
            "minecraft:water"
        } else {
            "minecraft:flowing_water"
        }
    } else if fluid.matches_type(&Fluid::LAVA) {
        if state.is_source {
            "minecraft:lava"
        } else {
            "minecraft:flowing_lava"
        }
    } else if let Some(family) = content::fluid_family(fluid.id) {
        if state.is_source {
            family.source.name
        } else {
            family.flowing.name
        }
    } else {
        "minecraft:empty"
    };
    // SAFETY: the id is live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(id.as_bytes())) };
    true
}

pub static ENTITIES: abi::EntitiesV1 = abi::EntitiesV1 {
    size: size_of::<abi::EntitiesV1>(),
    on_entity_inside,
    view: entity_view,
    type_id: entity_type_id,
    change: entity_change,
    id: crate::entities::id,
    with_entity: crate::entities::with_entity,
    flags: crate::entities::flags,
    move_by: crate::entities::move_by,
    set_position: crate::entities::set_position,
    body: crate::entities::body,
    reset_fall_distance: crate::entities::reset_fall_distance,
    add_effect: crate::entities::add_effect,
    step_height: crate::entities::step_height,
    set_step_height: crate::entities::set_step_height,
    entities_in: crate::entities::entities_in,
    has_indirect_passenger: crate::entities::has_indirect_passenger,
    data: crate::entities::data,
    set_data: crate::entities::set_data,
    may_build: crate::entities::may_build,
    spawn_carrier: crate::entities::spawn_carrier,
    discard: crate::entities::discard,
    start_riding: crate::entities::start_riding,
    stop_riding: crate::entities::stop_riding,
    vehicle: crate::entities::vehicle,
    entities_matching: crate::entities::entities_matching,
    as_player: crate::entities::as_player,
    with_player_context: crate::entities::with_player_context,
    hurt: crate::entities::hurt,
    has_scoreboard_tag: crate::entities::has_scoreboard_tag,
    players: crate::entities::players,
    age: crate::entities::age,
    hurt_by: crate::entities::hurt_by,
    remove_effect: crate::entities::remove_effect,
    attribute_value: crate::entities::attribute_value,
    ticks_frozen: crate::entities::ticks_frozen,
    set_ticks_frozen: crate::entities::set_ticks_frozen,
    spawn_projectile: crate::entities::spawn_projectile,
    projectile_owner: crate::entities::projectile_owner,
    can_freeze: crate::entities::can_freeze,
    shulker_bullet_target: crate::entities::shulker_bullet_target,
    player_inventory_item: crate::entities::player_inventory_item,
    player_inventory_stack: crate::entities::player_inventory_stack,
    player_fall_flying: crate::entities::player_fall_flying,
    set_player_fall_flying: crate::entities::set_player_fall_flying,
    player_flight_boost: crate::entities::player_flight_boost,
    player_selected_slot: crate::entities::player_selected_slot,
    can_move_by: crate::entities::can_move_by,
    player_item_cooldown: crate::entities::player_item_cooldown,
    player_damage_held_item: crate::entities::player_damage_held_item,
    player_reset_attack: crate::entities::player_reset_attack,
    is_attackable: crate::entities::is_attackable,
    broadcast_event: crate::entities::broadcast_event,
    remove_all_effects: crate::entities::remove_all_effects,
    set_custom_name: crate::entities::set_custom_name,
    player_fall_state: crate::entities::player_fall_state,
    game_events: crate::entities::game_events,
    on_item_destroyed: crate::entities::on_item_destroyed,
    mob_geometry: crate::mobs::mob_geometry,
    mob_spawn_clear: crate::mobs::mob_spawn_clear,
    eye_height: entity_eye_height,
    with_entity_uuid: crate::entities::with_entity_uuid,
    set_incoming_damage: crate::mob_ai::set_incoming_damage,
    collision_box_clear: crate::entities::collision_box_clear,
    set_pitch: crate::entities::set_pitch,
    air_supply: crate::entities::air_supply,
    set_air_supply: crate::entities::set_air_supply,
    navigation_state: crate::entities::navigation_state,
    is_projectile: crate::entities::is_projectile,
    on_damage_accepted: crate::mob_ai::on_damage_accepted,
    drop_damage_loot: crate::mob_ai::drop_damage_loot,
    previous_position: crate::entities::previous_position,
    on_damage_observed: crate::mob_ai::on_damage_observed,
    on_damage_rejected: crate::mob_ai::on_damage_rejected,
    perception_state: crate::entities::perception_state,
    water_contact: entity_water_contact,
    on_item_loss: crate::entities::on_item_loss,
    player_activity: crate::entities::player_activity,
    combat_random_int: crate::entities::combat_random_int,
    combat_random_float: crate::entities::combat_random_float,
    combat_random_gaussian: crate::entities::combat_random_gaussian,
    dominant_arm: crate::entities::dominant_arm,
    on_item_explosion_immunity: crate::entities::on_item_explosion_immunity,
    entity_horizontal_collision,
    entity_in_wall,
    teleport_with_passengers: crate::entities::teleport_with_passengers,
    compare_data_archive: crate::entities::compare_data_archive,
    discard_journaled: crate::entities::discard_journaled,
    is_arthropod: entity_is_arthropod,
    display_name: crate::entities::display_name,
    on_ground_spawn_position: crate::mobs::on_ground_spawn_position,
    clean_grounded_arrows: crate::entities::clean_grounded_arrows,
    on_hurt_cooldown: crate::mob_ai::on_hurt_cooldown,
    discard_villager: crate::entities::discard_villager,
    burning_raid_banner: crate::entities::burning_raid_banner,
    is_pickable: crate::entities::is_pickable,
    player_permission_level: crate::entities::player_permission_level,
    player_is_listed_operator: crate::entities::player_is_listed_operator,
    player_has_named_permission: crate::entities::player_has_named_permission,
    entity_vertical_collision,
    trace_motion,
    seat_occupant: crate::entities::seat_occupant,
    controlling_passenger: crate::entities::controlling_passenger,
    is_animal: crate::entities::is_animal,
    is_enemy: crate::entities::is_enemy,
    is_crouching: crate::entities::is_crouching,
    world_random_int: crate::entities::world_random_int,
    is_equine: crate::entities::is_equine,
    equine_control: crate::entities::equine_control,
    notify_arrow_hit: crate::entities::notify_arrow_hit,
    is_simulated_player: crate::entities::is_simulated_player,
    launch_from_vehicle: crate::entities::launch_from_vehicle,
    item_frame: crate::entities::item_frame,
    damage_blocking_item: crate::entities::damage_blocking_item,
    registry_id: entity_registry_id,
    opaque_data: crate::entities::opaque_data,
    set_opaque_data: crate::entities::set_opaque_data,
    set_mob_dimensions: crate::mobs::set_mob_dimensions,
    fluid_depths: entity_fluid_depths,
    previous_yaw: crate::entities::previous_yaw,
    projectile_owner_uuid: crate::entities::projectile_owner_uuid,
    set_mob_collision_disabled: crate::entities::set_mob_collision_disabled,
    reset_player_floating_ticks: crate::entities::reset_player_floating_ticks,
    player_has_item_prefix: crate::entities::player_has_item_prefix,
    fire_immune: crate::entities::fire_immune,
    set_player_look: crate::entities::set_player_look,
    try_start_player_glide: crate::entities::try_start_player_glide,
    incoming_hit_region: crate::mob_ai::incoming_hit_region,
    hurt_by_disabling_shield: crate::entities::hurt_by_disabling_shield,
};

unsafe extern "C" fn on_entity_inside(reg: Reg, callback: abi::EntityInside) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.entity_inside;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

/// # Safety
/// `raw` points at the `&dyn EntityBase` a callback passed, still live.
pub const unsafe fn entity<'a>(raw: abi::EntityRef) -> Option<&'a dyn EntityBase> {
    // SAFETY: the caller passes a pointer to a live `&dyn EntityBase`.
    match unsafe { raw.cast::<&dyn EntityBase>().as_ref() } {
        Some(entity) => Some(*entity),
        None => None,
    }
}

unsafe extern "C" fn trigger_bred_animals(
    raw: abi::EntityRef,
    parent: Str,
    partner: Str,
    child: Str,
) -> bool {
    use pumpkin_core::entity::player::advancement::trigger::AdvancementTrigger;
    // SAFETY: the entity and all strings are borrowed for the duration of this call.
    let (Some(player), parent, partner, child) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_player),
        unsafe { parent.str() },
        unsafe { partner.str() },
        unsafe { child.str() },
    ) else {
        return false;
    };
    if parent.is_empty() || partner.is_empty() {
        return false;
    }
    player.trigger_advancement(AdvancementTrigger::BredAnimal {
        parent_type: parent.to_owned(),
        partner_type: partner.to_owned(),
        child_type: (!child.is_empty()).then(|| child.to_owned()),
    });
    true
}

unsafe extern "C" fn trigger_bred_entities(
    player: abi::EntityRef,
    parent: abi::EntityRef,
    partner: abi::EntityRef,
    child: abi::EntityRef,
) -> bool {
    // SAFETY: all non-null handles are borrowed for the duration of the call.
    let (Some(player), Some(parent), Some(partner), child_entity) = (unsafe {
        (
            entity(player).and_then(EntityBase::get_player),
            entity(parent),
            entity(partner),
            entity(child),
        )
    }) else {
        return false;
    };
    if !child.is_null() && child_entity.is_none() {
        return false;
    }
    player.trigger_bred_animals(parent, partner, child_entity);
    true
}

unsafe extern "C" fn entity_view(raw: abi::EntityRef, out: *mut abi::EntityView) -> bool {
    // SAFETY: the entity is live for the callback.
    let (Some(base), false) = (unsafe { entity(raw) }, out.is_null()) else {
        return false;
    };
    let entity = base.get_entity();
    let mut kind = 0;
    if entity.entity_type == &EntityType::PLAYER {
        kind |= abi::ENTITY_PLAYER;
    }
    if base.get_living_entity().is_some() {
        kind |= abi::ENTITY_LIVING;
    }
    if base.get_item_entity().is_some() {
        kind |= abi::ENTITY_ITEM;
    }
    let (pos, motion) = (entity.pos.load(), entity.velocity.load());
    let view = abi::EntityView {
        kind,
        on_ground: entity.on_ground.load(Ordering::Relaxed),
        position: [pos.x, pos.y, pos.z],
        motion: [motion.x, motion.y, motion.z],
        yaw: entity.yaw.load(),
        pitch: entity.pitch.load(),
        head_yaw: entity.head_yaw.load(),
        body_yaw: entity.body_yaw.load(),
    };
    // SAFETY: out is a live, aligned EntityView owned by the caller.
    unsafe { out.write(view) };
    true
}

unsafe extern "C" fn entity_eye_height(raw: abi::EntityRef) -> f64 {
    // SAFETY: the entity is borrowed for the duration of the call.
    unsafe { entity(raw) }.map_or(f64::NAN, |base| base.get_entity().get_eye_height())
}

unsafe extern "C" fn entity_horizontal_collision(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for this synchronous call.
    unsafe { entity(raw) }.map_or(-1, |base| {
        i32::from(
            base.get_entity()
                .horizontal_collision
                .load(Ordering::Relaxed),
        )
    })
}

unsafe extern "C" fn entity_vertical_collision(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for this synchronous call.
    unsafe { entity(raw) }.map_or(-1, |base| {
        i32::from(base.get_entity().vertical_collision.load(Ordering::Relaxed))
    })
}

unsafe extern "C" fn entity_in_wall(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for this synchronous call.
    unsafe { entity(raw) }.map_or(-1, |base| i32::from(base.get_entity().is_in_wall()))
}

unsafe extern "C" fn trace_motion(
    raw: abi::EntityRef,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    pos: *mut Pos,
    face: *mut u8,
    id: *mut i32,
) -> i32 {
    use pumpkin_core::entity::projectile::{ProjectileHit, trace_projectile_ordered};
    use pumpkin_world::clip::ClipBlock;
    // SAFETY: entity and outputs are borrowed for this synchronous call.
    let (Some(source), Some(pos), Some(face), Some(id)) = (
        unsafe { entity(raw) },
        unsafe { pos.as_mut() },
        unsafe { face.as_mut() },
        unsafe { id.as_mut() },
    ) else {
        return -1;
    };
    let base = source.get_entity();
    let velocity = base.velocity.load();
    if base.is_removed()
        || !velocity.length_squared().is_finite()
        || velocity.length_squared() > 64. * 64.
    {
        return -1;
    }
    match trace_projectile_ordered(
        source,
        |candidate| {
            // SAFETY: the caller's filter is borrowed synchronously.
            unsafe { filter(context, (&raw const candidate).cast()) }
        },
        ClipBlock::Collider,
        0.3,
        false,
    ) {
        Some(ProjectileHit::Entity { entity, .. }) => {
            *id = entity.get_entity().entity_id;
            2
        }
        Some(ProjectileHit::Block {
            pos: hit,
            face: side,
            world_border: false,
            ..
        }) => {
            *pos = crate::native::pos(hit);
            *face = side as u8;
            1
        }
        _ => 0,
    }
}

unsafe extern "C" fn entity_fluid_depths(raw: abi::EntityRef, out: *mut [f64; 2]) -> bool {
    // SAFETY: the entity and output are borrowed for the synchronous call.
    let (Some(base), Some(out)) = (unsafe { entity(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let entity = base.get_entity();
    *out = [entity.water_height.load(), entity.lava_height.load()];
    true
}

unsafe extern "C" fn entity_water_contact(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for this synchronous call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return -1;
    };
    let entity = base.get_entity();
    i32::from(entity.is_in_water())
        | (i32::from(entity.is_under_water()) << 1)
        | (i32::from(
            entity
                .touching_lava
                .load(std::sync::atomic::Ordering::Relaxed),
        ) << 2)
}

unsafe extern "C" fn entity_type_id(raw: abi::EntityRef) -> Str {
    // SAFETY: the entity is live for the callback.
    let name =
        unsafe { entity(raw) }.map_or("", |base| base.get_entity().entity_type.resource_name);
    Str::new(name.as_bytes())
}

unsafe extern "C" fn entity_registry_id(raw: abi::EntityRef) -> Str {
    // SAFETY: the entity is borrowed for this call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return Str::EMPTY;
    };
    Str::new(carrier_registry_id(base).as_bytes())
}

pub fn carrier_registry_id(base: &dyn EntityBase) -> &'static str {
    use pumpkin_data::entity::EntityType;
    use std::sync::LazyLock;
    static VANILLA_IDS: LazyLock<Vec<String>> = LazyLock::new(|| {
        let slots = EntityType::ALL
            .iter()
            .map(|kind| usize::from(kind.id))
            .max()
            .unwrap_or(0)
            + 1;
        let mut ids = vec![String::new(); slots];
        for kind in EntityType::ALL {
            ids[usize::from(kind.id)] = format!("minecraft:{}", kind.resource_name);
        }
        ids
    });
    let kind = base.get_entity().entity_type;
    if kind.resource_name.contains(':') {
        kind.resource_name
    } else {
        VANILLA_IDS
            .get(usize::from(kind.id))
            .filter(|key| !key.is_empty())
            .map_or(kind.resource_name, String::as_str)
    }
}

unsafe extern "C" fn entity_is_arthropod(raw: abi::EntityRef) -> i32 {
    use pumpkin_data::tag::{self, Taggable};

    // SAFETY: the entity is borrowed for this synchronous call.
    unsafe { entity(raw) }.map_or(-1, |base| {
        i32::from(
            base.get_entity()
                .entity_type
                .has_tag(&tag::EntityType::MINECRAFT_ARTHROPOD),
        )
    })
}

unsafe extern "C" fn entity_change(raw: abi::EntityRef, change: *const abi::EntityChange) -> bool {
    // SAFETY: the entity is live for the callback and the change is borrowed for this call.
    let (Some(base), Some(change)) = (unsafe { entity(raw) }, unsafe { change.as_ref() }) else {
        return false;
    };
    let entity = base.get_entity();
    let _mutation = entity.checkpoint_mutation();
    if change.mask & abi::SET_MOTION != 0 {
        let [x, y, z] = change.motion;
        if !(x.is_finite() && y.is_finite() && z.is_finite()) {
            return false;
        }
        entity.velocity.store(Vector3::new(x, y, z));
        entity.velocity_dirty.store(true, Ordering::Relaxed);
        // hurtMarked: a player's own client gets the motion too; non-player mobs sync
        // velocity through the entity tracker's normal update interval like vanilla setDeltaMovement.
        if entity.entity_type == &EntityType::PLAYER {
            entity.mark_hurt();
        }
    }
    if change.mask & abi::SET_YAW != 0 {
        entity.yaw.store(change.yaw);
    }
    if change.mask & abi::SET_HEAD_YAW != 0 {
        entity.head_yaw.store(change.head_yaw);
    }
    if change.mask & abi::SET_BODY_YAW != 0 {
        entity.body_yaw.store(change.body_yaw);
    }
    if change.mask & abi::SET_ON_GROUND != 0 {
        entity.on_ground.store(change.on_ground, Ordering::Relaxed);
    }
    true
}

pub fn use_block_callback(block: &Block) -> Option<abi::UseBlockFn> {
    let runtime = RUNTIME.get()?;
    let owner = runtime.blocks.get(block.id.as_u16())?.owner();
    runtime.use_block.get(&owner).copied()
}

fn use_context(
    world: &World,
    position: BlockPos,
    hit: &BlockHitResult<'_>,
    player: &Player,
    main_hand: bool,
    with_item: bool,
) -> abi::UseBlock {
    abi::UseBlock {
        position: abi_pos(position),
        state: world.get_block_state_id(&position).as_u32(),
        face: hit.face.to_index(),
        hit: [hit.cursor_pos.x, hit.cursor_pos.y, hit.cursor_pos.z],
        sneaking: player.get_entity().is_sneaking(),
        creative: player.is_creative(),
        main_hand,
        with_item,
    }
}

fn redstone_callbacks(block: &Block) -> Option<(abi::RedstoneSignalFn, abi::RedstoneConnectsFn)> {
    RUNTIME.get().and_then(|runtime| {
        let owner = runtime.blocks.get(block.id.as_u16())?.owner();
        runtime.redstone.get(&owner).copied()
    })
}

/// Vanilla `getSignal` runs whatever `canConnectRedstone` says; that only decides wire shapes.
fn redstone_signal(args: &GetRedstonePowerArgs<'_>, direct: bool) -> u8 {
    let Some((signal, _)) = redstone_callbacks(args.block) else {
        return 0;
    };
    let world: &World = args.world;
    // SAFETY: the world outlives this synchronous callback.
    unsafe {
        signal(
            ptr::from_ref(world).cast(),
            abi_pos(*args.position),
            args.state.id.as_u32(),
            args.direction.to_index(),
            direct,
        )
    }
    .min(15)
}

pub unsafe extern "C" fn on_redstone(
    reg: Reg,
    signal: abi::RedstoneSignalFn,
    connects: abi::RedstoneConnectsFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.redstone;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some((signal, connects));
    code::OK
}

pub unsafe extern "C" fn on_player_will_destroy(
    reg: Reg,
    callback: abi::PlayerWillDestroyFn,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .player_will_destroy;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub unsafe extern "C" fn on_player_destroyed(reg: Reg, callback: abi::PlayerWillDestroyFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .player_destroyed;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub unsafe extern "C" fn on_use_block_content(reg: Reg, callback: abi::UseBlockFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.use_block;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

/// Native owner identity is independent of the item's namespace (one module
/// can own multiple namespaces). Keep the owner even when it has no callback.
pub fn melee_damage_owner(item: u16) -> Option<(usize, Option<abi::MeleeDamageFn>)> {
    let runtime = RUNTIME.get()?;
    let owner = runtime.item_owners.get(item)?;
    Some((owner, runtime.melee_damage.get(&owner).copied()))
}

pub unsafe extern "C" fn on_melee_damage(reg: Reg, callback: abi::MeleeDamageFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.melee_damage;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn use_item_callback(item: u16) -> Option<abi::UseItemFn> {
    let runtime = RUNTIME.get()?;
    runtime
        .use_item
        .get(&runtime.item_owners.get(item)?)
        .copied()
}

pub fn has_native_mob_ticks() -> bool {
    RUNTIME
        .get()
        .is_some_and(|runtime| !runtime.native_mob_ticks.is_empty())
}

pub fn native_mob_tick_callbacks(kind: u16) -> &'static [(usize, abi::NativeMobTickFn)] {
    RUNTIME
        .get()
        .and_then(|runtime| runtime.native_mob_ticks.get(&kind))
        .map_or(&[], Vec::as_slice)
}

pub fn pre_use_living_callbacks() -> impl Iterator<Item = (usize, abi::UseMobFn)> {
    RUNTIME.get().into_iter().flat_map(|runtime| {
        runtime
            .pre_use_living
            .iter()
            .map(|(&owner, &callback)| (owner, callback))
    })
}

pub unsafe extern "C" fn on_pre_use_living(reg: Reg, callback: abi::UseMobFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.pre_use_living;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn use_living_callback(item: u16) -> Option<abi::UseMobFn> {
    let runtime = RUNTIME.get()?;
    runtime
        .use_living
        .get(&runtime.item_owners.get(item)?)
        .copied()
}

pub unsafe extern "C" fn on_use_living(reg: Reg, callback: abi::UseMobFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.use_living;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub unsafe extern "C" fn on_player_placed(reg: Reg, callback: abi::PlayerPlacedFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.player_placed;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub static PLAYER_BLOCK_PLACEMENTS: abi::PlayerBlockPlacementsV1 = abi::PlayerBlockPlacementsV1 {
    size: size_of::<abi::PlayerBlockPlacementsV1>(),
    observe: observe_player_block_placements,
};

unsafe extern "C" fn observe_player_block_placements(
    reg: Reg,
    observer: abi::PlayerBlockPlacedObserver,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the mod borrows the live registrar for this call.
    let hooks = &mut unsafe { native::staging(reg) }.content_hooks;
    if hooks.player_block_placements.is_some() {
        return code::DUPLICATE_ID;
    }
    hooks.player_block_placements = Some(observer);
    code::OK
}

pub fn player_block_placement_committed(
    world: &Arc<World>,
    player: &Arc<Player>,
    hand: Hand,
    position: BlockPos,
    state: BlockStateId,
) {
    let Some(runtime) = RUNTIME.get() else { return };
    let entity: &dyn EntityBase = player.as_ref();
    for observer in runtime.player_block_placements.values() {
        // SAFETY: the borrowed world and player stay live through each synchronous callback.
        unsafe {
            observer(
                ptr::from_ref(world.as_ref()).cast(),
                ptr::from_ref(&entity).cast(),
                abi_pos(position),
                state.as_u32(),
                matches!(hand, Hand::Right),
            );
        }
    }
}

pub static PLAYER_BLOCK_MINING: abi::PlayerBlockMiningV1 = abi::PlayerBlockMiningV1 {
    size: size_of::<abi::PlayerBlockMiningV1>(),
    observe: observe_player_block_mining,
};

unsafe extern "C" fn observe_player_block_mining(
    reg: Reg,
    observer: abi::PlayerBlockMinedObserver,
) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the mod borrows the live registrar during this call.
    let hooks = &mut unsafe { native::staging(reg) }.content_hooks;
    if hooks.player_block_mining.is_some() {
        return code::DUPLICATE_ID;
    }
    hooks.player_block_mining = Some(observer);
    code::OK
}

pub fn player_block_mining_committed(
    world: &Arc<World>,
    player: &Arc<Player>,
    position: BlockPos,
    state: BlockStateId,
    tool: &ItemStack,
) {
    let Some(runtime) = RUNTIME.get() else { return };
    if runtime.player_block_mining.is_empty() {
        return;
    }
    let saved_tool = (!tool.is_empty())
        .then(|| tool.to_nbt())
        .flatten()
        .map(|nbt| pumpkin_nbt::Nbt::from(nbt).write_canonical());
    let entity: &dyn EntityBase = player.as_ref();
    for observer in runtime.player_block_mining.values() {
        // SAFETY: the actor, world and canonical tool image are borrowed synchronously.
        unsafe {
            observer(
                ptr::from_ref(world.as_ref()).cast(),
                ptr::from_ref(&entity).cast(),
                abi_pos(position),
                state.as_u32(),
                Str::new(saved_tool.as_deref().unwrap_or_default()),
            );
        }
    }
}

pub unsafe extern "C" fn on_block_item_placed(reg: Reg, callback: abi::BlockItemPlacedFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .block_item_placed;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn block_item_placed(
    world: &Arc<World>,
    player: &Arc<Player>,
    original: &ItemStack,
    stack: &mut ItemStack,
    hand: Hand,
    position: BlockPos,
    state: BlockStateId,
) {
    let Some(runtime) = RUNTIME.get() else { return };
    let Some(callback) = runtime
        .item_owners
        .get(original.item.id)
        .and_then(|owner| runtime.block_item_placed.get(&owner))
    else {
        return;
    };
    let original = original
        .to_nbt()
        .map(|nbt| pumpkin_nbt::Nbt::from(nbt).write_canonical());
    let entity: &dyn EntityBase = player.as_ref();
    // SAFETY: the borrowed stack, world, player and bytes are live for this synchronous callback.
    unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            ptr::from_ref(&entity).cast(),
            abi_pos(position),
            state.as_u32(),
            ptr::from_mut(stack).cast(),
            Str::new(original.as_deref().unwrap_or_default()),
            matches!(hand, Hand::Right),
        );
    }
}

pub unsafe extern "C" fn on_use_item(reg: Reg, callback: abi::UseItemFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.use_item;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

#[derive(Clone, Copy)]
pub enum ItemUseCallback {
    Legacy(abi::ItemUseFn),
    Stages(abi::ItemUseStagesFn),
    Control(abi::ItemUseControlFn),
}

pub fn item_use_callback(item: u16) -> Option<ItemUseCallback> {
    let runtime = RUNTIME.get()?;
    runtime
        .item_use
        .get(&runtime.item_owners.get(item)?)
        .copied()
}

pub unsafe extern "C" fn on_item_use(reg: Reg, callback: abi::ItemUseFn) -> i32 {
    // SAFETY: the registrar is live for this call.
    unsafe { register_item_use(reg, ItemUseCallback::Legacy(callback)) }
}

pub unsafe extern "C" fn on_item_use_stages(reg: Reg, callback: abi::ItemUseStagesFn) -> i32 {
    // SAFETY: the registrar is live for this call.
    unsafe { register_item_use(reg, ItemUseCallback::Stages(callback)) }
}

pub unsafe extern "C" fn on_item_use_control(reg: Reg, callback: abi::ItemUseControlFn) -> i32 {
    // SAFETY: the registrar is live for this call.
    unsafe { register_item_use(reg, ItemUseCallback::Control(callback)) }
}

unsafe fn register_item_use(reg: Reg, callback: ItemUseCallback) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for this call.
    let staging = unsafe { native::staging(reg) };
    let slot = &mut staging.content_hooks.item_use;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub static TIMED_USE_ANIMATION: abi::TimedUseAnimationV1 = abi::TimedUseAnimationV1 {
    size: size_of::<abi::TimedUseAnimationV1>(),
    register: register_timed_use_animation,
};

const fn client_use_pose(kind: u8) -> Option<ConsumeAnimation> {
    match kind {
        abi::TIMED_USE_EAT => Some(ConsumeAnimation::Eat),
        abi::TIMED_USE_BOW => Some(ConsumeAnimation::Bow),
        _ => None,
    }
}

pub unsafe extern "C" fn item_use_animation(reg: Reg, item: Str, ticks: u16) -> i32 {
    // SAFETY: this is the original borrowed registrar and item ID.
    unsafe { register_timed_use_animation(reg, item, ticks, abi::TIMED_USE_EAT) }
}

unsafe extern "C" fn register_timed_use_animation(
    reg: Reg,
    item: Str,
    ticks: u16,
    kind: u8,
) -> i32 {
    let Some(pose) = client_use_pose(kind) else {
        return code::INVALID_DEFINITION;
    };
    if RUNTIME.get().is_some() || ticks == 0 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar and item ID are borrowed for this call.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    let Some(definition) = staging
        .content_items
        .iter_mut()
        .find(|definition| definition.id == item)
    else {
        return code::INVALID_DEFINITION;
    };
    if definition.use_animation.is_some() {
        return code::DUPLICATE_ID;
    }
    definition.use_animation = Some((ticks, pose));
    code::OK
}

#[test]
fn timed_use_animation_poses_are_explicit_and_bounded() {
    assert_eq!(
        client_use_pose(abi::TIMED_USE_EAT),
        Some(ConsumeAnimation::Eat)
    );
    assert_eq!(
        client_use_pose(abi::TIMED_USE_BOW),
        Some(ConsumeAnimation::Bow)
    );
    assert!(client_use_pose(2).is_none());
    assert!(client_use_pose(u8::MAX).is_none());
}

/// For a content item, call its owner. For a vanilla item, call the opt-in interceptors.
pub fn use_on_block_callbacks(item: u16) -> impl Iterator<Item = abi::UseOnBlockFn> {
    let runtime = RUNTIME.get();
    let owner =
        runtime.and_then(|runtime| runtime.use_on_block.get(&runtime.item_owners.get(item)?));
    let vanilla = runtime
        .filter(|_| item < Item::VANILLA_COUNT)
        .into_iter()
        .flat_map(|runtime| runtime.vanilla_use_on_block.values());
    owner.into_iter().chain(vanilla).copied()
}

pub fn pre_use_on_block_callback(item: u16) -> Option<abi::UseOnBlockFn> {
    let runtime = RUNTIME.get()?;
    runtime
        .pre_use_on_block
        .get(&runtime.item_owners.get(item)?)
        .copied()
}

pub unsafe extern "C" fn on_pre_use_on_block(reg: Reg, callback: abi::UseOnBlockFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .pre_use_on_block;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub unsafe extern "C" fn on_use_on_block(reg: Reg, callback: abi::UseOnBlockFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.use_on_block;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub unsafe extern "C" fn on_vanilla_use_on_block(reg: Reg, callback: abi::UseOnBlockFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for the call.
    let slot = &mut unsafe { native::staging(reg) }
        .content_hooks
        .vanilla_use_on_block;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub unsafe extern "C" fn on_bonemeal(reg: Reg, callback: abi::BonemealFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration is live for this call.
    let slot = &mut unsafe { native::staging(reg) }.content_hooks.bonemeal;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn dispatch_bonemeal(
    world: &World,
    actor: Option<&dyn EntityBase>,
    pos: BlockPos,
    state: BlockStateId,
) -> bool {
    let Some(runtime) = RUNTIME.get() else {
        return false;
    };
    if runtime.bonemeal.is_empty() {
        return false;
    }
    if let Some(block) = runtime_block(state.to_block().id) {
        return runtime
            .bonemeal
            .get(&block.owner())
            .is_some_and(|&callback| {
                dispatch_bonemeal_callbacks(std::iter::once(callback), world, actor, pos, state)
            });
    }
    dispatch_bonemeal_callbacks(runtime.bonemeal.values().copied(), world, actor, pos, state)
}

fn dispatch_bonemeal_callbacks(
    mut callbacks: impl Iterator<Item = abi::BonemealFn>,
    world: &World,
    actor: Option<&dyn EntityBase>,
    pos: BlockPos,
    state: BlockStateId,
) -> bool {
    let _hand = actor
        .and_then(EntityBase::get_player)
        .map(crate::interaction::BorrowedHandGuard::item_on_block);
    let actor = actor
        .as_ref()
        .map_or(ptr::null(), |actor| ptr::from_ref(actor).cast());
    // SAFETY: world and optional actor are borrowed for the synchronous dispatch.
    callbacks.any(|callback| unsafe {
        callback(
            ptr::from_ref(world).cast(),
            actor,
            abi_pos(pos),
            state.as_u32(),
        )
    })
}

#[cfg(test)]
mod carrier_tests {
    use super::*;

    #[test]
    fn retained_dry_state_resolves_after_boot_consumes_staging_properties() -> io::Result<()> {
        let name = "testmod:source_container";
        let mut blocks = [test_registration(
            name,
            Block::STONE.default_state,
            3,
            false,
        )];
        let states = &mut blocks[0].1.states;
        states[2].retained_source = Some(RetainedSourceDefinition {
            dry: Arc::clone(&states[1].properties),
            source: "minecraft:water".into(),
        });
        let defs = block_definitions(&mut blocks, &mut BTreeMap::new())?;
        assert!(blocks[0].1.states[1].properties.is_empty());

        let dir = tempfile::tempdir()?;
        let mut registry = content::Registry::open(&dir.path().join("registry.dat"), &defs, &[])?;
        let installed = registry
            .block(name)
            .ok_or_else(|| io::Error::other("test block missing"))?
            .states;
        install_retained_sources(&mut registry, &blocks[0].1.states, installed)?;
        Ok(())
    }

    #[test]
    fn overlay_registration_wakes_after_idle_and_after_last_unload() {
        use std::sync::atomic::Ordering::{AcqRel, Acquire};

        let mut world = WorldState::default();
        let pos = BlockPos(Vector3::new(0, 64, 0));
        let state = Block::STONE.default_state.id;
        let _ = HAS_OVERLAY_WORK.swap(false, AcqRel);
        world.track_block(pos, state, false, false);
        assert!(!HAS_OVERLAY_WORK.load(Acquire));

        world.track_block(pos, state, true, false);
        assert!(HAS_OVERLAY_WORK.swap(false, AcqRel));
        assert_eq!(world.overlay_blocks.get(&pos), Some(&state));
        world.track_block(pos, state, true, false);
        assert!(!HAS_OVERLAY_WORK.load(Acquire));

        world.unload_block(pos, state);
        assert!(world.overlay_blocks.is_empty());
        assert!(world.overlays_dirty);
        world.track_block(pos, state, true, false);
        assert!(HAS_OVERLAY_WORK.swap(false, AcqRel));
    }

    #[allow(clippy::too_many_lines)]
    fn test_registration(
        id: &str,
        physical: &'static BlockState,
        state_count: usize,
        default_entity: bool,
    ) -> (usize, Registration) {
        let states = (0..state_count)
            .map(|i| {
                let mut props = BTreeMap::new();
                if state_count > 1 {
                    props.insert("variant".to_owned(), i.to_string());
                }
                RegisteredState {
                    map_color: None,
                    properties: Arc::new(props),
                    comparator_output: None,
                    luminance: None,
                    face_support: None,
                    connections: None,
                    predicates: None,
                    water_fill: None,
                    retained_source: None,
                    physical,
                    shape: Vec::new(),
                    outline_shape: None,
                    collision_callback: None,
                    landing: None,
                    collision_envelope: None,
                    visual: content_pack::StateAssets {
                        model: format!("{id}_{i}"),
                        rotating_model: String::new(),
                        overflow_body: String::new(),
                        x: 0,
                        y: 0,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        bounded: false,
                        logical_model: false,
                        uvlock: false,
                        straight_stair_display: false,
                        block_display_carrier: None,
                        scaffolding: None,
                        trapdoor: false,
                        wall: None,
                        pane: false,
                        multipart: false,
                        beacon_color: None,
                        glass_render: None,
                        player_collision: None,
                    },
                }
            })
            .collect();
        (
            0,
            Registration {
                id: id.to_owned(),
                name: id.to_owned(),
                entity: if default_entity {
                    id.to_owned()
                } else {
                    String::new()
                },
                default_entity,
                item_model: format!("{id}_item"),
                item_alias: None,
                potted_plant: false,
                stripped_to: None,
                item_components: None,
                dispense: None,
                item_tick: None,
                carried_item_tick: None,
                nested_wearer: NestedWearerHooks::default(),
                states,
                material: None,
                placement: None,
                native_placement: None,
                sign_wall: None,
                sign_text_colors: [None; 2],
                falling: false,
                falling_landing: None,
                stateless_falling: None,
                native_rail_pass: None,
                mining_experience: None,
                random_tick: None,
                active_entity_tick_end: None,
                scheduled_tick: None,
                comparator_output: None,
                tooltip: None,
                item_input: None,
                hopper_transfer: None,
                hopper_entity_output: None,
                item_insert_plan: None,
                item_extract_plan: None,
                item_snapshot_view: None,
                item_snapshot_capacity: None,
                item_output: None,
                item_output_candidates: None,
                item_output_view: None,
                item_stack_access: None,
                dispense_target: None,
                physics: None,
                sound_profile: None,
                landing_damage_multiplier: None,
                step: None,
                land: None,
                landing_bounce: None,
                allows_sneak_use: false,
                skip_tick_events: false,
                fire: None,
                copper_stage: None,
                copper_ids: None,
                model_tints: BTreeMap::new(),
            },
        )
    }

    #[test]
    fn carrier_pools_are_disjoint_and_never_reserve_replacements() -> io::Result<()> {
        let full: Vec<_> = full_cube_carriers().collect();
        let (non_cube, overflow_dry, overflow_wet) = non_cube_ordinary_carriers()?;
        let dry_leaves: Vec<_> = reserve_dry_leaves().collect();
        assert!(full.len() > 1300);
        assert!(non_cube.len() > 500);

        let mut reserved = HashSet::new();
        let mut replacements = HashSet::new();
        for (carrier, replacement) in full
            .into_iter()
            .chain(non_cube)
            .chain(dry_leaves)
            .chain([overflow_dry, overflow_wet])
        {
            assert_ne!(carrier, replacement);
            assert!(reserved.insert(carrier), "duplicate carrier {carrier:?}");
            replacements.insert(replacement);
        }
        assert!(
            replacements.iter().all(|rep| !reserved.contains(rep)),
            "a carrier replacement is itself reserved"
        );
        Ok(())
    }

    #[test]
    fn terrain_cubes_beat_earlier_multi_state_blocks_and_overflow_uses_logical_models()
    -> io::Result<()> {
        let mut blocks = Vec::new();
        // Alphabetically early mod with 200 multi-state blocks (2,000 looks -> exceeds stock pool).
        for i in 0..200 {
            blocks.push(test_registration(
                &format!("aaaa:machine_{i:03}"),
                Block::STONE.default_state,
                10,
                false,
            ));
        }
        // Alphabetically late terrain cube (like quark:limestone, even with default_entity=true).
        blocks.push(test_registration(
            "zzzz:limestone",
            Block::STONE.default_state,
            1,
            true,
        ));
        let mut saved = BTreeMap::new();
        let defs = block_definitions(&mut blocks, &mut saved)?;
        let limestone_idx = blocks
            .iter()
            .position(|(_, b)| b.id == "zzzz:limestone")
            .ok_or_else(|| io::Error::other("missing limestone"))?;
        let limestone = &blocks[limestone_idx].1.states[0];
        assert!(
            !limestone.visual.logical_model,
            "single-state terrain cube should receive a dedicated stock carrier"
        );
        assert!(!limestone.visual.bounded);
        assert!(limestone.visual.rotating_model.is_empty());

        let logical_count = blocks
            .iter()
            .flat_map(|(_, b)| b.states.iter())
            .filter(|s| s.visual.logical_model)
            .count();
        let bounded_count = blocks
            .iter()
            .flat_map(|(_, b)| b.states.iter())
            .filter(|s| s.visual.bounded)
            .count();
        assert!(logical_count > 0, "excess looks should use logical models");
        assert_eq!(
            bounded_count, 0,
            "static overflow must never spawn displays"
        );
        assert_eq!(defs.len(), blocks.len());
        Ok(())
    }

    #[test]
    fn saved_carriers_stay_stable_when_earlier_mods_are_added() -> io::Result<()> {
        // First boot: only mod `zzzz` installed.
        let mut first_blocks = vec![
            test_registration("zzzz:limestone", Block::STONE.default_state, 1, false),
            test_registration("zzzz:jasper", Block::STONE.default_state, 1, false),
        ];
        let mut saved = BTreeMap::new();
        let first_defs = block_definitions(&mut first_blocks, &mut saved)?;
        let first_carriers: HashMap<_, _> = first_defs
            .iter()
            .map(|d| (d.name.clone(), d.states[0].carrier))
            .collect();

        // Second boot: alphabetically earlier mod `aaaa` is added alongside `zzzz`.
        let mut second_blocks = vec![
            test_registration("aaaa:cave_stone", Block::STONE.default_state, 1, false),
            test_registration("aaaa:radrock", Block::STONE.default_state, 1, false),
            test_registration("zzzz:limestone", Block::STONE.default_state, 1, false),
            test_registration("zzzz:jasper", Block::STONE.default_state, 1, false),
        ];
        let second_defs = block_definitions(&mut second_blocks, &mut saved)?;
        for name in ["zzzz:limestone", "zzzz:jasper"] {
            let second = second_defs
                .iter()
                .find(|d| d.name == name)
                .ok_or_else(|| io::Error::other("missing block"))?
                .states[0]
                .carrier;
            assert_eq!(
                second, first_carriers[name],
                "carrier shifted for {name} after adding an earlier mod"
            );
        }
        Ok(())
    }

    #[test]
    fn stale_pending_block_entities_are_pruned_and_chunk_marked_dirty() {
        use pumpkin_world::chunk::io::Dirtiable;

        let chunk = pumpkin_world::chunk::ChunkData::empty(0, 0);
        chunk.mark_dirty(false);
        let vanilla_pos = BlockPos(Vector3::new(1, 64, 1));
        let stale_pos = BlockPos(Vector3::new(2, 64, 2));
        chunk
            .section
            .set_block_absolute_y(1, 64, 1, Block::CHEST.default_state.id);
        chunk
            .section
            .set_block_absolute_y(2, 64, 2, Block::STONE.default_state.id);

        let mut vanilla_nbt = NbtCompound::new();
        vanilla_nbt.put_string("id", "minecraft:chest".into());
        let mut stale_nbt = NbtCompound::new();
        stale_nbt.put_string("id", "quark:limestone".into());
        let mut pending = chunk
            .pending_block_entities
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        pending.insert(vanilla_pos, vanilla_nbt);
        pending.insert(stale_pos, stale_nbt);
        drop(pending);

        assert_eq!(super::prune_stale_pending_block_entities(&chunk), 1);
        assert!(
            chunk.is_dirty(),
            "pruning stale entries must mark chunk dirty"
        );
        let pending = chunk
            .pending_block_entities
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert!(pending.contains_key(&vanilla_pos));
        assert!(!pending.contains_key(&stale_pos));
        drop(pending);

        chunk.mark_dirty(false);
        assert_eq!(super::prune_stale_pending_block_entities(&chunk), 0);
        assert!(!chunk.is_dirty());
    }

    fn base_block_entity_nbt(id: &str, pos: BlockPos) -> NbtCompound {
        let mut nbt = NbtCompound::new();
        nbt.put_string("id", id.into());
        nbt.put_int("x", pos.0.x);
        nbt.put_int("y", pos.0.y);
        nbt.put_int("z", pos.0.z);
        nbt
    }

    fn install_lazy_entity_test_blocks()
    -> Result<(BlockStateId, BlockStateId, BlockStateId), Box<dyn std::error::Error>> {
        let mut blocks = vec![
            test_registration("testmod:lazy_stone", Block::STONE.default_state, 1, true),
            test_registration(
                "testmod:eager_machine",
                Block::STONE.default_state,
                1,
                false,
            ),
            test_registration(
                "testmod:entityless_stone",
                Block::STONE.default_state,
                1,
                false,
            ),
        ];
        blocks[1].1.entity = "testmod:eager_machine".into();

        let mut saved_carriers = BTreeMap::new();
        let defs = block_definitions(&mut blocks, &mut saved_carriers)?;
        assert!(defs[0].lazy_entity && !defs[1].lazy_entity && !defs[2].lazy_entity);

        let dir = tempfile::tempdir()?;
        content::Registry::open(&dir.path().join("registry.json"), &defs, &[])?.install()?;
        let state_of = |name: &str| -> Result<BlockStateId, io::Error> {
            content::block(name)
                .map(|b| b.default_state.id)
                .ok_or_else(|| io::Error::other(format!("missing {name}")))
        };
        Ok((
            state_of("testmod:lazy_stone")?,
            state_of("testmod:eager_machine")?,
            state_of("testmod:entityless_stone")?,
        ))
    }

    #[test]
    fn lazy_entity_with_custom_data_survives_save_reload_and_pruner()
    -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_world::chunk::{ChunkData, io::Dirtiable};

        let (lazy_state, eager_state, entityless_state) = install_lazy_entity_test_blocks()?;

        let chunk = ChunkData::empty(0, 0);
        let [
            pos_lazy_custom,
            pos_lazy_field,
            pos_lazy_empty,
            pos_eager_empty,
            pos_entityless_stale,
            pos_vanilla,
        ] = [1, 2, 3, 4, 5, 6].map(|x| BlockPos(Vector3::new(x, 64, 1)));
        for (pos, state) in [
            (pos_lazy_custom, lazy_state),
            (pos_lazy_field, lazy_state),
            (pos_lazy_empty, lazy_state),
            (pos_eager_empty, eager_state),
            (pos_entityless_stale, entityless_state),
            (pos_vanilla, Block::CHEST.default_state.id),
        ] {
            chunk
                .section
                .set_block_absolute_y(pos.0.x as usize, 64, 1, state);
        }

        let mut lazy_custom = base_block_entity_nbt("testmod:lazy_stone", pos_lazy_custom);
        let mut custom_ns = NbtCompound::new();
        custom_ns.put_int("energy", 99);
        let mut custom_root = NbtCompound::new();
        custom_root.put_compound("testmod", custom_ns);
        lazy_custom.put_compound("PumpkinCustomData", custom_root);

        let mut lazy_field = base_block_entity_nbt("testmod:lazy_stone", pos_lazy_field);
        lazy_field.put_int("charge", 42);

        let mut pending = chunk
            .pending_block_entities
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        pending.insert(pos_lazy_custom, lazy_custom);
        pending.insert(pos_lazy_field, lazy_field);
        pending.insert(
            pos_lazy_empty,
            base_block_entity_nbt("testmod:lazy_stone", pos_lazy_empty),
        );
        pending.insert(
            pos_eager_empty,
            base_block_entity_nbt("testmod:eager_machine", pos_eager_empty),
        );
        pending.insert(
            pos_entityless_stale,
            base_block_entity_nbt("testmod:entityless_stone", pos_entityless_stale),
        );
        pending.insert(
            pos_vanilla,
            base_block_entity_nbt("minecraft:chest", pos_vanilla),
        );
        drop(pending);

        let reloaded =
            ChunkData::internal_from_bytes(&chunk.internal_to_bytes(), Vector2::new(0, 0))?;
        reloaded.mark_dirty(false);
        assert_eq!(super::prune_stale_pending_block_entities(&reloaded), 2);
        assert!(reloaded.is_dirty());

        let pending = reloaded
            .pending_block_entities
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            pending
                .get(&pos_lazy_custom)
                .and_then(|c| c.get_compound("PumpkinCustomData"))
                .and_then(|c| c.get_compound("testmod"))
                .and_then(|c| c.get_int("energy")),
            Some(99)
        );
        assert_eq!(
            pending
                .get(&pos_lazy_field)
                .and_then(|c| c.get_int("charge")),
            Some(42)
        );
        assert!(pending.contains_key(&pos_eager_empty) && pending.contains_key(&pos_vanilla));
        assert!(
            !pending.contains_key(&pos_lazy_empty) && !pending.contains_key(&pos_entityless_stale)
        );
        drop(pending);

        let reloaded_again =
            ChunkData::internal_from_bytes(&reloaded.internal_to_bytes(), Vector2::new(0, 0))?;
        reloaded_again.mark_dirty(false);
        assert_eq!(
            super::prune_stale_pending_block_entities(&reloaded_again),
            0
        );
        assert!(!reloaded_again.is_dirty());
        Ok(())
    }

    #[test]
    fn observable_states_bitset_handles_sparse_and_empty_ranges() {
        let empty = ObservableStates::from_states([]);
        assert!(empty.is_empty());
        assert!(!empty.contains_id(0));
        assert!(!empty.contains_id(30_000));
        let set = ObservableStates::from_states([30_000, 30_063, 30_064, 31_200]);
        assert!(!set.is_empty());
        assert!(!set.contains_id(29_999));
        assert!(set.contains_id(30_000));
        assert!(!set.contains_id(30_001));
        assert!(set.contains_id(30_063));
        assert!(set.contains_id(30_064));
        assert!(set.contains_id(31_200));
        assert!(!set.contains_id(31_201));
    }

    #[test]
    fn lazy_default_entity_blocks_respect_skip_tick_events() {
        unsafe extern "C" fn noop_tick(
            _: abi::WorldRef,
            _: u64,
            _: *const abi::ContentEvent,
            _: usize,
        ) {
        }
        let ticks = BTreeMap::from([(0usize, noop_tick as abi::ContentTick)]);
        let mut skipped =
            test_registration("create:zinc_ore", Block::GOLD_ORE.default_state, 1, true).1;
        skipped.skip_tick_events = true;
        let skipped_rt = RuntimeBlock::from_registration(0, &mut skipped);
        let mut normal =
            test_registration("create:brass_casing", Block::STONE.default_state, 1, true).1;
        let normal_rt = RuntimeBlock::from_registration(0, &mut normal);

        // Passive lazy default-entity block with skip_tick_events must not be observed.
        assert!(!super::should_observe_state(
            true,
            true,
            false,
            Some(&skipped_rt),
            &ticks
        ));
        // Still observed if it has an overlay.
        assert!(super::should_observe_state(
            true,
            true,
            true,
            Some(&skipped_rt),
            &ticks
        ));
        // Lazy default-entity block without skip_tick_events is still observed when mod ticks.
        assert!(super::should_observe_state(
            true,
            true,
            false,
            Some(&normal_rt),
            &ticks
        ));
        // Non-lazy custom block entities are tracked via block-entity load, never chunk scan.
        assert!(!super::should_observe_state(
            true,
            false,
            true,
            Some(&normal_rt),
            &ticks
        ));
    }
}
