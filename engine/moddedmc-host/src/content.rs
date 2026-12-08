use std::{
    borrow::Cow,
    cell::Cell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, hash_map::Entry},
    ffi::c_void,
    io,
    path::Path,
    ptr,
    sync::{
        Arc, LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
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
use pumpkin_world::chunk::io::Dirtiable;
use pumpkin_world::{tick::TickPriority, world::BlockFlags};
use uuid::Uuid;

use crate::{
    MAX_STATE_BYTES, content_doors, content_pack, content_panes, content_walls, interaction,
    load_mods, lock, native,
};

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
};
pub static ITEMS: abi::ItemsV1 = abi::ItemsV1 {
    size: size_of::<abi::ItemsV1>(),
    add_item,
    item_durability,
    crafting_remainder,
    ranged_profile,
    item_gauge,
    item_wear_gauge,
};
pub static ITEM_DEFAULTS: abi::ItemDefaultsV1Removals = abi::ItemDefaultsV1Removals {
    base: abi::ItemDefaultsV1Block {
        base: abi::ItemDefaultsV1 {
            size: size_of::<abi::ItemDefaultsV1Removals>(),
            add_item: add_item_defaults,
        },
        set_block: set_block_item_defaults,
    },
    add_item_with_removals: add_item_defaults_with_removals,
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
};
pub static SPAWN_EGGS: abi::SpawnEggsV1 = abi::SpawnEggsV1 {
    size: size_of::<abi::SpawnEggsV1>(),
    bind: bind_spawn_egg,
    spawn: spawn_egg,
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
    has_neighbor_signal_batch,
    rotate_batch,
    write_entities_batch,
    content_entity_versions_batch,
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

#[test]
fn biome_section_replacement_preserves_other_sections_and_cell_order() {
    use pumpkin_world::chunk::ChunkSections;
    let sections = ChunkSections::new(3, -64);
    let ids = std::array::from_fn(|i| (i % 7 + 1) as u8);
    assert!(replace_section_biomes(&sections, -47, &ids));
    for (i, &id) in ids.iter().enumerate() {
        assert_eq!(
            sections.get_noise_biome(1, i % 4, i / 16, i / 4 % 4),
            Some(id)
        );
        assert_eq!(
            sections.get_noise_biome(0, i % 4, i / 16, i / 4 % 4),
            Some(0)
        );
        assert_eq!(
            sections.get_noise_biome(2, i % 4, i / 16, i / 4 % 4),
            Some(0)
        );
    }
    assert!(replace_section_biomes(&sections, -100, &[9; 64]));
    assert_eq!(sections.get_noise_biome(0, 3, 3, 3), Some(9));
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
    i32::from(
        world
            .level
            .world_gen
            .load()
            .has_structure_piece_at(pos, &wanted),
    )
}

#[test]
fn structure_piece_query_rejects_missing_world() {
    assert_eq!(
        // SAFETY: null is an invalid handle explicitly supported by the ABI.
        unsafe { has_structure_piece_at(ptr::null(), Pos::default()) },
        -1
    );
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
    i32::from(
        world
            .level
            .world_gen
            .load()
            .has_structure_piece_at(pos, &[key]),
    )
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
            match &**world.level.world_gen.load() {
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

#[test]
fn structure_bounds_query_filters_starts_and_caps_pieces() {
    use pumpkin_nbt::tag::NbtTag;
    let mut tags = NbtCompound::new();
    let mut start = abi::StructureBounds::default();
    let mut pieces = [abi::StructureBounds::default(); 1];
    assert_eq!(
        read_structure_bounds(&tags, "minecraft:igloo", 0, &mut start, &mut pieces),
        -1
    );
    let entries = ["minecraft:monument", "minecraft:igloo"]
        .into_iter()
        .map(|id| {
            let mut entry = NbtCompound::new();
            entry.put_string("id", id.to_owned());
            entry.put(
                "boxes",
                NbtTag::IntArray(vec![
                    -8, 0, -8, 20, 40, 20, 0, 1, 2, 3, 4, 5, 10, 11, 12, 13, 14, 15,
                ]),
            );
            NbtTag::Compound(entry)
        })
        .collect();
    tags.put_list(pumpkin_world::chunk::STRUCTURE_BOUNDS_TAG, entries);
    assert_eq!(
        read_structure_bounds(&tags, "minecraft:igloo", 0, &mut start, &mut pieces),
        2
    );
    assert_eq!(start.min.x, -8);
    assert_eq!(start.max.y, 40);
    assert_eq!(pieces[0].min.z, 2);
    assert_eq!(pieces[0].max.x, 3);
    assert_eq!(
        read_structure_bounds(&tags, "minecraft:igloo", 1, &mut start, &mut pieces),
        -3
    );
    assert_eq!(
        read_structure_bounds(
            &tags,
            "minecraft:village_plains",
            0,
            &mut start,
            &mut pieces
        ),
        -3
    );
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

#[cfg(test)]
mod landing_tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn loaded_landing_does_not_fetch_missing_chunks() -> Result<(), Box<dyn std::error::Error>>
    {
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{data::VanillaData, server::Server};

        let root =
            std::env::temp_dir().join(format!("mmc-loaded-landing-{}", uuid::Uuid::new_v4()));
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server.worlds.load().first().cloned().ok_or("No world")?;
        let pos = BlockPos::new(100_000, 0, 100_000);
        let chunk = pos.chunk_position();
        assert!(!world.level.loaded_chunks.contains_key(&chunk));
        assert_eq!(
            // SAFETY: the world remains alive for the call.
            unsafe {
                safe_landing_y_loaded(std::ptr::from_ref(world.as_ref()).cast(), 100_000, 100_000)
            },
            i32::MIN
        );
        assert!(!world.level.loaded_chunks.contains_key(&chunk));
        server.shutdown().await;
        drop(world);
        drop(server);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    fn column(blocks: &[&Block], surface: i32) -> Option<i32> {
        landing_column(0, blocks.len() as i32 - 1, surface, |y| {
            blocks.get(y as usize).map(|block| block.default_state.id)
        })
    }

    #[test]
    fn finds_highest_supported_standing_position() {
        assert_eq!(
            column(
                &[
                    &Block::STONE,
                    &Block::AIR,
                    &Block::AIR,
                    &Block::STONE,
                    &Block::AIR,
                    &Block::AIR
                ],
                3
            ),
            Some(4)
        );
        assert_eq!(column(&[&Block::AIR; 5], 0), None);
        assert_eq!(column(&[&Block::STONE, &Block::AIR], 0), None);
    }

    #[test]
    fn finds_nearest_safe_floor_with_upward_ties() {
        let floor = [
            &Block::STONE,
            &Block::AIR,
            &Block::AIR,
            &Block::STONE,
            &Block::AIR,
            &Block::AIR,
            &Block::STONE,
            &Block::AIR,
            &Block::AIR,
        ];
        let scan = |hint| {
            landing_nearest(0, 8, hint, |y| {
                floor.get(y as usize).map(|block| block.default_state.id)
            })
        };
        assert_eq!(scan(2), Some(1));
        assert_eq!(scan(3), Some(4));
        assert_eq!(
            landing_nearest(0, 7, 3, |y| {
                Some(
                    if y == 0 || y == 4 {
                        Block::STONE
                    } else {
                        Block::AIR
                    }
                    .default_state
                    .id,
                )
            }),
            Some(5)
        );
        assert_eq!(scan(i32::MAX), Some(7));
    }

    #[test]
    fn rejects_lava_and_fire() {
        assert_eq!(column(&[&Block::LAVA; 5], 4), None);
        assert_eq!(
            column(&[&Block::STONE, &Block::FIRE, &Block::AIR, &Block::AIR], 1),
            None
        );
        assert_eq!(
            column(&[&Block::MAGMA_BLOCK, &Block::AIR, &Block::AIR], 0),
            None
        );
    }

    #[test]
    fn rejects_fluid_surface_and_submerged_support() {
        assert_eq!(
            column(
                &[
                    &Block::STONE,
                    &Block::WATER,
                    &Block::WATER,
                    &Block::AIR,
                    &Block::AIR
                ],
                2
            ),
            None
        );
        assert_eq!(
            column(&[&Block::STONE, &Block::AIR, &Block::WATER, &Block::AIR], 2),
            None
        );
    }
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
    item_tick: Option<(f64, abi::GroundItemTickFn)>,
    states: Vec<RegisteredState>,
    material: Option<BlockMaterial>,
    falling: bool,
    falling_landing: Option<abi::FallingLandingFn>,
    mining_experience: Option<pumpkin_util::math::experience::Experience>,
    placement: Option<abi::ContentPlacement>,
    native_placement: Option<NativePlacement>,
    sign_wall: Option<String>,
    item_input: Option<abi::ItemInputFn>,
    hopper_transfer: Option<abi::HopperTransferFn>,
    hopper_entity_output: Option<abi::HopperEntityOutputFn>,
    item_insert_plan: Option<abi::ContainerInsertPlanFn>,
    item_extract_plan: Option<abi::ContainerExtractPlanFn>,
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
    use_animation: Option<u16>,
    max_damage: Option<u16>,
    components: Vec<(DataComponent, Box<dyn DataComponentImpl>)>,
    removed_components: Vec<DataComponent>,
    bucket_mob: Option<String>,
    bucket_data: Option<FishBucketData>,
    fluid_pair: Option<FluidIdentity>,
    egg_mob: Option<String>,
    arrow: Option<ArrowRegistration>,
    crafting_remainder: Option<String>,
    ranged: Option<pumpkin_core::item::items::ranged_profile::RangedProfile>,
    dispense: Option<DispenserAction>,
    item_tick: Option<(f64, abi::GroundItemTickFn)>,
    mining_overflow: Option<u8>,
    gauge: Option<content_pack::ItemGauge>,
}

struct ArrowRegistration {
    velocity_multiplier: f32,
    water_inertia: f64,
    after_hurt: abi::ArrowHurtFn,
    lifecycle: Option<(abi::ArrowTickFn, abi::ArrowImpactFn)>,
    post_hit: Option<abi::ArrowPostHitFn>,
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
    pub physical: &'static BlockState,
    pub(crate) shape: Vec<pumpkin_util::math::boundingbox::BoundingBox>,
    outline_shape: Option<Vec<pumpkin_util::math::boundingbox::BoundingBox>>,
    collision_callback: Option<abi::ContentCollisionShape>,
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
    let mut groups = HashMap::<Vec<(&str, &str)>, HashSet<_>>::new();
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
    if block.stairs {
        Some((&StairBlock, STAIR_GEOMETRY_PROPERTIES))
    } else if block.wall {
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

#[cfg_attr(test, derive(Default))]
struct RuntimeBlock {
    owner: usize,
    slab: Option<&'static Block>,
    stairs: bool,
    wall: bool,
    pane: bool,
    ladder: bool,
    scaffolding: bool,
    trapdoor: bool,
    registered_door: bool,
    falling: bool,
    falling_landing: Option<abi::FallingLandingFn>,
    weathering: bool,
    placement: Option<abi::ContentPlacement>,
    native_placement: Option<NativePlacement>,
    sign_wall: Option<String>,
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
    item_output: Option<(u32, abi::ItemOutputFn)>,
    item_output_candidates: Option<abi::ItemOutputCandidatesFn>,
    item_output_view: Option<(abi::ItemOutputPageFn, abi::ItemOutputLimitFn)>,
    item_stack_access: Option<(abi::ContentStackInsertFn, abi::ContentStackExtractFn)>,
    dispense_target: Option<abi::DispenseTargetFn>,
    landing_damage_multiplier: Option<f32>,
    step: Option<abi::BlockStepFn>,
    land: Option<abi::BlockLandFn>,
    landing_bounce: Option<[f64; 2]>,
    allows_sneak_use: bool,
}

impl RuntimeBlock {
    fn from_registration(owner: usize, block: &mut Registration) -> Self {
        Self {
            owner,
            slab: crate::content_slab::template(&block.states),
            stairs: crate::content_stairs::has_stair_shape(&block.states),
            ladder: crate::content_ladders::has_ladder_shape(&block.states),
            scaffolding: crate::content_scaffolding::has_scaffolding_shape(&block.states),
            trapdoor: crate::content_trapdoors::has_trapdoor_shape(&block.states),
            registered_door: content_doors::has_door_shape(&block.states),
            falling: block.falling,
            falling_landing: block.falling_landing,
            weathering: matches!(block.copper_stage, Some(0..=2)),
            wall: content_walls::has_wall_shape(&block.states),
            pane: content_panes::has_pane_shape(&block.states),
            placement: block.placement,
            native_placement: block.native_placement,
            sign_wall: block.sign_wall.take(),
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
            item_output: block.item_output,
            item_output_candidates: block.item_output_candidates,
            item_output_view: block.item_output_view,
            item_stack_access: block.item_stack_access,
            dispense_target: block.dispense_target,
            landing_damage_multiplier: block.landing_damage_multiplier,
            step: block.step,
            land: block.land,
            landing_bounce: block.landing_bounce,
            allows_sneak_use: block.allows_sneak_use,
        }
    }
}

#[derive(Clone, Copy)]
struct NativePlacement {
    upper: Option<abi::SelectUpperPlacementFn>,
    select: abi::SelectPlacementFn,
    replace: abi::CanReplaceFn,
    schedule_water: bool,
}

#[cfg_attr(test, derive(Default))]
struct Runtime {
    blocks: HashMap<u16, RuntimeBlock>,
    active_entity_tick_types: HashSet<String>,
    collision_callbacks: HashMap<u32, abi::ContentCollisionShape>,
    player_break_outputs: BTreeMap<usize, abi::PlayerBreakOutputFn>,
    protected_breaks: BTreeMap<usize, ProtectedBreakHook>,
    piston_block_entity_policies: Vec<abi::PistonBlockEntityPolicyFn>,
    piston_connection_policies: Vec<abi::PistonConnectionPolicyFn>,
    overlays: HashMap<u32, content_pack::OverlayModel>,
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
    player_placed: BTreeMap<usize, abi::PlayerPlacedFn>,
    block_item_placed: BTreeMap<usize, abi::BlockItemPlacedFn>,
    player_block_permission: BTreeMap<usize, abi::PlayerBlockPermissionFn>,
    melee_damage: BTreeMap<usize, abi::MeleeDamageFn>,
    use_block: BTreeMap<usize, abi::UseBlockFn>,
    conversion: BTreeMap<usize, ConversionHook>,
    player_will_destroy: BTreeMap<usize, abi::PlayerWillDestroyFn>,
    player_destroyed: BTreeMap<usize, abi::PlayerWillDestroyFn>,
    redstone: BTreeMap<usize, (abi::RedstoneSignalFn, abi::RedstoneConnectsFn)>,
    /// Owning mod of each content item, block items included.
    item_owners: HashMap<u16, usize>,
    dispenser_actions: HashMap<u16, DispenserAction>,
    item_ticks: HashMap<u16, crate::stacks::ItemTick>,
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
    pub player_placed: Option<abi::PlayerPlacedFn>,
    pub block_item_placed: Option<abi::BlockItemPlacedFn>,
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
    player_break_outputs: BTreeMap<usize, abi::PlayerBreakOutputFn>,
    protected_breaks: BTreeMap<usize, ProtectedBreakHook>,
    piston_block_entity_policies: Vec<abi::PistonBlockEntityPolicyFn>,
    piston_connection_policies: Vec<abi::PistonConnectionPolicyFn>,
    items: Vec<(usize, ItemRegistration)>,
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
    player_placed: BTreeMap<usize, abi::PlayerPlacedFn>,
    block_item_placed: BTreeMap<usize, abi::BlockItemPlacedFn>,
    player_block_permission: BTreeMap<usize, abi::PlayerBlockPermissionFn>,
    melee_damage: BTreeMap<usize, abi::MeleeDamageFn>,
    use_block: BTreeMap<usize, abi::UseBlockFn>,
    conversion: BTreeMap<usize, ConversionHook>,
    player_will_destroy: BTreeMap<usize, abi::PlayerWillDestroyFn>,
    player_destroyed: BTreeMap<usize, abi::PlayerWillDestroyFn>,
    redstone: BTreeMap<usize, (abi::RedstoneSignalFn, abi::RedstoneConnectsFn)>,
}
static PENDING: Mutex<Pending> = Mutex::new(Pending {
    blocks: Vec::new(),
    player_break_outputs: BTreeMap::new(),
    protected_breaks: BTreeMap::new(),
    piston_block_entity_policies: Vec::new(),
    piston_connection_policies: Vec::new(),
    items: Vec::new(),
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
    player_placed: BTreeMap::new(),
    block_item_placed: BTreeMap::new(),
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
    reg.content.iter().any(|entry| entry.id == id)
        || reg.content_items.iter().any(|entry| entry.id == id)
}

pub fn known_item(reg: &crate::Staging<'_>, id: &str) -> bool {
    if Item::from_registry_key(id).is_some_and(|item| item != &Item::AIR) || staged_item(reg, id) {
        return true;
    }
    let pending = lock(&PENDING);
    pending.blocks.iter().any(|(_, entry)| entry.id == id)
        || pending.items.iter().any(|(_, entry)| entry.id == id)
}
static WORLDS: LazyLock<Mutex<HashMap<Uuid, WorldState>>> = LazyLock::new(Mutex::default);
static NEXT_CONTENT_ENTITY_VERSION: AtomicU64 = AtomicU64::new(1);

const ENTITY_VERSION_WRITE_BIT: u64 = 1u64 << 63;

pub fn bump_content_entity_version(world_uuid: Uuid, pos: BlockPos, incarnation: u64) {
    let seq = NEXT_CONTENT_ENTITY_VERSION.fetch_add(1, Ordering::Relaxed);
    let version = ENTITY_VERSION_WRITE_BIT | (seq & !ENTITY_VERSION_WRITE_BIT);
    lock(&WORLDS)
        .entry(world_uuid)
        .or_default()
        .entity_versions
        .insert(pos, (incarnation, version));
}

#[derive(Default)]
struct WorldState {
    // External edits carry the incarnation that was committed; ordinary events
    // retain their existing ordering and have no incarnation guard.
    events: Vec<(usize, ContentEvent, Option<u64>)>,
    blocks: HashMap<Vector2<i32>, HashMap<ChunkBlockPos, BlockStateId>>,
    overlay_blocks: HashMap<BlockPos, BlockStateId>,
    displays: HashMap<BlockPos, Overlay>,
    static_offsets: Arc<HashMap<BlockPos, f32>>,
    rotation: HashMap<BlockPos, (u8, f32)>,
    animations: HashMap<BlockPos, String>,
    door_motions: HashMap<BlockPos, content_doors::Motion>,
    dirty_overlays: Vec<BlockPos>,
    overlays_resync: bool,
    active_rotators: Arc<[(BlockPos, u8, f32)]>,
    rotators_dirty: bool,
    entity_versions: HashMap<BlockPos, (u64, u64)>,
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
            self.dirty_overlays.push(pos);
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
            self.dirty_overlays.push(pos);
        }
        true
    }

    fn track_block(&mut self, pos: BlockPos, state: BlockStateId, has_overlay: bool) {
        self.blocks
            .entry(pos.chunk_position())
            .or_default()
            .insert(ChunkBlockPos::from_world(pos), state);
        if has_overlay {
            if self.overlay_blocks.insert(pos, state) != Some(state) {
                self.dirty_overlays.push(pos);
                if self.rotation.contains_key(&pos) {
                    self.rotators_dirty = true;
                }
            }
        } else if self.overlay_blocks.remove(&pos).is_some() {
            self.dirty_overlays.push(pos);
            if self.rotation.contains_key(&pos) {
                self.rotators_dirty = true;
            }
        }
    }

    fn remove_block(&mut self, pos: BlockPos) -> Option<BlockStateId> {
        let Entry::Occupied(mut chunk) = self.blocks.entry(pos.chunk_position()) else {
            return None;
        };
        let previous = chunk.get_mut().remove(&ChunkBlockPos::from_world(pos));
        if chunk.get().is_empty() {
            chunk.remove();
        }
        self.entity_versions.remove(&pos);
        if self.overlay_blocks.remove(&pos).is_some() {
            self.dirty_overlays.push(pos);
            if self.rotation.contains_key(&pos) {
                self.rotators_dirty = true;
            }
        }
        previous
    }

    fn unload_block(&mut self, pos: BlockPos, previous: BlockStateId) {
        self.entity_versions.remove(&pos);
        if self.overlay_blocks.remove(&pos).is_some() {
            self.dirty_overlays.push(pos);
        }
        self.clear_static_offset(pos);
        if self.rotation.remove(&pos).is_some() {
            self.rotators_dirty = true;
        }
        self.animations.remove(&pos);
        self.door_motions.remove(&pos);
        if let Some(owner) = owner(previous) {
            self.events.push((
                owner,
                event(pos, previous, BlockStateId::AIR, abi::UNLOADED),
                None,
            ));
        }
    }

    fn unload_chunk(&mut self, chunk: Vector2<i32>) {
        if let Some(blocks) = self.blocks.remove(&chunk) {
            for (pos, previous) in blocks {
                self.unload_block(pos.in_chunk(chunk), previous);
            }
        }
    }
}

#[test]
fn static_display_offset_rejects_stale_state_and_keeps_render_snapshot() {
    let mut state = WorldState::default();
    let pos = block_pos(Pos { x: 1, y: 2, z: 3 });
    let expected = BlockStateId::AIR.as_u32();
    assert!(!state.set_static_offset(pos, expected, 0.5));
    state.track_block(pos, BlockStateId::AIR, false);
    assert!(state.set_static_offset(pos, expected, 0.5));
    let frame = Arc::clone(&state.static_offsets);
    assert!(!state.set_static_offset(pos, u32::MAX, 0.1875));
    assert!(state.set_static_offset(pos, expected, 0.1875));
    assert_eq!(frame.get(&pos), Some(&0.5));
    assert_eq!(state.static_offsets.get(&pos), Some(&0.1875));
    assert!(state.set_static_offset(pos, expected, 0.0));
    assert!(!state.static_offsets.contains_key(&pos));
    state.remove_block(pos);
    assert!(!state.set_static_offset(pos, expected, 0.5));
}

struct Overlay {
    entity: Arc<ItemDisplayEntity>,
    body: Option<Arc<ItemDisplayEntity>>,
    phase: f32,
    state: BlockStateId,
    moving: bool,
    clip: String,
    static_offset: f32,
}

pub const fn block_pos(pos: Pos) -> BlockPos {
    BlockPos(Vector3::new(pos.x, pos.y, pos.z))
}

const fn abi_pos(pos: BlockPos) -> Pos {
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

fn selector(text: &str) -> Option<(&str, BTreeMap<String, String>)> {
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

fn block_id_exists(staging: &crate::Staging<'_>, id: &str) -> bool {
    let pending = lock(&PENDING);
    staging.blocks.iter().any(|b| b.id == id)
        || staging.registry.block(id).is_some()
        || staging.content.iter().any(|b| b.id == id)
        || staging.content_items.iter().any(|i| i.id == id)
        || pending.blocks.iter().any(|(_, b)| b.id == id)
        || pending.items.iter().any(|(_, i)| i.id == id)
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

#[test]
#[expect(clippy::panic, reason = "fixture assertions")]
fn fractional_shape_preserves_exact_bounds_and_empty_shapes() {
    let bounds = abi::CollisionBox {
        min: [1.5 / 16.0, -9.0 / 16.0, 4.5 / 16.0],
        max: [14.5 / 16.0, 1.0 / 16.0, 17.0 / 16.0],
    };
    let Some(shape) = fractional_shape(&[bounds]) else {
        panic!("valid fractional bounds rejected");
    };
    assert_eq!([shape[0].min.x, shape[0].min.y, shape[0].min.z], bounds.min);
    assert_eq!([shape[0].max.x, shape[0].max.y, shape[0].max.z], bounds.max);
    assert_eq!(fractional_shape(&[]).map(|boxes| boxes.len()), Some(0));
    assert!(
        fractional_shape(&[abi::CollisionBox {
            min: [f64::NAN, 0.0, 0.0],
            max: [1.0; 3],
        }])
        .is_none()
    );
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
            physical,
            shape,
            outline_shape: None,
            collision_callback: None,
            collision_envelope: None,
            visual: content_pack::StateAssets {
                model: model.into(),
                rotating_model: rotating.into(),
                overflow_body: String::new(),
                x: state.x,
                y: state.y,
                orientation: state.orientation,
                bounded: false,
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
        item_tick: None,
        states: registered,
        material: None,
        placement: def.on_place,
        native_placement: None,
        sign_wall: None,
        falling: false,
        falling_landing: None,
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
    let Some(block) = staging.content.iter_mut().find(|entry| entry.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|entry| entry.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|entry| entry.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|entry| entry.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|entry| entry.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|entry| entry.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|entry| entry.id == id) else {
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
    let Some(definition) = staging.content.iter_mut().find(|entry| entry.id == block) else {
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
        runtime_block(args.state.to_block().id).and_then(|entry| entry.hopper_entity_output),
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
    let Some(definition) = staging.content.iter_mut().find(|entry| entry.id == block) else {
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
    let (ids, staged) = unsafe { (&*ids, &mut native::staging(reg).content) };
    let mut names = [""; 8];
    let mut indices = [0; 8];
    for (index, id) in ids.iter().enumerate() {
        if id.len == 0 || id.len > 256 || id.ptr.is_null() {
            return code::INVALID_DEFINITION;
        }
        // SAFETY: the caller loans the name bytes for this call.
        let name = unsafe { id.str() };
        let Some(found) = staged.iter().position(|block| block.id == name) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == name) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == name) else {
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
};

unsafe extern "C" fn on_step(reg: Reg, id: Str, callback: abi::BlockStepFn) -> i32 {
    if RUNTIME.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and the ID are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
        return code::INVALID_DEFINITION;
    };
    if block.falling || block.falling_landing.is_some() {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    Some((crate::module(block.owner)?.id, block.falling_landing?))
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    })
}

#[test]
fn state_predicate_abi_validates_independent_values() -> Result<(), &'static str> {
    let predicates = decode_state_predicates(1, 15, 15, 13).ok_or("valid predicates rejected")?;
    assert_eq!(
        predicates.piston,
        Some(pumpkin_data::block_state::PistonBehavior::Destroy)
    );
    assert_eq!(predicates.opacity, Some(15));
    assert_eq!(predicates.solid, Some(true));
    assert_eq!(predicates.conductor, Some(false));
    assert_eq!(predicates.solid_render, Some(true));
    assert_eq!(predicates.can_occlude, Some(true));
    assert!(decode_state_predicates(5, 15, 0, 0).is_none());
    assert!(decode_state_predicates(255, 16, 0, 0).is_none());
    assert!(decode_state_predicates(255, 255, 16, 0).is_none());
    assert!(decode_state_predicates(255, 255, 0, 1).is_none());
    Ok(())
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|b| b.id == name) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    let Some(wall_block) = staging.content.iter().find(|block| block.id == wall) else {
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
    let Some(sign_block) = staging.content.iter_mut().find(|block| block.id == sign) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    if runtime_block(block.id).is_none_or(|block| block.scheduled_tick.is_none()) {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    if block.item_components.is_some() || block.item_tick.is_some() {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == source) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
        return code::INVALID_DEFINITION;
    };
    block.allows_sneak_use = true;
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
    if staging.content.iter().any(|b| b.id == id)
        || staging.content_items.iter().any(|i| i.id == id)
        || staging.registry.block(id).is_some()
        || pending.blocks.iter().any(|(_, b)| b.id == id)
        || pending.items.iter().any(|(_, i)| i.id == id)
    {
        return code::DUPLICATE_ID;
    }
    drop(pending);
    staging.content_items.push(ItemRegistration {
        id: id.into(),
        name: name.into(),
        carrier,
        model: model.into(),
        use_animation: None,
        max_damage: None,
        components: Vec::new(),
        removed_components: Vec::new(),
        bucket_mob: None,
        bucket_data: None,
        fluid_pair: None,
        egg_mob: None,
        arrow: None,
        crafting_remainder: None,
        ranged: None,
        dispense: None,
        item_tick: None,
        mining_overflow: None,
        gauge: None,
    });
    code::OK
}

pub static MINING_OVERFLOW: abi::MiningOverflowV1 = abi::MiningOverflowV1 {
    size: size_of::<abi::MiningOverflowV1>(),
    register: register_mining_overflow,
};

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
    let Some(definition) = staging
        .content_items
        .iter_mut()
        .find(|definition| definition.id == item)
    else {
        return code::INVALID_DEFINITION;
    };
    if definition.dispense.is_some() {
        return code::DUPLICATE_ID;
    }
    definition.dispense = Some(action);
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
    let Some(definition) = staging.content_items.iter_mut().find(|i| i.id == item) else {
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
    if entry.gauge.is_some() {
        return code::DUPLICATE_ID;
    }
    entry.gauge = Some(gauge);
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
    unsafe { bind_fish_bucket_with_carrier(reg, item, mob, &Item::COD_BUCKET) }
}

unsafe extern "C" fn bind_lava_fish_bucket(reg: Reg, item: Str, mob: Str) -> i32 {
    // SAFETY: the registration and identifiers are borrowed by the host.
    unsafe { bind_fish_bucket_with_carrier(reg, item, mob, &Item::LAVA_BUCKET) }
}

unsafe extern "C" fn preserve_fish_bucket_data(
    reg: Reg,
    item: Str,
    key: Str,
    restore: unsafe extern "C" fn(abi::EntityRef, Str),
) -> i32 {
    // SAFETY: the host owns staging and borrows both identifiers for the call.
    let (staging, item, key) = unsafe { (native::staging(reg), item.str(), key.str()) };
    let Some((namespace, path)) = key.split_once(':') else {
        return code::INVALID_DEFINITION;
    };
    if namespace.is_empty()
        || path.is_empty()
        || key.len() > 128
        || !namespace.chars().all(crate::ns_char)
        || !path.chars().all(|c| crate::ns_char(c) || c == '/')
    {
        return code::INVALID_DEFINITION;
    }
    let Some(entry) = staging.content_items.iter_mut().find(|entry| {
        entry.id == item
            && entry
                .bucket_mob
                .as_deref()
                .and_then(|mob| mob.split_once(':'))
                .is_some_and(|(mob_namespace, _)| mob_namespace == namespace)
    }) else {
        return code::INVALID_DEFINITION;
    };
    if entry.bucket_data.is_some() {
        return code::DUPLICATE_ID;
    }
    entry.bucket_data = Some(FishBucketData {
        key: key.to_owned(),
        restore,
    });
    code::OK
}

unsafe fn bind_fish_bucket_with_carrier(reg: Reg, item: Str, mob: Str, carrier: &Item) -> i32 {
    // SAFETY: the host owns staging and the identifiers are borrowed for this call.
    let (staging, item, mob) = unsafe { (native::staging(reg), item.str(), mob.str()) };
    if !crate::mobs::staged_fish(&staging.mobs, mob) {
        return code::INVALID_DEFINITION;
    }
    if staging
        .content_items
        .iter()
        .any(|entry| entry.bucket_mob.as_deref() == Some(mob))
    {
        return code::DUPLICATE_ID;
    }
    let Some(entry) = staging
        .content_items
        .iter_mut()
        .find(|entry| entry.id == item && entry.carrier == carrier)
    else {
        return code::INVALID_DEFINITION;
    };
    if entry.bucket_mob.is_some() {
        return code::DUPLICATE_ID;
    }
    entry.bucket_mob = Some(mob.to_owned());
    code::OK
}

#[derive(Debug)]
struct NativeFluid {
    block: String,
    still_texture: String,
    flow_texture: String,
    properties: abi::NativeFluidProperties,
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
        .position(|item| item.id == pair.bucket)
        .ok_or(code::INVALID_DEFINITION)
}

pub unsafe extern "C" fn register_native_fluid(
    reg: Reg,
    def: *const abi::NativeFluidDefinition,
) -> i32 {
    // SAFETY: the registrar and complete definition are borrowed for the call.
    let (staging, Some(def)) = (unsafe { (native::staging(reg), def.as_ref()) }) else {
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
    let Some(mut pair) = FluidIdentity::new(source, flowing, bucket) else {
        return code::INVALID_DEFINITION;
    };
    let properties = def.properties;
    if !crate::valid_id(block)
        || !content_pack::valid_model(block)
        || block.split_once(':').map(|(namespace, _)| namespace)
            != bucket.split_once(':').map(|(namespace, _)| namespace)
        || ![still, flow]
            .into_iter()
            .all(|texture| !texture.is_empty() && content_pack::valid_model(texture))
        || !properties.blast_resistance.is_finite()
        || properties.blast_resistance < 0.0
        || properties.tint_rgb > 0xffffff
        || properties.tick_delay == 0
        || !(1..=8).contains(&properties.level_decrease)
        || properties.slope_find_distance > content::MAX_REGISTERED_SLOPE_DISTANCE
    {
        return code::INVALID_DEFINITION;
    }
    let index = match fluid_pair_item(staging, &pair) {
        Ok(index) => index,
        Err(code) => return code,
    };
    let item = &staging.content_items[index];
    if item.bucket_mob.is_some() || item.max_damage.is_some() {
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

unsafe fn stage_liquid_block(reg: Reg, block: &str, properties: abi::NativeFluidProperties) -> i32 {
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
        blast_resistance: properties.blast_resistance,
        tool_required: false,
        sound_type: template.sound_type,
    });
    block.model_tints.insert(
        0,
        content_pack::ModelTint {
            kind: 0,
            rgb: properties.tint_rgb,
            item_rgb: properties.tint_rgb,
            position_noise: None,
        },
    );
    for state in &mut block.states {
        state.visual.glass_render = Some(content_pack::GlassRender::Fluid);
        state.outline_shape = Some(Vec::new());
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

fn fluid_identity_by(id: &str, by_bucket: bool) -> Option<&'static FluidIdentity> {
    FLUID_IDENTITIES
        .get()?
        .iter()
        .find(|pair| pair.matches(id, by_bucket))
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

#[test]
#[expect(clippy::panic, reason = "fixture assertions")]
fn fluid_identity_rejects_alias_collisions_and_matches_both_variants() {
    let Some(pair) = FluidIdentity::new("test:oil", "test:flowing_oil", "test:oil_bucket") else {
        panic!("valid fluid pair");
    };
    assert!(pair.matches("test:oil", false));
    assert!(pair.matches("test:flowing_oil", false));
    assert!(pair.matches("test:oil_bucket", true));
    assert!(!pair.matches("test:oil_bucket", false));
    assert!(FluidIdentity::new("test:oil", "test:oil", "test:oil_bucket").is_none());
    assert!(FluidIdentity::new("other:oil", "test:flowing_oil", "test:oil_bucket").is_none());
    let Some(other) = FluidIdentity::new("test:flowing_oil", "test:other", "test:other_bucket")
    else {
        panic!("valid overlapping fluid pair");
    };
    assert!(pair.conflicts(&other));
}

#[derive(Default)]
struct FishBucketRegistry {
    by_mob: HashMap<String, &'static Item>,
    by_item: HashMap<u16, (String, bool)>,
    data: HashMap<u16, FishBucketData>,
}

struct FishBucketData {
    key: String,
    restore: unsafe extern "C" fn(abi::EntityRef, Str),
}

impl CustomFishBuckets for FishBucketRegistry {
    fn bucket_for(&self, mob: &dyn EntityBase) -> Option<&'static Item> {
        self.by_mob.get(crate::mobs::registered_kind(mob)?).copied()
    }

    fn contains(&self, item: &Item) -> bool {
        self.by_item.contains_key(&item.id)
    }

    fn is_lava(&self, item: &Item) -> bool {
        self.by_item.get(&item.id).is_some_and(|(_, lava)| *lava)
    }

    fn save_state(&self, mob: &dyn EntityBase, item: &Item) -> Option<NbtCompound> {
        let data = self.data.get(&item.id)?;
        lock(&mob.get_entity().custom_data)
            .get_compound(&data.key)
            .cloned()
    }

    fn restore_state(&self, mob: &dyn EntityBase, item: &Item, state: &NbtCompound) {
        let Some(data) = self.data.get(&item.id) else {
            return;
        };
        if Nbt::from(state.clone()).write_canonical().len() <= abi::MAX_ENTITY_DATA_BYTES {
            lock(&mob.get_entity().custom_data).put_compound(&data.key, state.clone());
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
        crate::mobs::create(&self.by_item.get(&item.id)?.0, world, position)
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

fn install_fish_buckets(
    bindings: Vec<(String, String, bool, Option<FishBucketData>)>,
) -> io::Result<()> {
    if bindings.is_empty() {
        return Ok(());
    }
    let mut buckets = FishBucketRegistry::default();
    for (item, mob, lava, data) in bindings {
        let item = Item::from_registry_key(&item)
            .ok_or_else(|| io::Error::other("fish bucket missing after registration"))?;
        buckets.by_mob.insert(mob.clone(), item);
        buckets.by_item.insert(item.id, (mob, lava));
        if let Some(data) = data {
            buckets.data.insert(item.id, data);
        }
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
    let Some(block) = staging.content.iter_mut().find(|block| block.id == id) else {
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

fn read_item_default_patch(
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
    if let Some(callback) = hooks.protected_break {
        pending.protected_breaks.insert(owner, callback);
    }
    pending
        .blocks
        .extend(definitions.into_iter().map(|def| (owner, def)));
    pending
        .items
        .extend(items.into_iter().map(|item| (owner, item)));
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
    if let Some(callback) = hooks.player_placed {
        pending.player_placed.insert(owner, callback);
    }
    if let Some(callback) = hooks.block_item_placed {
        pending.block_item_placed.insert(owner, callback);
    }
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
                    client_components: item.use_animation.map_or_else(Vec::new, |ticks| {
                        vec![(
                            DataComponent::Consumable,
                            Box::new(ConsumableImpl::new(
                                f32::from(ticks) / 20.0,
                                ConsumeAnimation::Eat,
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

fn reserve_dry_leaves() -> impl Iterator<Item = (BlockStateId, BlockStateId)> {
    tag::Block::MINECRAFT_LEAVES
        .0
        .iter()
        .filter_map(|name| Block::from_name(name))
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
    // Keep each note and instrument and each hive's facing and visible honey.
    let notes = reserve_variants(&Block::NOTE_BLOCK, "powered", &["true"], "false");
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
    notes
        .chain(targets)
        .chain(hives)
        .chain(triggered)
        .chain(records)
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
#[expect(
    clippy::too_many_lines,
    reason = "allocate stock carriers alongside physical states"
)]
fn block_definitions(blocks: &mut [(usize, Registration)]) -> io::Result<Vec<BlockDefinition>> {
    // Tripwire's attached flag and connections determine its stock model and shape.
    let tripwire = Block::TRIPWIRE.states.iter().filter_map(|state| {
        use pumpkin_data::block_properties::TripwireProperties;
        let mut properties = TripwireProperties::from_state_id(state.id);
        if !properties.disarmed && !properties.powered {
            return None;
        }
        properties.disarmed = false;
        properties.powered = false;
        Some((state.id, properties.to_state_id(&Block::TRIPWIRE)))
    });
    // Inactive and cooling sculk sensors render by phase, with no signal to convey.
    let sculk = Block::SCULK_SENSOR.states.iter().filter_map(|state| {
        use pumpkin_data::block_properties::{SculkSensorPhase, SculkSensorProperties};
        let mut properties = SculkSensorProperties::from_state_id(state.id);
        if properties.sculk_sensor_phase == SculkSensorPhase::Active || properties.power == 0 {
            return None;
        }
        properties.power = 0;
        Some((state.id, properties.to_state_id(&Block::SCULK_SENSOR)))
    });
    // A daylight detector renders the same model at every signal strength.
    let daylight = Block::DAYLIGHT_DETECTOR.states.iter().filter_map(|state| {
        use pumpkin_data::block_properties::DaylightDetectorProperties;
        let mut properties = DaylightDetectorProperties::from_state_id(state.id);
        if properties.power == 0 {
            return None;
        }
        properties.power = 0;
        Some((state.id, properties.to_state_id(&Block::DAYLIGHT_DETECTOR)))
    });
    let mut carriers: Vec<_> = full_cube_carriers().collect();
    // Once the pool runs out, the remaining looks share this carrier and draw their model with a
    // static display entity, as half slabs without a slab carrier do.
    let overflow = carriers
        .pop()
        .ok_or_else(|| io::Error::other("no stock block carriers"))?;
    // Only the initial pool consists of full cubes. Reserve glass identities from
    // its tail so adding glass does not shift the existing ordinary carrier order.
    let (glass_count, glass_slots) = glass_carrier_slots(blocks);
    let split = carriers.len().checked_sub(glass_count).ok_or_else(|| {
        io::Error::other(format!(
            "custom glass requires {glass_count} carrier slots, {} available",
            carriers.len()
        ))
    })?;
    let glass_carriers = carriers.split_off(split);
    let mut carriers = carriers
        .into_iter()
        .chain(tripwire)
        .chain(sculk)
        .chain(daylight);
    let mut overflowed = 0usize;
    let mut dry_leaves = reserve_dry_leaves();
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
    let mut assigned = HashMap::new();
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
    // Reserve unique wire identities for connected textures before assigning fallback models.
    // Biome and fixed block tints also need a real block model.
    // Give single-state shapes and terrain priority so state families cannot use
    // the whole carrier pool before plants and naturally generated cubes register.
    // The roof cubes can supply their carrier to a double slab with the same model.
    order.sort_by_cached_key(|&index| {
        let block = &blocks[index].1;
        let explicit_outline = block
            .states
            .iter()
            .any(|state| state.outline_shape.is_some());
        let model_priority = match block.states.as_slice() {
            [_] if explicit_outline => 0,
            [state]
                if block.entity.is_empty()
                    && state.physical.is_solid_render()
                    && state.shape.is_empty()
                    && state.visual.rotating_model.is_empty() =>
            {
                1
            }
            _ if explicit_outline => 2,
            _ => 3,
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
            model_priority,
            block.copper_stage.is_some(),
            block.copper_stage.is_some() && block.states.len() > 1,
        )
    });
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
        let mut states = Vec::with_capacity(block.states.len());
        for (state_index, state) in block.states.iter_mut().enumerate() {
            let shape_key = state.outline_shape.as_ref().map(|outline| {
                let bits = |boxes: &[pumpkin_util::math::boundingbox::BoundingBox]| -> Vec<_> {
                    boxes
                        .iter()
                        .map(|b| {
                            [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f64::to_bits)
                        })
                        .collect()
                };
                (bits(&state.shape), bits(outline))
            });
            let visual = &mut state.visual;
            if has_gate_properties(state.physical.id.to_block()) {
                visual.uvlock = true;
            }
            // A display-only state draws the empty model, a state with neither draws a note block.
            let look = (
                visual.model.clone(),
                connected.contains(&index).then(|| block.id.clone()),
                visual.rotating_model.is_empty(),
                visual.x.rem_euclid(360),
                visual.y.rem_euclid(360),
                visual.beacon_color,
                block.model_tints.clone(),
                block.sound_profile.as_ref().map(|_| block.id.clone()),
                shape_key,
            );
            let (carrier, replacement) = if sign_carrier.is_some() {
                visual.model.clear();
                (state.physical.id, state.physical.id)
            } else if matches!(
                block.entity.as_str(),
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
                crate::content_stairs::allocate(state, corners, straights)
            } else if slab.is_some() {
                let props = SlabProperties::from_state_id(state.physical.id);
                let shared_cube = (props.r#type
                    == pumpkin_data::block_properties::SlabType::Double
                    && !props.waterlogged)
                    .then(|| assigned.get(&look).copied())
                    .flatten();
                shared_cube.unwrap_or_else(|| {
                    let (carrier, replacement) =
                        slab_carrier.unwrap_or(crate::content_slab::DISPLAY_CARRIER);
                    if slab_carrier.is_none() {
                        visual.rotating_model = std::mem::take(&mut visual.model);
                        visual.bounded = true;
                    }
                    (props.to_state_id(carrier), props.to_state_id(replacement))
                })
            } else {
                match assigned.entry(look) {
                    Entry::Occupied(entry) => *entry.get(),
                    Entry::Vacant(entry) => {
                        // Keep leaf carriers for opaque cubes with no mod-specific block entity.
                        let carrier = if block.default_entity
                            && visual.rotating_model.is_empty()
                            && state.shape.is_empty()
                            && state.physical.is_solid_render()
                        {
                            dry_leaves.next().or_else(|| carriers.next())
                        } else {
                            carriers.next()
                        };
                        if let Some(carrier) = carrier {
                            *entry.insert(carrier)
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
                            overflow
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
            let empty_tints = BTreeMap::new();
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
                predicates: state.predicates.clone().unwrap_or_default(),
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
            item_carrier: sign_carrier.unwrap_or(&Item::PAPER),
            item_alias: block.item_alias.clone(),
            item_components: block.item_components.take().unwrap_or_default(),
            material: block.material.take(),
            fire: block.fire,
            experience: block.mining_experience.take(),
            states,
        });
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
    let definitions = block_definitions(blocks)?;
    let mut registry = content::Registry::open_with_saved_ids(
        &path.join(REGISTRY_IDS),
        saved_ids,
        &definitions,
        items,
        fluids,
        |name, state_index| {
            let index = blocks
                .binary_search_by(|(_, block)| block.id.as_str().cmp(name))
                .ok()?;
            let block = &blocks[index].1;
            // A zero placeholder advertises analog support for every dynamic state.
            block
                .comparator_output
                .map_or(block.states[state_index].comparator_output, |_| Some(0))
        },
        |name| {
            let index = blocks
                .binary_search_by(|(_, block)| block.id.as_str().cmp(name))
                .ok()?;
            blocks[index].1.physics
        },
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
            if let Some(envelope) = &definition.collision_envelope {
                registry.include_collision_envelope(envelope);
            }
        }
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
    let _ = pumpkin_core::server::install_world_recovery_hook(
        crate::menu_checkpoint::transfer::recover_startup,
    );
    let ids = path.join(REGISTRY_IDS);
    // Parsing the saved ids takes about 0.2 s with the full pack, so it overlaps mod loading.
    let saved_ids = std::thread::spawn(move || content::SavedIds::read(&ids));
    load_mods();
    let Pending {
        mut blocks,
        player_break_outputs,
        protected_breaks,
        piston_block_entity_policies,
        piston_connection_policies,
        mut items,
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
        player_placed,
        block_item_placed,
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
            item.bucket_mob.take().map(|mob| {
                (
                    item.id.clone(),
                    mob,
                    item.carrier == &Item::LAVA_BUCKET,
                    item.bucket_data.take(),
                )
            })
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
    let dispenser_actions: Vec<_> = items
        .iter()
        .filter_map(|(_, item)| item.dispense.map(|callback| (item.id.clone(), callback)))
        .collect();
    let item_ticks: Vec<_> =
        items
            .iter_mut()
            .filter_map(|(_, item)| item.item_tick.take().map(|hook| (item.id.clone(), hook)))
            .chain(blocks.iter_mut().filter_map(|(_, block)| {
                block.item_tick.take().map(|hook| (block.id.clone(), hook))
            }))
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
            let props = native.properties;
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
            })
        })
        .collect();
    // Geometry classification uses the properties and shapes that move into the registry.
    let runtime_blocks: Vec<_> = blocks
        .iter_mut()
        .map(|(owner, block)| RuntimeBlock::from_registration(*owner, block))
        .collect();
    let saved_ids = saved_ids
        .join()
        .map_err(|_| io::Error::other("saved registry id reader panicked"))??;
    let registry = open_registry(path, saved_ids, &mut blocks, &item_definitions, &fluids)?;
    for item in &item_assets {
        tracing::info!("moddedmc: registered content item {}", item.id);
    }
    let mut runtime = Runtime {
        blocks: HashMap::new(),
        active_entity_tick_types: HashSet::new(),
        collision_callbacks: HashMap::new(),
        player_break_outputs,
        protected_breaks,
        piston_block_entity_policies,
        piston_connection_policies,
        overlays: HashMap::new(),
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
        player_placed,
        block_item_placed,
        player_block_permission,
        melee_damage,
        use_block,
        conversion,
        player_will_destroy,
        player_destroyed,
        redstone,
        item_owners: HashMap::new(),
        dispenser_actions: HashMap::new(),
        item_ticks: HashMap::new(),
    };
    let mut assets = Vec::with_capacity(blocks.len());
    for ((_, block), runtime_block) in blocks.into_iter().zip(runtime_blocks) {
        let entry = registry
            .block(&block.id)
            .ok_or_else(|| io::Error::other("custom block missing after registration"))?;
        for (state, definition) in entry.states.iter().zip(&block.states) {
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
        runtime.blocks.insert(entry.id.as_u16(), runtime_block);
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
            states: block.states.into_iter().map(|state| state.visual).collect(),
        });
    }
    registry.install()?;
    crate::brewing::install()?;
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
    runtime.item_owners = owners
        .into_iter()
        .filter_map(|(id, owner)| Some((Item::from_registry_key(&id)?.id, owner)))
        .collect();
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

fn install_runtime(runtime: Runtime) -> io::Result<()> {
    let has_item_ticks = !runtime.item_ticks.is_empty();
    let has_piston_block_entity_policies = !runtime.piston_block_entity_policies.is_empty();
    let has_piston_connection_policies = !runtime.piston_connection_policies.is_empty();
    let has_conversion = !runtime.conversion.is_empty();
    let has_native_block_loot =
        !runtime.native_block_loot.is_empty() || !runtime.content_block_loot.is_empty();
    let has_collision_callbacks = !runtime.collision_callbacks.is_empty();
    if RUNTIME.set(runtime).is_err()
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
        || (has_item_ticks
            && !pumpkin_core::entity::item::install_item_tick_hooks(crate::stacks::item_tick_hook))
        || !crate::interaction::install()
        || !install_entity_added_hook(on_entity_added)
        || !crate::private_container::install()
        || !pumpkin_core::entity::falling::install_content_landing(crate::falling_blocks::land)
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
            runtime_block(state.to_block().id).is_some_and(|block| block.owner == owner)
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
                    && runtime_block(state.to_block().id).is_some_and(|block| block.owner == owner)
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

fn item_input(block: &Block) -> Option<abi::ItemInputFn> {
    RUNTIME.get()?.blocks.get(&block.id.as_u16())?.item_input
}

pub fn item_insert_plan(block: &Block) -> Option<abi::ContainerInsertPlanFn> {
    runtime_block(block.id)?.item_insert_plan
}

pub fn item_extract_plan(block: &Block) -> Option<abi::ContainerExtractPlanFn> {
    runtime_block(block.id)?.item_extract_plan
}

pub fn item_output_view(block: &Block) -> Option<(abi::ItemOutputPageFn, abi::ItemOutputLimitFn)> {
    runtime_block(block.id)?.item_output_view
}

pub fn item_stack_access(
    block: &Block,
) -> Option<(abi::ContentStackInsertFn, abi::ContentStackExtractFn)> {
    runtime_block(block.id)?.item_stack_access
}

fn runtime_block(id: BlockId) -> Option<&'static RuntimeBlock> {
    RUNTIME.get()?.blocks.get(&id.as_u16())
}

pub fn dispenser_target_callback(state: BlockStateId) -> Option<abi::DispenseTargetFn> {
    runtime_block(state.to_block().id)?.dispense_target
}

pub fn block_owner(block: &Block) -> Option<&'static str> {
    crate::module(runtime_block(block.id)?.owner).map(|module| module.id)
}

pub fn tooltip_provider(state: BlockStateId) -> Option<moddedmc_api::block_tooltips::Read> {
    let entry = content::state(state.as_u32())?;
    runtime_block(entry.block.id)?.tooltip
}

fn survival_callback(block: BlockId) -> Option<abi::ContentCanSurvive> {
    RUNTIME
        .get()?
        .survival
        .get(&runtime_block(block)?.owner)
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
    // Match the engine-backed entity kind, while retaining the registered block ID.
    matches!(
        content::state(block.default_state.id.as_u32()).and_then(|state| state.entity),
        Some("minecraft:sign" | "minecraft:hanging_sign")
    )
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
        let owner = runtime_block(Block::from_state_id(state).id)?.owner;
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
        runtime_block(block.id).is_some_and(|block| block.allows_sneak_use)
    }

    fn on_landed_upon(&self, args: OnLandedUponArgs<'_>) {
        let block = runtime_block(args.block.id);
        if let Some(callback) = block.and_then(|block| block.land) {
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
        let multiplier = block.and_then(|block| {
            if block.landing_bounce.is_some() && args.entity.get_entity().is_sneaking() {
                None
            } else {
                block.landing_damage_multiplier
            }
        });
        land_on_content(args, multiplier);
    }

    fn update_entity_movement_after_fall_on(
        &self,
        args: pumpkin_core::block::UpdateEntityMovementAfterFallOnArgs<'_>,
    ) {
        let Some([living, nonliving]) =
            runtime_block(args.block.id).and_then(|block| block.landing_bounce)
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
            Some(block) if block.stairs => StairBlock.is_pathfindable(state, computation),
            Some(block) if block.wall => WallBlock.is_pathfindable(state, computation),
            Some(block) if block.pane => IronBarsBlock.is_pathfindable(state, computation),
            Some(block) if block.registered_door => {
                content_doors::is_pathfindable(state.id, computation)
            }
            Some(block) if block.trapdoor => {
                crate::content_trapdoors::is_pathfindable(state, computation)
            }
            Some(block) if block.slab.is_some() => SlabBlock.is_pathfindable(state, computation),
            _ => DefaultBlockBehaviour.is_pathfindable(state, computation),
        }
    }

    fn rotate(
        &self,
        block: &Block,
        state: BlockStateId,
        rotation: Rotation,
    ) -> &'static BlockState {
        if runtime_block(block.id).is_some_and(|block| block.stairs) {
            StairBlock.rotate(block, state, rotation)
        } else {
            block.rotate(state, rotation)
        }
    }

    fn mirror(&self, block: &Block, state: BlockStateId, mirror: Mirror) -> &'static BlockState {
        if runtime_block(block.id).is_some_and(|block| block.stairs) {
            StairBlock.mirror(block, state, mirror)
        } else {
            block.mirror(state, mirror)
        }
    }

    fn random_tick_sampled(&self, args: RandomTickArgs<'_>, state: BlockStateId) {
        let Some(block) = runtime_block(args.block.id) else {
            return;
        };
        if block.weathering {
            change_over_time(args.world, args.position, args.block);
            return;
        }
        let Some(callback) = block.random_tick else {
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
            .and_then(|entry| entry.hopper_transfer)
            .is_some()
    }

    fn has_hopper_entity_transfer(&self, block: &Block) -> bool {
        runtime_block(block.id)
            .and_then(|entry| entry.hopper_entity_output)
            .is_some()
    }

    fn transfer_hopper(&self, args: pumpkin_core::block::HopperTransferArgs<'_>) -> bool {
        if let Some(cart) = args.hopper_entity {
            return transfer_into_hopper_entity(&args, cart);
        }
        let Some(hopper_state) = args.world.get_block_state_id_if_loaded(&args.hopper) else {
            return false;
        };
        let Some(callback) = runtime_block(Block::from_state_id(args.state).id)
            .and_then(|entry| entry.hopper_transfer)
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
        // SAFETY: the descriptor and stack bytes live through synchronous dispatch.
        unsafe { callback(ptr::from_ref(args.world).cast(), &raw const transfer) }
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
        // SAFETY: the callback borrows the world and saved stack for this call.
        let accepted = unsafe {
            receive(
                ptr::from_ref(args.world).cast(),
                abi_pos(args.position),
                args.state.as_u32(),
                args.face.to_index(),
                Str::new(&bytes),
                args.simulate,
            )
        };
        accepted.min(u32::from(args.stack.item_count)) as u8
    }

    fn item_output_slots(&self, block: &Block) -> u32 {
        runtime_block(block.id)
            .and_then(|entry| entry.item_output)
            .map_or(0, |(slots, _)| slots)
    }

    fn item_output_candidates(&self, args: ItemOutputCandidatesArgs<'_>) -> Option<Vec<u32>> {
        let candidates =
            runtime_block(Block::from_state_id(args.state).id)?.item_output_candidates?;
        if args.world.get_block_state_id(&args.position) != args.state {
            return Some(Vec::new());
        }
        // SAFETY: the callback and sink borrow the world and output vector for this call.
        let mut slots = unsafe {
            let mut slots = Vec::<u32>::new();
            let sink = Sink {
                ctx: ptr::from_mut(&mut slots).cast(),
                put: collect_item_output_candidate,
            };
            candidates(
                ptr::from_ref(args.world).cast(),
                abi_pos(args.position),
                args.state.as_u32(),
                args.face.to_index(),
                sink,
            );
            slots
        };
        slots.sort_unstable();
        slots.dedup();
        Some(slots)
    }

    fn extract_item(&self, args: ItemOutputArgs<'_>) -> Option<ItemStack> {
        if args.world.get_block_state_id(&args.position) != args.state {
            return None;
        }
        let block = runtime_block(Block::from_state_id(args.state).id)?;
        let (slots, take) = block.item_output?;
        let slots = if block.item_output_candidates.is_some() {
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
        // SAFETY: the callback borrows the world, expected stack and sink synchronously.
        let ok = unsafe {
            take(
                ptr::from_ref(args.world).cast(),
                abi_pos(args.position),
                args.state.as_u32(),
                args.face.to_index(),
                args.slot,
                Str::new(&expected),
                sink,
            )
        };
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
        if runtime_block(args.block.id).is_some_and(|block| block.registered_door) {
            return content_doors::can_place_at(&args);
        }
        if runtime_block(args.block.id).is_some_and(|block| block.ladder) {
            return crate::content_ladders::can_place_at(args);
        }
        if has_native_template_tag(args.block, &tag::Block::MINECRAFT_SAPLINGS) {
            return SaplingBlock.can_place_at(args);
        }
        true
    }

    fn extends_scaffolding(&self, block: &Block) -> bool {
        runtime_block(block.id).is_some_and(|runtime| runtime.scaffolding)
    }

    fn can_update_at(&self, args: CanUpdateAtArgs<'_>) -> bool {
        if args.block.has_tag(&tag::Block::MINECRAFT_CANDLES) {
            return CandleBlock.can_update_at(args);
        }
        if let Some(placement) =
            runtime_block(args.block.id).and_then(|block| block.native_placement)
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
            .native_placement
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
        if block.falling {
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
            .and_then(|runtime| runtime.neighbor_shapes.get(&block.owner))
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
        if block.pane {
            return IronBarsBlock.get_state_for_neighbor_update(args);
        }
        if block.ladder {
            return crate::content_ladders::neighbor_update(args);
        }
        if block.scaffolding {
            return crate::content_scaffolding::neighbor_update(&args);
        }
        if block.registered_door {
            return content_doors::neighbor_shape(&args);
        }
        if block.trapdoor {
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
            .and_then(|r| r.blocks.get(&args.block.id.as_u16()))
        else {
            return default;
        };
        if let Some(wall) = block
            .sign_wall
            .as_deref()
            .and_then(Block::from_registry_key)
        {
            return SignBlock::place_with_wall(&args, wall.id);
        }
        if let Some(placement) = block.native_placement {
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
        if block.registered_door {
            return content_doors::on_place(&args);
        }
        let Some(callback) = block.placement else {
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
            if block.scaffolding {
                return crate::content_scaffolding::on_place(&args);
            }
            if block.trapdoor {
                return crate::content_trapdoors::on_place(&args);
            }
            if let Some((behavior, properties)) = shape_template(block) {
                return apply_shape_template(args.block, default, properties, |block, _| {
                    behavior.on_place(OnPlaceArgs { block, ..args })
                });
            }
            if block.pane {
                return IronBarsBlock.on_place(args);
            }
            if block.ladder {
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
                if block.ladder {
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
        if let Some(callback) = block.scheduled_tick.and_then(|callbacks| callbacks.placed) {
            // SAFETY: the mod is loaded and the world is live for the callback.
            unsafe {
                callback(
                    ptr::from_ref(args.world.as_ref()).cast(),
                    abi_pos(*args.position),
                    args.state_id.as_u32(),
                );
            }
        }
        if block.falling {
            FallingBlock.placed(args);
        } else if block.registered_door {
            content_doors::placed(&args);
        }
    }

    fn on_scheduled_tick(&self, args: OnScheduledTickArgs<'_>) {
        let Some(block) = runtime_block(args.block.id) else {
            return;
        };
        if let Some(callbacks) = block.scheduled_tick {
            let state = args.world.get_block_state_id(args.position);
            if state.to_block().id != args.block.id {
                return;
            }
            // SAFETY: the mod is loaded and the world is live for the callback.
            unsafe {
                (callbacks.tick)(
                    ptr::from_ref(args.world.as_ref()).cast(),
                    abi_pos(*args.position),
                    state.as_u32(),
                );
            }
        } else if block.falling && block.falling_landing.is_some() {
            crate::falling_blocks::takeoff(args.world, *args.position, args.block);
        } else if block.falling {
            FallingBlock.on_scheduled_tick(args);
        } else if block.registered_door {
            content_doors::scheduled_tick(&args);
        } else if uses_redstone_lamp(args.block) {
            RedstoneLamp.on_scheduled_tick(args);
        } else if has_native_template_tag(args.block, &tag::Block::MINECRAFT_LEAVES) {
            LeavesBlock.on_scheduled_tick(args);
        }
    }

    fn needs_serial_scheduled_tick(&self, block: &Block) -> bool {
        runtime_block(block.id).is_some_and(|block| block.scheduled_tick.is_some())
    }

    fn player_placed(&self, args: PlayerPlacedArgs<'_>) {
        if is_sign(args.block) {
            SignBlock.player_placed(args);
            return;
        }
        if runtime_block(args.block.id).is_some_and(|block| block.registered_door) {
            content_doors::player_placed(&args);
        }
        let Some(runtime) = RUNTIME.get() else { return };
        let Some(callback) = runtime
            .blocks
            .get(&args.block.id.as_u16())
            .and_then(|block| runtime.player_placed.get(&block.owner))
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
        let Some(callback) = runtime_block(args.block.id).and_then(|block| block.step) else {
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
            .get(&args.block.id.as_u16())
            .and_then(|block| runtime.entity_inside.get(&block.owner))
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
            runtime_block(args.block.id).and_then(|block| block.comparator_output)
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
        if runtime_block(args.block.id).is_some_and(|block| block.registered_door) {
            content_doors::player_will_destroy(&args);
        }
        let Some(callback) = RUNTIME.get().and_then(|runtime| {
            let owner = runtime.blocks.get(&args.block.id.as_u16())?.owner;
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
            let owner = runtime.blocks.get(&block.id.as_u16())?.owner;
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
        if runtime_block(block.id).is_some_and(|block| block.registered_door) {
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
        if runtime_block(args.block.id).is_some_and(|block| block.registered_door) {
            return content_doors::normal_use(&args);
        }
        if runtime_block(args.block.id).is_some_and(|block| block.trapdoor) {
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
        if runtime_block(args.block.id).is_some_and(|block| block.registered_door) {
            content_doors::explode(&args);
        }
        if runtime_block(args.block.id).is_some_and(|block| block.trapdoor) {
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
        if runtime_block(args.block.id).is_some_and(|block| block.registered_door) {
            content_doors::neighbor_update(&args);
        }
        if runtime_block(args.block.id).is_some_and(|block| block.trapdoor) {
            crate::content_trapdoors::neighbor_update(&args);
        }
        if uses_redstone_lamp(args.block) {
            RedstoneLamp.on_neighbor_update(args);
        } else if has_gate_properties(args.block) {
            FenceGateBlock.on_neighbor_update(args);
        }
        let state = world.get_block_state_id(&position);
        if let Some(callback) = runtime_block(state.to_block().id)
            .and_then(|block| block.scheduled_tick)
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

fn observe_chunk(world: &World, chunk_pos: Vector2<i32>, loaded: bool) {
    if !loaded {
        if let Some(state) = lock(&WORLDS).get_mut(&world.uuid) {
            state.unload_chunk(chunk_pos);
        }
        return;
    }

    let Some(blocks) = world.level.read_chunk_sync(&chunk_pos, |chunk| {
        let sections = chunk
            .section
            .block_sections
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let registered = |state: BlockStateId| {
            !state.is_vanilla() && state.to_state().block_entity_type != content::CUSTOM_ENTITY_TYPE
        };
        let mut blocks = Vec::new();
        for (section, palette) in sections.iter().enumerate() {
            if !palette.contains_matching(registered) {
                continue;
            }
            for y in 0..16 {
                for z in 0..16 {
                    for x in 0..16 {
                        let state = palette.get(x, y, z);
                        if registered(state) {
                            let pos = BlockPos(Vector3::new(
                                chunk.x * 16 + x as i32,
                                chunk.section.min_y + section as i32 * 16 + y as i32,
                                chunk.z * 16 + z as i32,
                            ));
                            blocks.push((pos, state));
                        }
                    }
                }
            }
        }
        blocks
    }) else {
        return;
    };
    for (pos, state) in blocks {
        if lock(&WORLDS)
            .get(&world.uuid)
            .is_some_and(|world| WorldState::block(&world.blocks, pos) == Some(state))
        {
            continue;
        }
        observe(world, pos, Change::Loaded(state));
    }
}

fn owner(id: BlockStateId) -> Option<usize> {
    let entry = content::state(id.as_u32())?;
    Some(RUNTIME.get()?.blocks.get(&entry.block.id.as_u16())?.owner)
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
    // SAFETY: world and player handles are borrowed through the synchronous callback.
    match unsafe {
        callback(
            ptr::from_ref(args.world).cast(),
            ptr::from_ref(&player).cast(),
            abi_pos(args.position),
            args.state.as_u32(),
            args.allowed,
            args.drop,
            args.player.get_entity().is_sneaking(),
        )
    } {
        abi::PLAYER_BREAK_COMMITTED if args.allowed => PlayerBreakOutcome::Broken,
        abi::PLAYER_BREAK_PASS => PlayerBreakOutcome::Pass,
        _ => PlayerBreakOutcome::Denied,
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
        && runtime_block(state.to_block().id)
            .is_some_and(|block| block.falling && block.falling_landing.is_some())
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
    let mut worlds = lock(&WORLDS);
    let w = worlds.entry(world.uuid).or_default();
    if reason != abi::NEIGHBOR_CHANGED {
        if runtime_block(state.to_block().id).is_some_and(|block| block.registered_door) {
            content_doors::track_motion(&mut w.door_motions, pos, old, state, state.to_block());
        } else if runtime_block(old.to_block().id).is_some_and(|block| block.registered_door) {
            w.door_motions.remove(&pos);
        }
    }
    if after.is_some() {
        let has_overlay = RUNTIME
            .get()
            .is_some_and(|runtime| runtime.overlays.contains_key(&state.as_u32()));
        w.track_block(pos, state, has_overlay);
        if Block::from_state_id(old) != Block::from_state_id(state)
            && w.animations.remove(&pos).is_some()
        {
            w.dirty_overlays.push(pos);
        }
        if old != state || reason == abi::MOVED_STATE_CHANGED {
            w.clear_static_offset(pos);
        }
    } else {
        w.remove_block(pos);
        w.clear_static_offset(pos);
        if w.rotation.remove(&pos).is_some() {
            w.rotators_dirty = true;
        }
        w.animations.remove(&pos);
    }
    if let Some(before) = before.filter(|before| Some(*before) != after) {
        w.events.push((before, event, None));
    }
    if let Some(after) = after {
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

/// Cross-mod automation is dispatched only from a different owner's serial content tick.
pub fn cross_mod_automation(world: WorldRef, block: BlockId) -> bool {
    in_world_tick(world)
        && runtime_block(block).is_some_and(|block| {
            TICK_OWNER.with(|owner| owner.get().is_some_and(|owner| owner != block.owner))
        })
}

pub fn owns_block_in_tick(world: WorldRef, state: BlockStateId) -> bool {
    in_world_tick(world)
        && owner(state).is_some_and(|owner| TICK_OWNER.with(|current| current.get() == Some(owner)))
}

pub fn tick(server: &Arc<Server>, time: u64) {
    let Some(runtime) = RUNTIME.get() else { return };
    // A mod may only subscribe to world ticks (e.g. save-global data) without
    // registering any custom blocks. It still needs its callback every tick.
    if runtime.blocks.is_empty() && runtime.ticks.is_empty() {
        return;
    }
    for world in server.worlds.load().iter() {
        let mut queued = Vec::new();
        let mut closed_doors = Vec::new();
        if let Some(w) = lock(&WORLDS).get_mut(&world.uuid) {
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
            let events = events.get(owner).map_or(&[][..], Vec::as_slice);
            let raw = ptr::from_ref(world.as_ref()).cast();
            TICK_WORLD.with(|current| current.set(raw));
            TICK_OWNER.with(|current| current.set(Some(*owner)));
            // SAFETY: the world and event array are live for this synchronous callback.
            unsafe {
                callback(raw, time, events.as_ptr(), events.len());
            };
            TICK_WORLD.with(|current| current.set(ptr::null()));
            TICK_OWNER.with(|current| current.set(None));
        }
        render(world, runtime, time);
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
    let active = crate::read(&world.active_chunks).clone();
    let mut candidates = Vec::new();
    // Use the same chunk buckets as native block entity ticking.
    if world.block_entities.len() < active.len() {
        for chunk in &world.block_entities {
            if active.contains(chunk.key()) {
                collect_active_content_entities(&mut candidates, types, chunk.iter());
            }
        }
    } else {
        for pos in active.iter() {
            if let Some(chunk) = world.block_entities.get(pos) {
                collect_active_content_entities(&mut candidates, types, chunk.iter());
            }
        }
    }
    candidates
}

fn collect_active_content_entities<'a>(
    candidates: &mut Vec<(BlockPos, Arc<dyn BlockEntity>)>,
    types: &HashSet<String>,
    entities: impl Iterator<Item = (&'a BlockPos, &'a Arc<dyn BlockEntity>)>,
) {
    candidates.extend(
        entities
            .filter(|(_, entity)| {
                entity.as_any().is::<ContentBlockEntity>()
                    && types.contains(entity.resource_location())
            })
            .map(|(&pos, entity)| (pos, entity.clone())),
    );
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
        let Some(block) = runtime.blocks.get(&state.to_block().id.as_u16()) else {
            continue;
        };
        let Some(callback) = block.active_entity_tick_end else {
            continue;
        };
        let raw = ptr::from_ref(world).cast();
        let previous_world = TICK_WORLD.with(|current| current.replace(raw));
        let previous_owner = TICK_OWNER.with(|current| current.replace(Some(block.owner)));
        // SAFETY: the world is borrowed synchronously, with all engine guards released.
        unsafe { callback(raw, game_time, abi_pos(pos), state.as_u32(), incarnation) };
        TICK_OWNER.with(|current| current.set(previous_owner));
        TICK_WORLD.with(|current| current.set(previous_world));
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

#[allow(clippy::too_many_arguments)]
fn overlay_display(
    world: &Arc<World>,
    pos: BlockPos,
    id: &str,
    orientation: [f32; 4],
    bounded: bool,
    rescaled: bool,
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
    if rescaled {
        // The model's Fixed transform restores the original geometry size.
        display.set_item_display_mode(FIXED_DISPLAY_CONTEXT);
    }
    if bounded {
        // Java anchors its culling box at the entity's lower Y.
        display.display.set_translation(Vector3::new(0.0, 0.5, 0.0));
        let extent = if rescaled { 6.0 } else { 1.0 };
        display.display.set_display_width(extent);
        display.display.set_display_height(extent);
        // New trackers receive the initial non-default metadata when they pair.
        display.get_entity().synched_data.clear_dirty();
    }
    display
}

fn spawn_overlay(
    world: &Arc<World>,
    pos: BlockPos,
    state: BlockStateId,
    model: &content_pack::OverlayModel,
    clip: &str,
    offset: f32,
) -> Overlay {
    let display = overlay_display(
        world,
        pos,
        &model.id,
        model.orientation,
        model.bounded,
        model.rescaled,
        model.selector,
        model.position_tint,
    );
    let body = model.body.as_ref().map(|body| {
        let display = overlay_display(
            world,
            pos,
            &body.id,
            body.orientation,
            true,
            body.rescaled,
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
        overlay
            .entity
            .display
            .set_interpolation_duration(interval as i32);
        overlay.entity.display.set_left_rotation(spin);
        overlay
            .entity
            .display
            .set_interpolation_start_delta_ticks(0);
        overlay.moving = moving;
    }
}

enum DirtyOverlayUpdate {
    Remove(BlockPos),
    Upsert {
        pos: BlockPos,
        state: BlockStateId,
        offset: f32,
        clip: String,
        stop_axis: Option<u8>,
    },
}

fn apply_overlay_resync(
    world: &Arc<World>,
    runtime: &Runtime,
    blocks: Vec<(BlockPos, BlockStateId, f32, String)>,
    displays: &mut HashMap<BlockPos, Overlay>,
) {
    let live_states: HashMap<BlockPos, BlockStateId> = blocks
        .iter()
        .map(|&(pos, state, _, _)| (pos, state))
        .collect();
    displays.retain(|pos, overlay| {
        let keep = live_states.get(pos) == Some(&overlay.state);
        if !keep {
            remove_overlay(world, overlay);
        }
        keep
    });
    for (pos, state, offset, clip) in blocks {
        let Some(model) = runtime.overlays.get(&state.as_u32()) else {
            continue;
        };
        let offset = if model.static_display { offset } else { 0.0 };
        let overlay = displays
            .entry(pos)
            .or_insert_with(|| spawn_overlay(world, pos, state, model, &clip, offset));
        overlay.set_static_offset(offset);
        update_overlay_clip(overlay, &clip);
    }
}

fn apply_dirty_overlays(
    world: &Arc<World>,
    runtime: &Runtime,
    updates: Vec<DirtyOverlayUpdate>,
    displays: &mut HashMap<BlockPos, Overlay>,
    tick: u64,
) {
    for update in updates {
        match update {
            DirtyOverlayUpdate::Remove(pos) => {
                if let Some(overlay) = displays.remove(&pos) {
                    remove_overlay(world, &overlay);
                }
            }
            DirtyOverlayUpdate::Upsert {
                pos,
                state,
                offset,
                clip,
                stop_axis,
            } => {
                let Some(model) = runtime.overlays.get(&state.as_u32()) else {
                    if let Some(overlay) = displays.remove(&pos) {
                        remove_overlay(world, &overlay);
                    }
                    continue;
                };
                if displays
                    .get(&pos)
                    .is_some_and(|existing| existing.state != state)
                    && let Some(old) = displays.remove(&pos)
                {
                    remove_overlay(world, &old);
                }
                let offset = if model.static_display { offset } else { 0.0 };
                let overlay = displays
                    .entry(pos)
                    .or_insert_with(|| spawn_overlay(world, pos, state, model, &clip, offset));
                overlay.set_static_offset(offset);
                update_overlay_clip(overlay, &clip);
                if !model.bounded
                    && let Some(axis) = stop_axis
                    && overlay.moving
                {
                    tick_overlay_rotation(overlay, axis, 0.0, tick);
                }
            }
        }
    }
}

fn render(world: &Arc<World>, runtime: &Runtime, tick: u64) {
    if world.players.load().is_empty() {
        let displays = lock(&WORLDS)
            .get_mut(&world.uuid)
            .map_or_else(HashMap::new, |state| {
                if !state.displays.is_empty() || !state.overlay_blocks.is_empty() {
                    state.overlays_resync = true;
                }
                state.dirty_overlays.clear();
                std::mem::take(&mut state.displays)
            });
        for overlay in displays.into_values() {
            remove_overlay(world, &overlay);
        }
        return;
    }

    let Some((updates, full_resync_blocks, rotators, mut displays)) = ({
        lock(&WORLDS).get_mut(&world.uuid).map(|w| {
            if w.rotators_dirty {
                let list: Vec<(BlockPos, u8, f32)> = w
                    .rotation
                    .iter()
                    .filter_map(|(&pos, &(axis, rpm))| {
                        (rpm != 0.0 && w.overlay_blocks.contains_key(&pos))
                            .then_some((pos, axis, rpm))
                    })
                    .collect();
                w.active_rotators = Arc::from(list);
                w.rotators_dirty = false;
            }
            let rotators = Arc::clone(&w.active_rotators);
            let displays = std::mem::take(&mut w.displays);
            if w.overlays_resync {
                w.overlays_resync = false;
                w.dirty_overlays.clear();
                let blocks: Vec<(BlockPos, BlockStateId, f32, String)> = w
                    .overlay_blocks
                    .iter()
                    .map(|(&pos, &state)| {
                        let offset = w.static_offsets.get(&pos).copied().unwrap_or_default();
                        let clip = w.animations.get(&pos).cloned().unwrap_or_default();
                        (pos, state, offset, clip)
                    })
                    .collect();
                (Vec::new(), Some(blocks), rotators, displays)
            } else {
                let dirty = std::mem::take(&mut w.dirty_overlays);
                let mut updates = Vec::with_capacity(dirty.len());
                for pos in dirty {
                    if let Some(&state) = w.overlay_blocks.get(&pos) {
                        let offset = w.static_offsets.get(&pos).copied().unwrap_or_default();
                        let clip = w.animations.get(&pos).cloned().unwrap_or_default();
                        let stop_axis = w
                            .rotation
                            .get(&pos)
                            .and_then(|&(axis, rpm)| (rpm == 0.0).then_some(axis));
                        updates.push(DirtyOverlayUpdate::Upsert {
                            pos,
                            state,
                            offset,
                            clip,
                            stop_axis,
                        });
                    } else {
                        updates.push(DirtyOverlayUpdate::Remove(pos));
                    }
                }
                (updates, None, rotators, displays)
            }
        })
    }) else {
        return;
    };

    if let Some(blocks) = full_resync_blocks {
        apply_overlay_resync(world, runtime, blocks, &mut displays);
    } else if !updates.is_empty() {
        apply_dirty_overlays(world, runtime, updates, &mut displays, tick);
    }

    for &(pos, axis, rpm) in rotators.iter() {
        if let Some(overlay) = displays.get_mut(&pos) {
            tick_overlay_rotation(overlay, axis, rpm, tick);
        }
    }

    if let Some(w) = lock(&WORLDS).get_mut(&world.uuid) {
        w.displays = displays;
    }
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

struct ChunkCache<'a> {
    world: &'a World,
    slots: [Option<(Vector2<i32>, Option<pumpkin_world::level::SyncChunk>)>; 4],
    next: usize,
}

impl<'a> ChunkCache<'a> {
    const fn new(world: &'a World) -> Self {
        Self {
            world,
            slots: [None, None, None, None],
            next: 0,
        }
    }

    fn get_state(&mut self, pos: &BlockPos) -> Option<BlockStateId> {
        if !self.world.is_in_build_limit(*pos) {
            return None;
        }
        let (chunk_pos, relative) = pos.chunk_and_chunk_relative_position();
        for slot in &self.slots {
            if let Some((coords, chunk)) = slot
                && *coords == chunk_pos
            {
                return chunk.as_ref().and_then(|chunk| {
                    chunk.section.get_block_absolute_y(
                        relative.x as usize,
                        relative.y,
                        relative.z as usize,
                    )
                });
            }
        }
        let fetched = self.world.level.read_chunk_sync(&chunk_pos, Arc::clone);
        let state = fetched.as_ref().and_then(|chunk| {
            chunk
                .section
                .get_block_absolute_y(relative.x as usize, relative.y, relative.z as usize)
        });
        let idx = self.next;
        self.next = (self.next + 1) & 3;
        self.slots[idx] = Some((chunk_pos, fetched));
        state
    }
}

unsafe extern "C" fn read(raw: WorldRef, pos: *const Pos, out: *mut u32, count: usize) -> bool {
    if count > MAX_BATCH || pos.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: world and both arrays are live for the call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    if count <= 1 {
        if count == 1 {
            // SAFETY: count is 1 so index 0 is valid in both caller arrays.
            unsafe {
                *out = world
                    .get_block_state_id_if_loaded(&block_pos(*pos))
                    .map_or(abi::UNLOADED_STATE, BlockStateId::as_u32);
            }
        }
        return true;
    }
    let mut cache = ChunkCache::new(world);
    for i in 0..count {
        // SAFETY: i is in bounds of both caller-provided arrays.
        unsafe {
            *out.add(i) = cache
                .get_state(&block_pos(*pos.add(i)))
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

unsafe extern "C" fn read_entity(raw: WorldRef, pos: Pos, out: Sink) -> bool {
    // SAFETY: world and sink are borrowed for the operation.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(pos);
    let Some(entity) = world.get_block_entity(&pos) else {
        return false;
    };
    let Some(content) = entity.as_any().downcast_ref::<ContentBlockEntity>() else {
        return false;
    };
    let mut nbt = pumpkin_nbt::compound::NbtCompound::new();
    content.write_internal(&mut nbt);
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
            let applied = world.compare_content_entity(
                &block_pos(pos),
                state,
                incarnation,
                &expected,
                &replacement,
            );
            if applied {
                bump_content_entity_version(world.uuid, block_pos(pos), incarnation);
            }
            applied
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
    bump_content_entity_version(world.uuid, position, cell.incarnation);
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
    let (incarnation, change) = world.with_block_checkpoint(&gate, position, |checkpoint| {
        let before = checkpoint.snapshot()?;
        let incarnation = before.incarnation;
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
            TransferOutcome::Applied => Some(incarnation),
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("content entity write requires recovery")
            }
        }
    })?;
    debug_assert!(change.is_none());
    bump_content_entity_version(world.uuid, position, incarnation);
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

fn mark_chunk_dirty(world: &World, chunk_pos: Vector2<i32>) {
    let _ = world.level.read_chunk_sync(&chunk_pos, |chunk| {
        if !chunk.is_dirty() {
            chunk.mark_dirty(true);
        }
    });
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
    let Some(entity) = world.get_block_entity(&pos) else {
        return false;
    };
    let Some(entity) = entity.as_any().downcast_ref::<ContentBlockEntity>() else {
        return false;
    };
    entity.set_data(data);
    mark_chunk_dirty(world, pos.chunk_position());
    bump_content_entity_version(world.uuid, pos, entity.incarnation());
    true
}

unsafe extern "C" fn write_entities_batch(
    raw: WorldRef,
    entries: *const abi::BlockEntityWrite,
    applied: *mut u8,
    count: usize,
) -> usize {
    if count == 0 || count > MAX_BATCH || entries.is_null() {
        return 0;
    }
    // SAFETY: the world and `entries[..count]` are borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return 0;
    };
    // SAFETY: caller guarantees `entries` holds `count` initialized `BlockEntityWrite` entries.
    let slice = unsafe { std::slice::from_raw_parts(entries, count) };
    let mut dirty_chunks: Vec<Vector2<i32>> = Vec::new();
    let mut bumped: Vec<(BlockPos, u64)> = Vec::with_capacity(count);
    let mut written = 0usize;
    let mut cached_chunk: Option<(Vector2<i32>, _)> = None;
    for (index, entry) in slice.iter().enumerate() {
        let mut ok = false;
        if entry.nbt.len <= MAX_STATE_BYTES
            && let Some(data) = read_nbt(
                // SAFETY: `entry.nbt` is borrowed for this synchronous call.
                unsafe { entry.nbt.bytes() },
            )
        {
            let pos = block_pos(entry.pos);
            let chunk_pos = pos.chunk_position();
            if cached_chunk
                .as_ref()
                .is_none_or(|(cached, _)| *cached != chunk_pos)
            {
                cached_chunk = world
                    .block_entities
                    .get(&chunk_pos)
                    .map(|guard| (chunk_pos, guard));
            }
            let incarnation = if let Some((_, guard)) = &cached_chunk
                && let Some(entity) = guard.get(&pos)
                && let Some(content) = entity.as_any().downcast_ref::<ContentBlockEntity>()
            {
                content.set_data(data);
                Some(content.incarnation())
            } else {
                cached_chunk = None;
                if let Some(entity) = world.get_block_entity(&pos)
                    && let Some(content) = entity.as_any().downcast_ref::<ContentBlockEntity>()
                {
                    content.set_data(data);
                    Some(content.incarnation())
                } else {
                    None
                }
            };
            if let Some(incarnation) = incarnation {
                if !dirty_chunks.contains(&chunk_pos) {
                    dirty_chunks.push(chunk_pos);
                }
                bumped.push((pos, incarnation));
                ok = true;
            }
        }
        if !applied.is_null() {
            // SAFETY: `index < count` of caller's `applied` buffer.
            unsafe { applied.add(index).write(u8::from(ok)) };
        }
        written += usize::from(ok);
    }
    drop(cached_chunk);
    for chunk_pos in dirty_chunks {
        mark_chunk_dirty(world, chunk_pos);
    }
    if !bumped.is_empty() {
        let base_seq =
            NEXT_CONTENT_ENTITY_VERSION.fetch_add(bumped.len() as u64, Ordering::Relaxed);
        let mut worlds = lock(&WORLDS);
        let versions = &mut worlds.entry(world.uuid).or_default().entity_versions;
        for (offset, (pos, incarnation)) in bumped.into_iter().enumerate() {
            let version =
                ENTITY_VERSION_WRITE_BIT | ((base_seq + offset as u64) & !ENTITY_VERSION_WRITE_BIT);
            versions.insert(pos, (incarnation, version));
        }
    }
    written
}

unsafe extern "C" fn content_entity_versions_batch(
    raw: WorldRef,
    pos: *const Pos,
    out: *mut u64,
    count: usize,
) -> bool {
    if count > MAX_BATCH || (count > 0 && (pos.is_null() || out.is_null())) {
        return false;
    }
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    if count == 0 {
        return true;
    }
    // SAFETY: caller guarantees `pos` and `out` hold `count` elements.
    let positions = unsafe { std::slice::from_raw_parts(pos, count) };
    // SAFETY: caller guarantees `out` is writable for `count` `u64`s.
    let out_slice = unsafe { std::slice::from_raw_parts_mut(out, count) };
    let mut incarnations = Vec::with_capacity(count);
    let mut cached_chunk: Option<(Vector2<i32>, Option<_>)> = None;
    for &p in positions {
        let bp = block_pos(p);
        let chunk_pos = bp.chunk_position();
        if cached_chunk
            .as_ref()
            .is_none_or(|(cached, _)| *cached != chunk_pos)
        {
            cached_chunk = Some((chunk_pos, world.block_entities.get(&chunk_pos)));
        }
        let inc = cached_chunk
            .as_ref()
            .and_then(|(_, guard)| guard.as_ref())
            .and_then(|chunk_entities| {
                chunk_entities
                    .get(&bp)
                    .and_then(|e| e.as_any().downcast_ref::<ContentBlockEntity>())
                    .map(ContentBlockEntity::incarnation)
            })
            .unwrap_or(0);
        incarnations.push((bp, inc));
    }
    drop(cached_chunk);
    let worlds = lock(&WORLDS);
    let versions = worlds.get(&world.uuid).map(|w| &w.entity_versions);
    for (slot, (bp, inc)) in out_slice.iter_mut().zip(incarnations) {
        if inc == 0 {
            *slot = 0;
        } else if let Some(&(recorded_inc, version)) = versions.and_then(|v| v.get(&bp))
            && recorded_inc == inc
        {
            *slot = version;
        } else {
            *slot = inc & !ENTITY_VERSION_WRITE_BIT;
        }
    }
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
    let nbt = world.get_block_entity_nbt(&pos).or_else(|| {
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
    });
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
    let (Some(_), Some(mut saved)) = (world.get_block_state_id_if_loaded(&pos), read_nbt(bytes))
    else {
        return false;
    };
    // The placed destination block already made its own entity, so a matching id is vanilla's
    // `BlockEntityType.isValid(state)`.
    let Some(current) = world.get_block_entity(&pos) else {
        return false;
    };
    if saved.get_string("id") != Some(current.resource_location()) {
        return false;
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
    let Some(runtime) = RUNTIME.get() else {
        return false;
    };
    let pos = block_pos(pos);
    let mut worlds = lock(&WORLDS);
    let Some(w) = worlds.get_mut(&world.uuid) else {
        return false;
    };
    if !w.overlay_blocks.get(&pos).is_some_and(|state| {
        runtime
            .overlays
            .get(&state.as_u32())
            .is_some_and(|model| !model.bounded)
    }) {
        return false;
    }
    if w.rotation.insert(pos, (axis, rpm)) != Some((axis, rpm)) {
        w.rotators_dirty = true;
        if rpm == 0.0 {
            w.dirty_overlays.push(pos);
        }
    }
    true
}

unsafe extern "C" fn rotate_batch(
    raw: WorldRef,
    entries: *const abi::BlockRotation,
    count: usize,
) -> usize {
    if count == 0 || count > MAX_BATCH || entries.is_null() {
        return 0;
    }
    // SAFETY: the world and `entries[..count]` are borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return 0;
    };
    let Some(runtime) = RUNTIME.get() else {
        return 0;
    };
    // SAFETY: caller guarantees `entries` holds `count` initialized `BlockRotation` entries.
    let slice = unsafe { std::slice::from_raw_parts(entries, count) };
    let mut worlds = lock(&WORLDS);
    let Some(w) = worlds.get_mut(&world.uuid) else {
        return 0;
    };
    let mut accepted = 0usize;
    for entry in slice {
        if entry.axis > 2 || !entry.rpm.is_finite() || entry.rpm.abs() > 1024.0 {
            continue;
        }
        let pos = block_pos(entry.pos);
        if !w.overlay_blocks.get(&pos).is_some_and(|state| {
            runtime
                .overlays
                .get(&state.as_u32())
                .is_some_and(|model| !model.bounded)
        }) {
            continue;
        }
        if w.rotation.insert(pos, (entry.axis, entry.rpm)) != Some((entry.axis, entry.rpm)) {
            w.rotators_dirty = true;
            if entry.rpm == 0.0 {
                w.dirty_overlays.push(pos);
            }
        }
        accepted += 1;
    }
    accepted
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
        if w.animations.remove(&pos).is_some() {
            w.dirty_overlays.push(pos);
        }
    } else if w.animations.get(&pos).is_none_or(|old| old != clip) {
        w.animations.insert(pos, clip.to_owned());
        w.dirty_overlays.push(pos);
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
        .and_then(|runtime| runtime.overlays.get(&expected))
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

static VANILLA_REDSTONE_EMITTERS: LazyLock<Box<[bool]>> = LazyLock::new(|| {
    let mut ids: Vec<u16> = vec![
        Block::TRAPPED_CHEST.id.as_u16(),
        Block::JUKEBOX.id.as_u16(),
        Block::LECTERN.id.as_u16(),
        Block::TEST_BLOCK.id.as_u16(),
        Block::COMPARATOR.id.as_u16(),
        Block::REPEATER.id.as_u16(),
        Block::DAYLIGHT_DETECTOR.id.as_u16(),
        Block::LEVER.id.as_u16(),
        Block::LIGHTNING_ROD.id.as_u16(),
        Block::OBSERVER.id.as_u16(),
        Block::REDSTONE_BLOCK.id.as_u16(),
        Block::REDSTONE_TORCH.id.as_u16(),
        Block::REDSTONE_WALL_TORCH.id.as_u16(),
        Block::REDSTONE_WIRE.id.as_u16(),
        Block::SCULK_SENSOR.id.as_u16(),
        Block::CALIBRATED_SCULK_SENSOR.id.as_u16(),
        Block::TARGET.id.as_u16(),
        Block::TRIPWIRE_HOOK.id.as_u16(),
        Block::DETECTOR_RAIL.id.as_u16(),
        Block::LIGHT_WEIGHTED_PRESSURE_PLATE.id.as_u16(),
        Block::HEAVY_WEIGHTED_PRESSURE_PLATE.id.as_u16(),
        Block::STONE_PRESSURE_PLATE.id.as_u16(),
        Block::POLISHED_BLACKSTONE_PRESSURE_PLATE.id.as_u16(),
    ];
    ids.extend_from_slice(pumpkin_data::tag::Block::MINECRAFT_BUTTONS.1);
    ids.extend_from_slice(pumpkin_data::tag::Block::MINECRAFT_PRESSURE_PLATES.1);
    let max = usize::from(ids.iter().copied().max().unwrap_or(0));
    let mut table = vec![false; max + 1];
    for id in ids {
        table[usize::from(id)] = true;
    }
    table.into_boxed_slice()
});

fn block_can_emit_redstone(block: &Block) -> bool {
    if block.id.as_u16() >= pumpkin_data::BlockId::COUNT {
        return redstone_callbacks(block).is_some() || native_chest_behaviour(block).is_some();
    }
    VANILLA_REDSTONE_EMITTERS
        .get(usize::from(block.id.as_u16()))
        .copied()
        .unwrap_or(false)
}

fn block_receives_redstone_power_cached(cache: &mut ChunkCache<'_>, pos: &BlockPos) -> bool {
    let world = cache.world;
    for facing in BlockDirection::all() {
        let neighbor_pos = pos.offset(facing.to_offset());
        let Some(state_id) = cache.get_state(&neighbor_pos) else {
            continue;
        };
        if state_id == BlockStateId::AIR {
            continue;
        }
        let block = Block::from_state_id(state_id);
        let state = BlockState::from_id(state_id);
        if state.is_air() {
            continue;
        }
        if state.is_solid_block() {
            for side in BlockDirection::all() {
                let side_pos = neighbor_pos.offset(side.to_offset());
                let Some(side_id) = cache.get_state(&side_pos) else {
                    continue;
                };
                if side_id == BlockStateId::AIR {
                    continue;
                }
                let side_block = Block::from_state_id(side_id);
                if !block_can_emit_redstone(side_block) {
                    continue;
                }
                let side_state = BlockState::from_id(side_id);
                if !side_state.is_air()
                    && world
                        .block_registry
                        .get_strong_redstone_power(side_block, world, &side_pos, side_state, side)
                        > 0
                {
                    return true;
                }
            }
        }
        if block_can_emit_redstone(block)
            && world.block_registry.get_weak_redstone_power(
                block,
                world,
                &neighbor_pos,
                state,
                facing,
            ) > 0
        {
            return true;
        }
    }
    false
}

unsafe extern "C" fn has_neighbor_signal(raw: WorldRef, pos: Pos) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(pos);
    world.get_block_state_id_if_loaded(&pos).is_some() && block_receives_redstone_power(world, &pos)
}

unsafe extern "C" fn has_neighbor_signal_batch(
    raw: WorldRef,
    pos: *const Pos,
    out: *mut u8,
    count: usize,
) -> bool {
    if count > MAX_BATCH || (count > 0 && (pos.is_null() || out.is_null())) {
        return false;
    }
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    if count == 0 {
        return true;
    }
    let mut cache = ChunkCache::new(world);
    for i in 0..count {
        // SAFETY: `i < count` in both caller buffers.
        let bp = unsafe { block_pos(*pos.add(i)) };
        let powered =
            cache.get_state(&bp).is_some() && block_receives_redstone_power_cached(&mut cache, &bp);
        // SAFETY: `i < count` in caller's writable `out` buffer.
        unsafe { *out.add(i) = u8::from(powered) };
    }
    true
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

unsafe extern "C" fn collision_shape(
    raw: WorldRef,
    pos: Pos,
    out: *mut abi::CollisionBox,
    capacity: usize,
) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let pos = block_pos(pos);
    let Some(id) = world.get_block_state_id_if_loaded(&pos) else {
        return -1;
    };
    let mut count = 0;
    for shape in BlockState::from_id(id).get_block_collision_shapes_at(&pos) {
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
            (
                entry.block.name,
                properties.map(|(k, v)| (k.as_str(), v.as_str())).collect(),
            )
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
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return false;
    }
    // Pumpkin reports fluid families by their flowing member; vanilla's type is the source one
    // for source states, waterlogged blocks included.
    let (fluid, state) = world.get_fluid_and_fluid_state(&pos);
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
    entities_in_batch: crate::entities::entities_in_batch,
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
    // SAFETY: the entity is borrowed for this call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return Str::EMPTY;
    };
    let kind = base.get_entity().entity_type;
    let name = if kind.resource_name.contains(':') {
        kind.resource_name
    } else {
        VANILLA_IDS
            .get(usize::from(kind.id))
            .filter(|key| !key.is_empty())
            .map_or(kind.resource_name, String::as_str)
    };
    Str::new(name.as_bytes())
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
        // hurtMarked: a player's own client gets the motion too.
        entity.mark_hurt();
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
    let owner = runtime.blocks.get(&block.id.as_u16())?.owner;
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
        let owner = runtime.blocks.get(&block.id.as_u16())?.owner;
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

/// The owning mod's modifier for a direct melee strike with this item.
pub fn melee_damage_callback(item: u16) -> Option<abi::MeleeDamageFn> {
    let runtime = RUNTIME.get()?;
    runtime
        .melee_damage
        .get(runtime.item_owners.get(&item)?)
        .copied()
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
        .get(runtime.item_owners.get(&item)?)
        .copied()
}

pub fn pre_use_living_callbacks() -> impl Iterator<Item = abi::UseMobFn> {
    RUNTIME
        .get()
        .into_iter()
        .flat_map(|runtime| runtime.pre_use_living.values().copied())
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
        .get(runtime.item_owners.get(&item)?)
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
        .get(&original.item.id)
        .and_then(|owner| runtime.block_item_placed.get(owner))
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
        .get(runtime.item_owners.get(&item)?)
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

pub unsafe extern "C" fn item_use_animation(reg: Reg, item: Str, ticks: u16) -> i32 {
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
    definition.use_animation = Some(ticks);
    code::OK
}

/// For a content item, call its owner. For a vanilla item, call the opt-in interceptors.
pub fn use_on_block_callbacks(item: u16) -> impl Iterator<Item = abi::UseOnBlockFn> {
    let runtime = RUNTIME.get();
    let owner =
        runtime.and_then(|runtime| runtime.use_on_block.get(runtime.item_owners.get(&item)?));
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
        .get(runtime.item_owners.get(&item)?)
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
        return runtime.bonemeal.get(&block.owner).is_some_and(|&callback| {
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
mod tests {
    use moddedmc_api::abi::{Sink, Str};
    use pumpkin_data::Block;

    use super::{block_item, describe_state, state};

    #[test]
    fn overlay_index_follows_replacement_and_chunk_unload() {
        use pumpkin_util::math::{position::BlockPos, vector3::Vector3};

        let mut world = super::WorldState::default();
        let plain = Block::STONE.default_state.id;
        let rendered = Block::DIRT.default_state.id;
        let pos = BlockPos(Vector3::new(-1, -40, -16));
        let other_chunk = BlockPos(Vector3::new(15, -40, -16));
        let other_height = BlockPos(Vector3::new(-1, 216, -16));

        world.track_block(pos, rendered, true);
        world.track_block(other_chunk, rendered, true);
        world.track_block(other_height, plain, false);
        assert_eq!(world.overlay_blocks.get(&pos), Some(&rendered));
        assert!(!world.overlay_blocks.contains_key(&other_height));

        world.track_block(pos, plain, false);
        assert_eq!(super::WorldState::block(&world.blocks, pos), Some(plain));
        assert!(!world.overlay_blocks.contains_key(&pos));

        world.track_block(pos, rendered, true);
        world.rotation.insert(pos, (1, 32.0));
        world.animations.insert(pos, String::from("opening"));
        world.unload_chunk(pos.chunk_position());
        assert_eq!(super::WorldState::block(&world.blocks, pos), None);
        assert_eq!(super::WorldState::block(&world.blocks, other_height), None);
        assert!(!world.overlay_blocks.contains_key(&pos));
        assert!(!world.rotation.contains_key(&pos));
        assert!(!world.animations.contains_key(&pos));
        assert_eq!(
            super::WorldState::block(&world.blocks, other_chunk),
            Some(rendered)
        );
        assert_eq!(world.overlay_blocks.get(&other_chunk), Some(&rendered));

        assert_eq!(world.remove_block(other_chunk), Some(rendered));
        assert!(world.overlay_blocks.is_empty());
        assert!(world.blocks.is_empty());
    }

    #[test]
    fn active_entity_tick_end_requires_a_completed_simulation_tick() {
        let clock = super::ActiveEntityTickClock::default();
        assert_eq!(clock.finish(19), None);
        *crate::lock(&clock.0) = Some(19);
        assert_eq!(clock.finish(19), None);
        *crate::lock(&clock.0) = Some(19);
        assert_eq!(clock.finish(20), Some(20));
        assert_eq!(clock.finish(20), None);
        *crate::lock(&clock.0) = Some(20);
        assert_eq!(clock.finish(21), Some(21));
    }

    #[test]
    fn active_entity_tick_end_rechecks_loaded_incarnation() -> std::io::Result<()> {
        let result = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "content::tests::active_entity_tick_end_rechecks_loaded_incarnation_child",
                "--nocapture",
            ])
            .output()?;
        assert!(result.status.success(), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
        Ok(())
    }

    fn install_active_entity_fixture(
        root: &std::path::Path,
        id: &str,
    ) -> Result<super::BlockStateId, Box<dyn std::error::Error>> {
        use pumpkin_data::{
            content::{BlockDefinition, Registry, StateDefinition, StatePredicates},
            item::Item,
        };

        let definition = BlockDefinition {
            name: id.into(),
            display_name: "Active entity".into(),
            entity: Some(id.into()),
            experience: None,
            item_carrier: &Item::STONE,
            item_components: vec![],
            material: None,
            fire: None,
            item_alias: None,
            states: vec![StateDefinition {
                properties: std::sync::Arc::default(),
                physical: Block::STONE.default_state,
                luminance: None,
                face_support: None,
                predicates: StatePredicates::default(),
                water_fill: None,
                random_ticks: false,
                carrier: Block::NOTE_BLOCK.default_state.id,
                carrier_replacement: None,
                shape: vec![],
                connections: None,
            }],
        };
        let registry = Registry::open(&root.join("registry.dat"), &[definition], &[])?;
        let state = registry
            .block(id)
            .ok_or("missing test block")?
            .default_state
            .id;
        registry.install()?;
        Ok(state)
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "isolated content registry for active entity tick-end regression"]
    async fn active_entity_tick_end_rechecks_loaded_incarnation_child()
    -> Result<(), Box<dyn std::error::Error>> {
        use super::{
            BlockEntity, ContentBlockEntity, active_content_entities, live_active_content_state,
        };
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{data::VanillaData, server::Server};
        use pumpkin_util::math::position::BlockPos;
        use pumpkin_world::chunk::ChunkData;
        use std::sync::Arc;

        const ID: &str = "test:active_entity";
        let root = std::env::temp_dir().join(format!("mmc-active-entity-{}", uuid::Uuid::new_v4()));
        let state = install_active_entity_fixture(&root, ID)?;
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server
            .worlds
            .load()
            .first()
            .cloned()
            .ok_or("missing world")?;
        let pos = BlockPos::new(8, 65, 8);
        let chunk_pos = pos.chunk_position();
        let chunk = ChunkData::empty_sync(0, 0);
        chunk.set_block_absolute_y(8, 65, 8, state);
        world.level.loaded_chunks.insert(chunk_pos, chunk.clone());
        let entity = Arc::new(ContentBlockEntity::new(ID, pos));
        world
            .block_entities
            .entry(chunk_pos)
            .or_default()
            .insert(pos, entity.clone());
        let types = std::iter::once(ID.to_owned()).collect();
        assert!(active_content_entities(&world, &types).is_empty());

        *crate::write(&world.active_chunks) = Arc::new(std::iter::once(chunk_pos).collect());
        assert!(active_content_entities(&world, &super::HashSet::new()).is_empty());
        let candidates = active_content_entities(&world, &types);
        let [(position, candidate)] = candidates.as_slice() else {
            return Err("expected exactly one active content entity".into());
        };
        assert_eq!(*position, pos);
        assert_eq!(
            live_active_content_state(&world, pos, candidate),
            Some((state, entity.incarnation()))
        );
        let replacement = Arc::new(ContentBlockEntity::new(ID, pos));
        world
            .block_entities
            .entry(chunk_pos)
            .or_default()
            .insert(pos, replacement.clone());
        assert_eq!(live_active_content_state(&world, pos, candidate), None);
        let replacement: Arc<dyn BlockEntity> = replacement;
        chunk.set_block_absolute_y(8, 65, 8, Block::STONE.default_state.id);
        assert_eq!(live_active_content_state(&world, pos, &replacement), None);
        chunk.set_block_absolute_y(8, 65, 8, state);
        *crate::write(&world.active_chunks) = Arc::default();
        assert_eq!(live_active_content_state(&world, pos, &replacement), None);
        *crate::write(&world.active_chunks) = Arc::new(std::iter::once(chunk_pos).collect());
        world.level.loaded_chunks.remove(&chunk_pos);
        assert_eq!(live_active_content_state(&world, pos, &replacement), None);

        server.shutdown().await;
        drop(world);
        drop(server);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn comparator_output_reads_live_world() -> std::io::Result<()> {
        let result = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "content::tests::comparator_output_reads_live_world_child",
                "--nocapture",
            ])
            .output()?;
        assert!(result.status.success(), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
        Ok(())
    }

    fn install_live_comparator_fixture(
        root: &std::path::Path,
    ) -> Result<&'static Block, Box<dyn std::error::Error>> {
        use moddedmc_api::abi::{Pos, WorldRef};
        use pumpkin_core::block::registry::install_content_behaviour;
        use pumpkin_data::{
            BlockDirection,
            content::{BlockDefinition, Registry, StateDefinition},
            item::Item,
        };
        use std::sync::Arc;

        unsafe extern "C" fn output(raw: WorldRef, pos: Pos, state: u32) -> u8 {
            // SAFETY: host borrows the live world for this query.
            let Some(world) = (unsafe { super::world(raw) }) else {
                return 0;
            };
            let pos = super::block_pos(pos);
            if world
                .get_block_state_id_if_loaded(&pos)
                .map(pumpkin_data::BlockStateId::as_u32)
                != Some(state)
            {
                return 0;
            }
            let below = pos.offset(BlockDirection::Down.to_offset());
            if world.get_block_state_id_if_loaded(&below)
                == Some(Block::GOLD_BLOCK.default_state.id)
            {
                12
            } else {
                3
            }
        }

        let definition = BlockDefinition {
            name: "test:live_output".into(),
            display_name: "Live output".into(),
            entity: None,
            item_carrier: &Item::STONE,
            item_components: vec![],
            material: None,
            fire: None,
            experience: None,
            item_alias: None,
            states: vec![StateDefinition {
                properties: std::sync::Arc::default(),
                physical: Block::STONE.default_state,
                luminance: None,
                face_support: None,
                predicates: pumpkin_data::content::StatePredicates::default(),
                water_fill: None,
                random_ticks: false,
                carrier: Block::NOTE_BLOCK.default_state.id,
                carrier_replacement: None,
                shape: vec![],
                connections: None,
            }],
        };
        let registry = Registry::open_with_comparator_outputs(
            &root.join("registry.dat"),
            &[definition],
            &[],
            |_, _| Some(0),
        )?;
        let block = registry
            .block("test:live_output")
            .ok_or("missing test block")?;
        registry.install()?;
        let mut runtime = super::Runtime::default();
        runtime.blocks.insert(
            block.id.as_u16(),
            super::RuntimeBlock {
                comparator_output: Some(output),
                ..Default::default()
            },
        );
        assert!(super::RUNTIME.set(runtime).is_ok());
        assert!(install_content_behaviour(Arc::new(super::Behaviour)));
        Ok(block)
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "isolated content registry for comparator regression"]
    async fn comparator_output_reads_live_world_child() -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{data::VanillaData, server::Server};
        use pumpkin_data::BlockDirection;
        use pumpkin_util::math::{position::BlockPos, vector2::Vector2};
        use pumpkin_world::{chunk::ChunkData, world::BlockFlags};
        use std::ptr;

        let root = std::env::temp_dir().join(format!("mmc-comparator-{}", uuid::Uuid::new_v4()));
        let block = install_live_comparator_fixture(&root)?;
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        assert!(crate::native::SERVER.set(server.clone()).is_ok());
        let world = server.worlds.load().first().cloned().ok_or("No world")?;
        let chunk = ChunkData::empty_sync(0, 0);
        let pos = BlockPos::new(8, 65, 8);
        let below = BlockPos::new(8, 64, 8);
        chunk.set_block_absolute_y(8, 65, 8, block.default_state.id);
        chunk.set_block_absolute_y(8, 64, 8, Block::STONE.default_state.id);
        world.level.loaded_chunks.insert(Vector2::new(0, 0), chunk);
        let query = || {
            let (block, state) = world.get_block_and_state(&pos);
            assert!(state.has_analog_output_signal());
            world
                .block_registry
                .get_pumpkin_block(block.id)
                .and_then(|behaviour| {
                    behaviour.get_comparator_output(super::GetComparatorOutputArgs {
                        world: &world,
                        block,
                        state,
                        position: &pos,
                        direction: BlockDirection::North,
                    })
                })
        };
        assert_eq!(query(), Some(3));
        world.set_block_state(
            &below,
            Block::GOLD_BLOCK.default_state.id,
            BlockFlags::FORCE_STATE,
        );
        // SAFETY: the world is live and the position is loaded.
        let notified = unsafe {
            super::update_comparator_output(
                ptr::from_ref(world.as_ref()).cast(),
                super::abi_pos(pos),
            )
        };
        assert!(notified);
        assert_eq!(query(), Some(12));
        server.shutdown().await;
        drop(world);
        drop(server);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn hopper_minecart_extracts_only_bottom_face_slot() -> std::io::Result<()> {
        // The content registry and its behaviour are process-wide and cannot be reset.
        let result = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "content::tests::hopper_minecart_extracts_only_bottom_face_slot_child",
                "--nocapture",
            ])
            .output()?;
        assert!(result.status.success(), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "isolated content registry for hopper minecart regression"]
    #[allow(clippy::too_many_lines)]
    async fn hopper_minecart_extracts_only_bottom_face_slot_child()
    -> Result<(), Box<dyn std::error::Error>> {
        use moddedmc_api::abi::{Pos, WorldRef};
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{
            block::registry::install_content_behaviour,
            data::VanillaData,
            entity::{
                EntityBase,
                vehicle::minecart::{AbstractMinecart, MinecartType},
            },
            server::Server,
        };
        use pumpkin_data::{
            BlockDirection,
            content::{BlockDefinition, Registry, StateDefinition},
            item::Item,
            item_stack::ItemStack,
        };
        use pumpkin_nbt::Nbt;
        use pumpkin_util::math::{position::BlockPos, vector2::Vector2, vector3::Vector3};
        use pumpkin_world::chunk::ChunkData;
        use std::sync::{Arc, Mutex};

        static COUNTS: Mutex<[u8; 2]> = Mutex::new([2, 1]);
        unsafe extern "C" fn take(
            _: WorldRef,
            _: Pos,
            _: u32,
            face: u8,
            slot: u32,
            expected: Str,
            out: Sink,
        ) -> bool {
            // The first slot is accessible from the top, the second from the bottom.
            let item = match (face, slot) {
                (face, 0) if face == BlockDirection::Up.to_index() => &Item::IRON_INGOT,
                (face, 1) if face == BlockDirection::Down.to_index() => &Item::GOLD_INGOT,
                _ => return false,
            };
            let mut counts = COUNTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if counts[slot as usize] == 0 {
                return false;
            }
            let stack = ItemStack::new(1, item);
            let Some(saved) = stack.to_nbt() else {
                return false;
            };
            let bytes = Nbt::from(saved).write_canonical();
            if expected.len != 0 {
                let Some(expected) = crate::stacks::read_stack(expected) else {
                    return false;
                };
                if expected.item_count != 1 || !expected.are_items_and_components_equal(&stack) {
                    return false;
                }
                counts[slot as usize] -= 1;
            }
            // SAFETY: the host sink copies the saved stack before returning.
            unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
            true
        }

        let root = std::env::temp_dir().join(format!("mmc-cart-output-{}", uuid::Uuid::new_v4()));
        let definition = BlockDefinition {
            name: "test:sided_output".into(),
            display_name: "Sided output".into(),
            entity: None,
            item_carrier: &Item::STONE,
            item_alias: None,
            item_components: vec![],
            material: None,
            fire: None,
            experience: None,
            states: vec![StateDefinition {
                properties: std::sync::Arc::default(),
                physical: Block::STONE.default_state,
                luminance: None,
                face_support: None,
                connections: None,
                predicates: pumpkin_data::content::StatePredicates::default(),
                water_fill: None,
                random_ticks: false,
                carrier: Block::NOTE_BLOCK.default_state.id,
                carrier_replacement: None,
                shape: vec![],
            }],
        };
        let registry = Registry::open(&root.join("registry.dat"), &[definition], &[])?;
        let block = registry
            .block("test:sided_output")
            .ok_or("missing test block")?;
        registry.install()?;
        let mut runtime = super::Runtime::default();
        runtime.blocks.insert(
            block.id.as_u16(),
            super::RuntimeBlock {
                item_output: Some((2, take)),
                ..Default::default()
            },
        );
        assert!(super::RUNTIME.set(runtime).is_ok());
        assert!(install_content_behaviour(Arc::new(super::Behaviour)));

        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server.worlds.load().first().cloned().ok_or("No world")?;
        let chunk = ChunkData::empty_sync(0, 0);
        chunk.set_block_absolute_y(8, 63, 8, Block::STONE.default_state.id);
        chunk.set_block_absolute_y(8, 64, 8, Block::RAIL.default_state.id);
        chunk.set_block_absolute_y(8, 65, 8, block.default_state.id);
        world.level.loaded_chunks.insert(Vector2::new(0, 0), chunk);
        assert_eq!(
            world.get_block_state_id(&BlockPos::new(8, 65, 8)),
            block.default_state.id
        );
        let cart = Arc::new(AbstractMinecart::new(
            world.clone(),
            Vector3::new(8.5, 64.1, 8.5),
            MinecartType::Hopper,
        ));
        let inventory = cart
            .get_container_inventory()
            .ok_or("missing minecart inventory")?;
        super::lock(&world.forced_chunks).insert(Vector2::new(0, 0));
        assert!(world.spawn_entity(cart.clone()));
        world.tick(&server);
        assert_eq!(inventory.get_stack(0).item, &Item::GOLD_INGOT);
        assert_eq!(inventory.get_stack(0).item_count, 1);
        world.tick(&server);
        assert_eq!(inventory.get_stack(0).item_count, 1);
        assert!((1..inventory.size()).all(|slot| inventory.get_stack(slot).is_empty()));
        assert_eq!(
            *COUNTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            [2, 0]
        );
        drop(inventory);
        drop(cart);
        server.shutdown().await;
        drop(world);
        drop(server);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    #[allow(clippy::too_many_lines)]
    async fn entity_break_honors_veto_and_exact_state() -> Result<(), Box<dyn std::error::Error>> {
        use moddedmc_api::abi::Pos;
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{
            data::VanillaData,
            entity::{Entity, EntityBase, living::LivingEntity},
            plugin::{
                BoxFuture, EventPriority, EventRwHandler,
                api::events::entity::entity_change_block::EntityChangeBlockEvent,
            },
            server::Server,
        };
        use pumpkin_data::{BlockStateId, entity::EntityType};
        use pumpkin_util::math::{vector2::Vector2, vector3::Vector3};
        use pumpkin_world::{chunk::ChunkData, world::BlockFlags};
        use std::{ptr, sync::Arc};
        use uuid::Uuid;

        struct Gate(i32);
        impl EventRwHandler<EntityChangeBlockEvent> for Gate {
            fn handle<'a>(
                &'a self,
                server: &'a Arc<Server>,
                event: &'a mut EntityChangeBlockEvent,
            ) -> BoxFuture<'a, ()> {
                Box::pin(async move {
                    assert_eq!(event.entity_id, self.0);
                    assert_eq!(event.new_block, "minecraft:air");
                    match event.block_pos.0.x {
                        8 => event.cancelled = true,
                        9 => {
                            server.worlds.load()[0].set_block_state(
                                &event.block_pos,
                                Block::GLASS.default_state.id,
                                BlockFlags::FORCE_STATE,
                            );
                        }
                        _ => {}
                    }
                })
            }
        }
        let root = std::env::temp_dir().join(format!("mmc-entity-break-{}", Uuid::new_v4()));
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server.worlds.load().first().cloned().ok_or("No world")?;
        let chunk = ChunkData::empty_sync(0, 0);
        let stone = Block::STONE.default_state.id;
        for x in 8..=10 {
            chunk.set_block_absolute_y(x, 64, 8, stone);
        }
        world.level.loaded_chunks.insert(Vector2::new(0, 0), chunk);
        let actor = LivingEntity::new(Entity::new(
            world.clone(),
            Vector3::new(8.5, 65.0, 8.5),
            &EntityType::ZOMBIE,
        ));
        server
            .plugin_manager
            .register_blocking::<EntityChangeBlockEvent, _>(
                Arc::new(Gate(actor.get_entity().entity_id)),
                EventPriority::Normal,
                None,
            );
        let source: &dyn EntityBase = &actor;
        let raw = ptr::from_ref(world.as_ref()).cast();
        for (x, result, state) in [
            (8, 0, stone),
            (9, 0, Block::GLASS.default_state.id),
            (10, 1, BlockStateId::AIR),
        ] {
            let pos = Pos { x, y: 64, z: 8 };
            assert_eq!(
                // SAFETY: both handles remain live throughout the synchronous break.
                unsafe {
                    super::break_block_as_entity(
                        raw,
                        ptr::from_ref(&source).cast(),
                        pos,
                        stone.as_u32(),
                        false,
                    )
                },
                result
            );
            assert_eq!(
                world.get_block_state_id_if_loaded(&super::block_pos(pos)),
                Some(state)
            );
        }
        let place = |x, expected: BlockStateId, next: BlockStateId| {
            // SAFETY: the entity and world handles outlive each synchronous write.
            unsafe {
                super::replace_for_entity(
                    raw,
                    ptr::from_ref(&source).cast(),
                    Pos { x, y: 64, z: 8 },
                    expected.as_u32(),
                    next.as_u32(),
                    false,
                )
            }
        };
        assert!(!place(8, stone, BlockStateId::AIR));
        assert!(place(10, BlockStateId::AIR, stone));
        assert_eq!(
            world.get_block_state_id_if_loaded(&super::block_pos(Pos { x: 10, y: 64, z: 8 })),
            Some(stone)
        );
        assert!(!place(10, BlockStateId::AIR, Block::GLASS.default_state.id));
        assert!(!place(30, BlockStateId::AIR, stone));

        drop(actor);
        server.shutdown().await;
        drop(world);
        drop(server);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn entity_collision_queries_use_native_state() -> std::io::Result<()> {
        use pumpkin_config::world::LevelConfig;
        use pumpkin_core::{
            block::registry::default_registry,
            entity::{Entity, EntityBase, living::LivingEntity},
            world::World,
        };
        use pumpkin_data::{dimension::Dimension, entity::EntityType};
        use pumpkin_util::{
            math::{vector2::Vector2, vector3::Vector3},
            world_seed::Seed,
        };
        use pumpkin_world::{chunk::ChunkData, level::Level, world_info::LevelData};
        use std::sync::{Arc, Weak, atomic::Ordering};

        let folder =
            std::env::temp_dir().join(format!("moddedmc-collision-{}", uuid::Uuid::new_v4()));
        let dimension = Dimension::OVERWORLD.clone();
        let world = World::load(
            Level::from_root_folder(
                &LevelConfig::default(),
                folder.clone(),
                0,
                dimension.clone(),
            ),
            Arc::new(Arc::new(LevelData::default(Seed(0))).into()),
            dimension,
            default_registry(),
            Weak::new(),
        );
        let chunk = ChunkData::empty_sync(0, 0);
        chunk.set_block_absolute_y(8, 65, 8, Block::STONE.default_state.id);
        world.level.loaded_chunks.insert(Vector2::new(0, 0), chunk);
        let mob = LivingEntity::new(Entity::new(
            world.clone(),
            Vector3::new(8.5, 64.0, 8.5),
            &EntityType::ZOMBIE,
        ));
        let base: &dyn EntityBase = &mob;
        let raw = std::ptr::from_ref(&base).cast();
        let native = base.get_entity();
        let query = |entity| {
            // SAFETY: the borrowed entity remains live and null denotes no entity.
            unsafe {
                [
                    (super::ENTITIES.entity_horizontal_collision)(entity),
                    (super::ENTITIES.entity_in_wall)(entity),
                ]
            }
        };
        assert_eq!(query(std::ptr::null()), [-1, -1]);
        assert_eq!(query(raw), [0, 1]);
        native.horizontal_collision.store(true, Ordering::Relaxed);
        native.no_physics.store(true, Ordering::Relaxed);
        assert_eq!(query(raw), [1, 0]);
        drop(mob);
        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(folder)
    }

    #[tokio::test]
    async fn native_mob_world_queries() -> std::io::Result<()> {
        use moddedmc_api::abi::Pos;
        use pumpkin_config::world::LevelConfig;
        use pumpkin_core::{
            block::registry::default_registry,
            entity::{Entity, EntityBase, living::LivingEntity, r#type::from_type},
            world::World,
        };
        use pumpkin_data::{
            BlockStateId,
            dimension::Dimension,
            entity::{EntityPose, EntityType},
        };
        use pumpkin_util::{
            Difficulty,
            math::{vector2::Vector2, vector3::Vector3},
            world_seed::Seed,
        };
        use pumpkin_world::{chunk::ChunkData, level::Level, world_info::LevelData};
        use std::sync::{Arc, Weak};

        let folder =
            std::env::temp_dir().join(format!("moddedmc-solid-render-{}", uuid::Uuid::new_v4()));
        let dimension = Dimension::OVERWORLD.clone();
        let mut level_data = LevelData::default(Seed(0));
        level_data.difficulty = Difficulty::Hard;
        let world = World::load(
            Level::from_root_folder(
                &LevelConfig::default(),
                folder.clone(),
                0,
                dimension.clone(),
            ),
            Arc::new(Arc::new(level_data).into()),
            dimension,
            default_registry(),
            Weak::new(),
        );
        let chunk = ChunkData::empty_sync(0, 0);
        chunk.set_block_absolute_y(8, 64, 8, Block::STONE.default_state.id);
        chunk.set_block_absolute_y(9, 64, 8, Block::GLASS.default_state.id);
        chunk.set_block_absolute_y(10, 64, 8, BlockStateId::AIR);
        world.level.loaded_chunks.insert(Vector2::new(0, 0), chunk);
        let raw = std::ptr::from_ref(world.as_ref()).cast();
        // SAFETY: the world stays alive for these synchronous queries.
        let query = |x| unsafe { super::block_solid_render(raw, Pos { x, y: 64, z: 8 }) };
        assert_eq!([8, 9, 10, 32].map(query), [1, 0, 0, -1]);
        // SAFETY: the world stays alive and null denotes an unavailable handle.
        unsafe {
            assert_eq!((super::WORLD.difficulty)(raw), 3);
            assert_eq!((super::WORLD.sea_level)(raw), 63);
            assert_eq!((super::WORLD.difficulty)(std::ptr::null()), -1);
            assert_eq!((super::WORLD.sea_level)(std::ptr::null()), i32::MIN);
        };
        // SAFETY: the world stays alive for these synchronous queries.
        let query = |x| unsafe { (super::WORLD.block_can_occlude)(raw, Pos { x, y: 64, z: 8 }) };
        assert_eq!([8, 9, 10, 32].map(query), [1, 0, 0, -1]);
        for (kind, expected) in [(&EntityType::SPIDER, 1), (&EntityType::ZOMBIE, 0)] {
            let mob = LivingEntity::new(Entity::new(
                world.clone(),
                Vector3::new(8.5, 64.0, 8.5),
                kind,
            ));
            let base: &dyn EntityBase = &mob;
            // SAFETY: the entity is borrowed for the query.
            let arthropod =
                unsafe { (super::ENTITIES.is_arthropod)(std::ptr::from_ref(&base).cast()) };
            assert_eq!(arthropod, expected);
        }
        for (kind, animal, enemy) in [
            (&EntityType::COW, 1, 0),
            (&EntityType::VILLAGER, 0, 0),
            (&EntityType::ZOMBIE, 0, 1),
            (&EntityType::GHAST, 0, 1),
        ] {
            let actor = from_type(
                kind,
                Vector3::new(8.5, 64.0, 8.5),
                &world,
                uuid::Uuid::new_v4(),
            );
            let base = actor.as_ref();
            let raw = std::ptr::from_ref(&base).cast();
            // SAFETY: raw borrows the actor and its trait-object slot for these calls.
            unsafe {
                assert_eq!((super::ENTITIES.is_animal)(raw), animal);
                assert_eq!((super::ENTITIES.is_enemy)(raw), enemy);
                base.get_entity().set_sneaking(true);
                assert_eq!((super::ENTITIES.is_crouching)(raw), 0);
                base.get_entity().set_sneaking(false);
                base.get_entity().set_pose(EntityPose::Crouching);
                assert_eq!((super::ENTITIES.is_crouching)(raw), 1);
            }
        }
        // SAFETY: null denotes an unavailable handle.
        let unavailable = unsafe { (super::ENTITIES.is_arthropod)(std::ptr::null()) };
        assert_eq!(unavailable, -1);
        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(folder)
    }

    fn survival_fixture()
    -> impl pumpkin_core::block::BlockBehaviour + pumpkin_core::block::BlockMetadata {
        use moddedmc_api::abi::{Pos, WorldRef};
        use pumpkin_core::block::{BlockBehaviour, BlockMetadata, GetStateForNeighborUpdateArgs};
        use pumpkin_data::{BlockId, BlockStateId};
        use pumpkin_util::math::position::BlockPos;

        struct SupportedFlower;
        impl BlockMetadata for SupportedFlower {
            fn ids() -> Box<[BlockId]> {
                [Block::DANDELION.id].into()
            }
        }
        unsafe extern "C" fn survives(raw: WorldRef, pos: Pos, state: u32) -> bool {
            // SAFETY: the adapter borrows a live world for the callback.
            let Some(world) = (unsafe { super::world(raw) }) else {
                return false;
            };
            state == Block::DANDELION.default_state.id.as_u32()
                && world.get_block_state_id_if_loaded(&BlockPos::new(pos.x, pos.y - 1, pos.z))
                    == Some(Block::DIRT.default_state.id)
        }
        impl BlockBehaviour for SupportedFlower {
            fn can_place_at(&self, args: super::CanPlaceAtArgs<'_>) -> bool {
                args.world.is_some_and(|world| {
                    super::native_survives(world, *args.position, args.state.id, Some(survives))
                })
            }
            fn get_state_for_neighbor_update(
                &self,
                args: GetStateForNeighborUpdateArgs<'_>,
            ) -> BlockStateId {
                if super::native_survives(args.world, *args.position, args.state_id, Some(survives))
                {
                    args.state_id
                } else {
                    BlockStateId::AIR
                }
            }
        }
        SupportedFlower
    }

    #[tokio::test]
    async fn native_survival_rejects_unsupported_candidate_and_breaks_with_loot()
    -> std::io::Result<()> {
        use pumpkin_config::world::LevelConfig;
        use pumpkin_core::{
            block::registry::default_registry, entity::item::ItemEntity, world::World,
        };
        use pumpkin_data::{BlockStateId, dimension::Dimension, item::Item};
        use pumpkin_util::{
            math::{position::BlockPos, vector2::Vector2},
            world_seed::Seed,
        };
        use pumpkin_world::{
            chunk::ChunkData, level::Level, world::BlockFlags, world_info::LevelData,
        };
        use std::sync::{Arc, Weak};
        let folder =
            std::env::temp_dir().join(format!("moddedmc-survival-{}", uuid::Uuid::new_v4()));
        let dimension = Dimension::OVERWORLD.clone();
        let mut registry = default_registry();
        Arc::get_mut(&mut registry)
            .ok_or_else(|| std::io::Error::other("test registry shared"))?
            .register(survival_fixture());
        let world = World::load(
            Level::from_root_folder(
                &LevelConfig::default(),
                folder.clone(),
                0,
                dimension.clone(),
            ),
            Arc::new(Arc::new(LevelData::default(Seed(0))).into()),
            dimension,
            registry,
            Weak::new(),
        );
        world
            .level
            .loaded_chunks
            .insert(Vector2::new(0, 0), ChunkData::empty_sync(0, 0));
        let pos = BlockPos::new(8, 64, 8);
        let below = pos.down();
        let flower = Block::DANDELION.default_state.id;
        let candidate = || {
            super::candidate_survives(
                &world.block_registry,
                Some(&world),
                world.as_ref(),
                &pos,
                flower,
            )
        };
        assert!(!candidate());
        assert_eq!(
            world.get_block_state_id_if_loaded(&pos),
            Some(BlockStateId::AIR)
        );
        world.set_block_state(&below, Block::DIRT.default_state.id, BlockFlags::NOTIFY_ALL);
        assert!(candidate());
        world.set_block_state(&pos, flower, BlockFlags::NOTIFY_ALL);
        assert_eq!(world.get_block_state_id_if_loaded(&pos), Some(flower));
        world.set_block_state(&below, BlockStateId::AIR, BlockFlags::NOTIFY_ALL);
        assert_eq!(
            world.get_block_state_id_if_loaded(&pos),
            Some(BlockStateId::AIR)
        );
        let drops: usize = world
            .entities
            .load()
            .iter()
            .filter_map(|entity| entity.cast_any().downcast_ref::<ItemEntity>())
            .map(|entity| {
                let stack = entity
                    .get_item_stack()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if stack.item == &Item::DANDELION {
                    usize::from(stack.item_count)
                } else {
                    0
                }
            })
            .sum();
        assert_eq!(drops, 1);
        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(folder)
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn native_neighbor_shape_breaks_unsupported_block_with_loot() -> std::io::Result<()> {
        use moddedmc_api::abi::NeighborShape;
        use pumpkin_config::world::LevelConfig;
        use pumpkin_core::{
            block::{
                BlockBehaviour, BlockMetadata, GetStateForNeighborUpdateArgs,
                registry::default_registry,
            },
            entity::item::ItemEntity,
            world::World,
        };
        use pumpkin_data::{
            BlockDirection, BlockId, BlockStateId, dimension::Dimension, item::Item,
        };
        use pumpkin_util::{
            math::{position::BlockPos, vector2::Vector2},
            world_seed::Seed,
        };
        use pumpkin_world::{
            chunk::ChunkData, level::Level, world::BlockFlags, world_info::LevelData,
        };
        use std::sync::{Arc, Weak};

        // Exercise the native adapter through Pumpkin's real neighbor cascade using
        // a vanilla flower's deterministic loot table and a local block registry.
        struct SupportedFlower;
        impl BlockMetadata for SupportedFlower {
            fn ids() -> Box<[BlockId]> {
                [Block::DANDELION.id].into()
            }
        }
        unsafe extern "C" fn shape(query: *const NeighborShape) -> u32 {
            // SAFETY: the adapter passes a live query for this call.
            let query = unsafe { &*query };
            if query.direction == BlockDirection::Down as u8
                && query.neighbor_state == BlockStateId::AIR.as_u32()
                && query.neighbor_position.y == query.position.y - 1
            {
                BlockStateId::AIR.as_u32()
            } else {
                query.state
            }
        }
        impl BlockBehaviour for SupportedFlower {
            fn get_state_for_neighbor_update(
                &self,
                args: GetStateForNeighborUpdateArgs<'_>,
            ) -> BlockStateId {
                super::native_neighbor_shape(&args, shape).unwrap_or(args.state_id)
            }
        }

        let folder =
            std::env::temp_dir().join(format!("moddedmc-neighbor-{}", uuid::Uuid::new_v4()));
        let dimension = Dimension::OVERWORLD.clone();
        let mut registry = default_registry();
        Arc::get_mut(&mut registry)
            .ok_or_else(|| std::io::Error::other("test registry shared"))?
            .register(SupportedFlower);
        let world = World::load(
            Level::from_root_folder(
                &LevelConfig::default(),
                folder.clone(),
                0,
                dimension.clone(),
            ),
            Arc::new(Arc::new(LevelData::default(Seed(0))).into()),
            dimension,
            registry,
            Weak::new(),
        );
        let chunk = ChunkData::empty_sync(0, 0);
        let flower = Block::DANDELION.default_state.id;
        let support = Block::DIRT.default_state.id;
        chunk.set_block_absolute_y(8, 64, 8, flower);
        chunk.set_block_absolute_y(8, 63, 8, support);
        world.level.loaded_chunks.insert(Vector2::new(0, 0), chunk);
        let pos = BlockPos::new(8, 64, 8);
        let below = BlockPos::new(8, 63, 8);
        world.replace_with_state_for_neighbor_update(
            &pos,
            BlockDirection::Down,
            BlockFlags::NOTIFY_ALL,
        );
        assert_eq!(world.get_block_state_id_if_loaded(&pos), Some(flower));
        assert!(world.entities.load().is_empty());

        world.set_block_state(&below, BlockStateId::AIR, BlockFlags::NOTIFY_ALL);
        assert_eq!(
            world.get_block_state_id_if_loaded(&pos),
            Some(BlockStateId::AIR)
        );
        let drops: usize = world
            .entities
            .load()
            .iter()
            .filter_map(|entity| entity.cast_any().downcast_ref::<ItemEntity>())
            .map(|entity| {
                let stack = entity
                    .get_item_stack()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if stack.item == &Item::DANDELION {
                    usize::from(stack.item_count)
                } else {
                    0
                }
            })
            .sum();
        assert_eq!(drops, 1);
        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(folder)
    }

    #[test]
    fn content_block_loot_replaces_the_original_only_with_a_valid_batch() -> Result<(), &'static str>
    {
        use super::replace_content_drop;
        use moddedmc_api::abi::{Pos, WorldRef};
        use pumpkin_data::{item::Item, item_stack::ItemStack};
        use pumpkin_nbt::Nbt;
        use std::ptr;

        unsafe extern "C" fn batch(
            _: WorldRef,
            _: Pos,
            _: u32,
            entity: Str,
            stack: Str,
            out: Sink,
        ) -> bool {
            for (key, value) in [(0, stack), (1, entity)] {
                // SAFETY: all buffers are owned by the caller for this synchronous test.
                unsafe { (out.put)(out.ctx, key, value) };
            }
            true
        }
        let original = ItemStack::new(1, &Item::BARREL);
        let additional = ItemStack::new(4, &Item::BREAD);
        let saved = Nbt::from(additional.to_nbt().ok_or("missing stack NBT")?).write_canonical();
        let replace = |entity: &[u8]| {
            replace_content_drop(ptr::null(), Pos::default(), 0, entity, &original, batch)
        };
        let drops = replace(&saved).ok_or("valid batch rejected")?;
        assert_eq!(drops.len(), 2);
        assert!(drops[0].are_equal(&original));
        assert!(drops[1].are_equal(&additional));
        assert!(replace(&[]).is_none());
        Ok(())
    }

    #[test]
    fn native_block_loot_preserves_components_and_changes_count() -> Result<(), &'static str> {
        use moddedmc_api::abi::{Pos, WorldRef};
        use pumpkin_data::{
            data_component_impl::CustomDataImpl, item::Item, item_stack::ItemStack,
        };
        use pumpkin_nbt::{Nbt, compound::NbtCompound};

        unsafe extern "C" fn replace(
            _: WorldRef,
            pos: Pos,
            state: u32,
            entity: Str,
            stack: Str,
            out: Sink,
        ) -> u8 {
            // SAFETY: input bytes are borrowed for this callback.
            let (stack, entity) = unsafe { (stack.bytes(), entity.bytes()) };
            let (Some(mut saved), Some(entity)) = (super::read_nbt(stack), super::read_nbt(entity))
            else {
                return 0;
            };
            if pos != (Pos { x: 3, y: 64, z: 5 })
                || state != Block::BARREL.default_state.id.as_u32()
                || entity.get_numeric_int("energy") != Some(150)
                || saved.get_numeric_int("count") != Some(1)
            {
                return 0;
            }
            saved.put_int("count", 3);
            let bytes = Nbt::from(saved).write_canonical();
            // SAFETY: the live host sink copies these bytes.
            unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
            1
        }
        unsafe extern "C" fn discard(_: WorldRef, _: Pos, _: u32, _: Str, _: Str, _: Sink) -> u8 {
            2
        }

        let mut custom = NbtCompound::new();
        custom.put_int("stored_energy", 150);
        let mut stack = ItemStack::new(1, &Item::BARREL);
        stack.set_data_component(CustomDataImpl::new(custom.clone()));
        let mut entity = NbtCompound::new();
        entity.put_int("energy", 150);
        let entity = Nbt::from(entity).write_canonical();
        let pos = Pos { x: 3, y: 64, z: 5 };
        let state = Block::BARREL.default_state.id.as_u32();
        let result = super::transform_native_stack(
            std::ptr::null(),
            pos,
            state,
            &entity,
            stack.clone(),
            [replace as moddedmc_api::abi::NativeBlockLoot],
        )
        .ok_or("replacement missing")?;
        assert_eq!(result.item_count, 3);
        assert_eq!(result.item.id, stack.item.id);
        assert_eq!(
            result
                .get_data_component::<CustomDataImpl>()
                .map(|data| &data.data),
            Some(&custom)
        );
        assert!(
            super::transform_native_stack(
                std::ptr::null(),
                pos,
                state,
                &entity,
                stack,
                [replace as moddedmc_api::abi::NativeBlockLoot, discard],
            )
            .is_none()
        );
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn creative_break_skips_native_block_loot_callback()
    -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{
            block::install_block_loot_transform,
            data::VanillaData,
            entity::player::Player,
            net::{ClientPlatform, GameProfile, PlayerConfig, SimulatedPlayerClient},
            server::Server,
            world::World,
        };
        use pumpkin_data::{BlockStateId, item_stack::ItemStack};
        use pumpkin_nbt::compound::NbtCompound;
        use pumpkin_util::{
            GameMode,
            math::{position::BlockPos, vector2::Vector2},
        };
        use pumpkin_world::{chunk::ChunkData, world::BlockFlags};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        static TARGET: AtomicUsize = AtomicUsize::new(0);
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn hook(
            world: &World,
            _: BlockPos,
            _: BlockStateId,
            _: Option<&NbtCompound>,
            stacks: Vec<ItemStack>,
        ) -> Vec<ItemStack> {
            if std::ptr::from_ref(world) as usize == TARGET.load(Ordering::Relaxed) {
                CALLS.fetch_add(1, Ordering::Relaxed);
            }
            stacks
        }
        assert!(install_block_loot_transform(hook));
        let root = std::env::temp_dir().join(format!("mmc-block-loot-{}", uuid::Uuid::new_v4()));
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                spawn_protection: 0,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server.worlds.load().first().cloned().ok_or("No world")?;
        world
            .level
            .loaded_chunks
            .insert(Vector2::new(0, 0), ChunkData::empty_sync(0, 0));
        TARGET.store(Arc::as_ptr(&world) as usize, Ordering::Relaxed);
        let player = Arc::new(Player::new(
            Arc::new(ClientPlatform::SimulatedPlayer(
                SimulatedPlayerClient::default(),
            )),
            GameProfile {
                id: uuid::Uuid::new_v4(),
                name: "LootTest".into(),
                properties: Arc::new(Vec::new()).into(),
                profile_actions: None,
            },
            PlayerConfig::default(),
            &world,
            GameMode::Survival,
        ));
        let pos = BlockPos::new(3, 64, 3);
        for mode in [GameMode::Survival, GameMode::Creative] {
            player.gamemode.store(mode);
            world.set_block_state(&pos, Block::DIRT.default_state.id, BlockFlags::FORCE_STATE);
            assert!(player.break_block(&pos));
            assert_eq!(CALLS.load(Ordering::Relaxed), 1);
        }
        TARGET.store(0, Ordering::Relaxed);
        drop(player);
        server.shutdown().await;
        drop(world);
        drop(server);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    #[allow(
        clippy::too_many_lines,
        reason = "keep the shared world and native use scenarios together"
    )]
    async fn bonemeal_player_and_dispenser_consume_only_when_handled_or_grown()
    -> Result<(), Box<dyn std::error::Error>> {
        use moddedmc_api::abi::{BonemealFn, EntityRef, Pos, WorldRef};
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{
            block::registry::BlockActionResult,
            data::VanillaData,
            entity::{EntityBase, player::Player},
            item::{
                ItemBehaviour,
                items::bone_meal::{BoneMealItem, install_bonemeal_hook},
            },
            net::{ClientPlatform, GameProfile, PlayerConfig, SimulatedPlayerClient},
            server::Server,
            world::World,
        };
        use pumpkin_data::{BlockDirection, BlockStateId, item::Item, item_stack::ItemStack};
        use pumpkin_util::{
            GameMode,
            math::{position::BlockPos, vector2::Vector2, vector3::Vector3},
        };
        use pumpkin_world::{chunk::ChunkData, world::BlockFlags};
        use std::sync::Arc;

        unsafe extern "C" fn pass(_: WorldRef, _: EntityRef, _: Pos, _: u32) -> bool {
            false
        }
        unsafe extern "C" fn handle(
            world: WorldRef,
            actor: EntityRef,
            pos: Pos,
            state: u32,
        ) -> bool {
            // SAFETY: the host borrows the live world for this callback.
            let Some(world) = (unsafe { super::world(world) }) else {
                return false;
            };
            // SAFETY: the host borrows the optional actor for this callback.
            let actor = unsafe { super::entity(actor) };
            if world.get_block_state_id(&super::block_pos(pos)).as_u32() != state {
                return false;
            }
            match pos.x {
                2 => {
                    actor.and_then(EntityBase::get_player).is_some()
                        && state == Block::STONE.default_state.id.as_u32()
                }
                3 => actor.is_none() && state == Block::STONE.default_state.id.as_u32(),
                6 => actor.is_none() && state == Block::WHEAT.default_state.id.as_u32(),
                _ => false,
            }
        }
        fn hook(
            world: &World,
            actor: Option<&dyn EntityBase>,
            pos: BlockPos,
            state: BlockStateId,
        ) -> bool {
            let callbacks: [BonemealFn; 2] = [pass, handle];
            super::dispatch_bonemeal_callbacks(callbacks.into_iter(), world, actor, pos, state)
        }
        assert!(install_bonemeal_hook(hook));

        let root = std::env::temp_dir().join(format!("mmc-bonemeal-{}", uuid::Uuid::new_v4()));
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server.worlds.load().first().cloned().ok_or("No world")?;
        world
            .level
            .loaded_chunks
            .insert(Vector2::new(0, 0), ChunkData::empty_sync(0, 0));
        let player = Player::new(
            Arc::new(ClientPlatform::SimulatedPlayer(
                SimulatedPlayerClient::default(),
            )),
            GameProfile {
                id: uuid::Uuid::new_v4(),
                name: "BonemealTest".into(),
                properties: Arc::new(Vec::new()).into(),
                profile_actions: None,
            },
            PlayerConfig::default(),
            &world,
            GameMode::Survival,
        );
        for x in [2, 3, 4] {
            world.set_block_state(
                &BlockPos::new(x, 64, 3),
                Block::STONE.default_state.id,
                BlockFlags::FORCE_STATE,
            );
        }
        let player_target = BlockPos::new(2, 64, 3);
        for (mode, expected) in [(GameMode::Survival, 1), (GameMode::Creative, 2)] {
            player.gamemode.store(mode);
            let mut stack = ItemStack::new(2, &Item::BONE_MEAL);
            assert!(matches!(
                BoneMealItem.use_on_block(
                    &mut stack,
                    &player,
                    player_target,
                    BlockDirection::Up,
                    Vector3::new(0.5, 0.5, 0.5),
                    &Block::STONE,
                    &server
                ),
                BlockActionResult::SuccessServer
            ));
            assert_eq!(stack.item_count, expected);
        }
        // The dispenser calls this same native primitive with no actor.
        let mut stack = ItemStack::new(2, &Item::BONE_MEAL);
        assert!(BoneMealItem::grow_crop(
            &mut stack,
            &world,
            &BlockPos::new(3, 64, 3),
            None
        ));
        assert_eq!(stack.item_count, 1);
        assert!(!BoneMealItem::grow_crop(
            &mut stack,
            &world,
            &BlockPos::new(4, 64, 3),
            None
        ));
        assert_eq!(stack.item_count, 1);
        for x in [6, 7] {
            world.set_block_state(
                &BlockPos::new(x, 63, 3),
                Block::FARMLAND.default_state.id,
                BlockFlags::FORCE_STATE,
            );
            world.set_block_state(
                &BlockPos::new(x, 64, 3),
                Block::WHEAT.default_state.id,
                BlockFlags::FORCE_STATE,
            );
        }
        let mut stack = ItemStack::new(2, &Item::BONE_MEAL);
        for (x, should_grow) in [(6, false), (7, true)] {
            let pos = BlockPos::new(x, 64, 3);
            assert!(BoneMealItem::grow_crop(&mut stack, &world, &pos, None));
            assert_eq!(
                world.get_block_state_id(&pos) != Block::WHEAT.default_state.id,
                should_grow
            );
        }
        assert_eq!(stack.item_count, 0);
        drop(player);
        server.shutdown().await;
        drop(world);
        drop(server);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn native_survival_checks_candidate_before_placement() {
        use pumpkin_core::block::registry::default_registry;
        use pumpkin_data::{BlockState, BlockStateId};
        use pumpkin_util::math::position::BlockPos;
        use pumpkin_world::world::BlockAccessor;

        struct Support {
            pos: BlockPos,
            block: &'static Block,
        }
        impl BlockAccessor for Support {
            fn get_block(&self, pos: &BlockPos) -> &'static Block {
                if *pos == self.pos {
                    self.block
                } else {
                    &Block::AIR
                }
            }
            fn get_block_state(&self, pos: &BlockPos) -> &'static BlockState {
                self.get_block(pos).default_state
            }
            fn get_block_state_id(&self, pos: &BlockPos) -> BlockStateId {
                self.get_block_state(pos).id
            }
            fn get_block_and_state(&self, pos: &BlockPos) -> (&'static Block, &'static BlockState) {
                (self.get_block(pos), self.get_block_state(pos))
            }
        }

        let registry = default_registry();
        let target = BlockPos::new(0, 64, 0);
        for (candidate, support, expected) in [
            (&Block::TORCH, &Block::STONE, true),
            (&Block::TORCH, &Block::AIR, false),
            (&Block::OAK_SAPLING, &Block::DIRT, true),
            (&Block::OAK_SAPLING, &Block::STONE, false),
        ] {
            let accessor = Support {
                pos: target.down(),
                block: support,
            };
            assert_eq!(
                super::candidate_survives(
                    &registry,
                    None,
                    &accessor,
                    &target,
                    candidate.default_state.id,
                ),
                expected,
            );
            assert_eq!(accessor.get_block_state_id(&target), BlockStateId::AIR);
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn beacon_registration_survives_registry_reopen() -> std::io::Result<()> {
        use moddedmc_api::abi::code;
        use pumpkin_data::block_properties::{BlockProperties, OakFenceLikeProperties};
        let make = |id: &str, template: &'static Block| super::Registration {
            id: id.into(),
            name: id.into(),
            entity: id.into(),
            default_entity: false,
            item_model: String::new(),
            item_alias: None,
            potted_plant: false,
            stripped_to: None,
            item_components: None,
            item_tick: None,
            states: template
                .states
                .iter()
                .map(|physical| super::RegisteredState {
                    map_color: None,
                    properties: if template == &Block::GLASS_PANE {
                        OakFenceLikeProperties::from_state_id(physical.id)
                            .to_props()
                            .iter()
                            .map(|prop| (prop.key_str().to_owned(), prop.value_str().to_owned()))
                            .collect::<std::collections::BTreeMap<_, _>>()
                            .into()
                    } else {
                        std::sync::Arc::default()
                    },
                    comparator_output: None,
                    luminance: None,
                    physical,
                    shape: Vec::new(),
                    outline_shape: None,
                    collision_callback: None,
                    collision_envelope: None,
                    face_support: None,
                    connections: None,
                    predicates: None,
                    water_fill: None,
                    visual: crate::content_pack::StateAssets {
                        model: "test:block/glass".into(),
                        rotating_model: String::new(),
                        overflow_body: String::new(),
                        x: 0,
                        y: 0,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        bounded: false,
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
                    },
                })
                .collect(),
            material: None,
            falling: false,
            falling_landing: None,
            mining_experience: None,
            placement: None,
            item_input: None,
            hopper_transfer: None,
            hopper_entity_output: None,
            item_insert_plan: None,
            item_extract_plan: None,
            item_output: None,
            item_output_candidates: None,
            item_output_view: None,
            item_stack_access: None,
            dispense_target: None,
            random_tick: None,
            active_entity_tick_end: None,
            scheduled_tick: None,
            comparator_output: None,
            tooltip: None,
            physics: None,
            sound_profile: None,
            fire: None,
            landing_damage_multiplier: None,
            step: None,
            land: None,
            landing_bounce: None,
            allows_sneak_use: false,
            native_placement: None,
            sign_wall: None,
            copper_stage: None,
            copper_ids: None,
            model_tints: std::collections::BTreeMap::new(),
        };
        let mut registrations = [
            make("test:brown", &Block::GLASS),
            make("test:clear", &Block::GLASS),
            make("test:green", &Block::GLASS),
            make("test:pane", &Block::GLASS_PANE),
        ];
        assert_eq!(
            super::register_beacon_color(&mut registrations, "test:brown[]", 0x3f_1f_00),
            code::OK
        );
        assert_eq!(
            super::register_beacon_color(&mut registrations, "test:green", 0x00_ff_00),
            code::OK
        );
        assert_eq!(
            super::register_beacon_color(&mut registrations, "test:pane", 0x3f_1f_00),
            code::OK
        );
        assert_eq!(
            super::register_beacon_color(&mut registrations, "test:brown", 0),
            code::DUPLICATE_ID
        );
        assert_eq!(
            super::register_beacon_color(&mut registrations, "test:clear", 0x100_0000),
            code::INVALID_DEFINITION
        );
        assert!(
            registrations[1]
                .states
                .iter()
                .all(|state| state.visual.beacon_color.is_none())
        );
        assert!(
            registrations[3]
                .states
                .iter()
                .all(|state| state.visual.beacon_color == Some(0x3f_1f_00))
        );
        assert_eq!(
            super::register_model_tint(&mut registrations, "test:brown", 2, 1, 0, 0x123456),
            code::OK
        );
        assert_eq!(
            super::register_model_tint(&mut registrations, "test:brown", 2, 0, 0, 0),
            code::DUPLICATE_ID
        );
        assert_eq!(
            super::register_model_tint(&mut registrations, "test:brown", 1, 4, 0, 0),
            code::INVALID_DEFINITION
        );
        assert_eq!(
            serde_json::to_value(&registrations[0].model_tints)?,
            serde_json::json!({"2": {"kind": 1, "rgb": 0, "item_rgb": 0x123456}})
        );
        let mut noise_definition = super::abi::ContentModelPositionNoiseTint {
            seed: 4_543_543,
            octave_count: 9,
            octaves: [-4, -3, -2, -1, 0, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0],
            position_scale: 0.15,
            domain_warp: 2.0,
            vertical_phase: std::f32::consts::FRAC_PI_4,
            hue_scale: 0.15,
            hue_offset: -0.25,
            saturation: 0.7,
            brightness: 0.8,
            item_fallback: 1,
            item_rgb: 0x123456,
        };
        let noise = super::model_tint_position_noise(&noise_definition)
            .ok_or_else(|| std::io::Error::other("valid position noise rejected"))?;
        assert_eq!(noise.octaves, [-4, -3, -2, -1, 0, 1, 2, 3, 4]);
        assert_eq!(
            super::register_model_position_noise_tint(&mut registrations, "test:brown", 3, noise,),
            code::OK
        );
        let catalog = serde_json::to_value(&registrations[0].model_tints)?;
        assert_eq!(catalog["3"]["kind"], 4);
        assert_eq!(catalog["3"]["position_noise"]["seed"], 4_543_543i64);
        assert_eq!(
            catalog["3"]["position_noise"]["octaves"],
            serde_json::json!([-4, -3, -2, -1, 0, 1, 2, 3, 4])
        );
        noise_definition.octaves[2] = -4;
        assert!(super::model_tint_position_noise(&noise_definition).is_none());
        noise_definition.octaves[2] = -2;
        noise_definition.position_scale = f32::NAN;
        assert!(super::model_tint_position_noise(&noise_definition).is_none());
        noise_definition.position_scale = 0.15;
        noise_definition.item_fallback = 2;
        assert!(super::model_tint_position_noise(&noise_definition).is_none());
        let mut blocks: Vec<_> = registrations.into_iter().map(|block| (0, block)).collect();
        let definitions = super::block_definitions(&mut blocks)?;
        let carriers: std::collections::HashSet<_> = definitions
            .iter()
            .map(|block| block.states[0].carrier)
            .collect();
        assert_eq!(carriers.len(), 4);
        let root = std::env::temp_dir().join(format!("mmc-beacon-{}", uuid::Uuid::new_v4()));
        let path = root.join("registry.dat");
        let initial = pumpkin_data::content::Registry::open(&path, &definitions, &[])?;
        let reopened = pumpkin_data::content::Registry::open(&path, &definitions, &[])?;
        for definition in &definitions {
            let a = initial
                .block(&definition.name)
                .ok_or_else(|| std::io::Error::other("missing registered block"))?;
            let b = reopened
                .block(&definition.name)
                .ok_or_else(|| std::io::Error::other("missing reopened block"))?;
            assert_eq!(a.id, b.id);
            for (left, right) in a.states.iter().zip(b.states) {
                assert_eq!(left.id, right.id);
                let left = initial
                    .state(left.id.as_u32())
                    .ok_or_else(|| std::io::Error::other("missing registered state"))?;
                let right = reopened
                    .state(right.id.as_u32())
                    .ok_or_else(|| std::io::Error::other("missing reopened state"))?;
                assert_eq!(left.carrier, right.carrier);
            }
        }
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn beacon_colors_do_not_alias_other_carriers() -> std::io::Result<()> {
        let cube = Block::NOTE_BLOCK.default_state.id;
        let pane = Block::WAXED_COPPER_BARS.default_state.id;
        let mut colors = std::collections::HashMap::new();
        super::check_beacon_carrier(&mut colors, cube, Some(0x3f_1f_00))?;
        super::check_beacon_carrier(&mut colors, pane, Some(0x00_ff_00))?;
        super::check_beacon_carrier(&mut colors, cube, Some(0x3f_1f_00))?;
        assert!(super::check_beacon_carrier(&mut colors, cube, None).is_err());
        assert!(super::check_beacon_carrier(&mut colors, pane, Some(0)).is_err());
        Ok(())
    }

    #[test]
    fn landing_multiplier_registration_validates_and_rejects_duplicates() {
        use moddedmc_api::abi::code;
        for multiplier in [0.0, 0.5, 1.0] {
            let mut slot = None;
            assert_eq!(
                super::register_landing_multiplier(&mut slot, multiplier),
                code::OK
            );
            assert!((slot.unwrap_or(-1.0) - multiplier).abs() < f32::EPSILON);
            assert_eq!(
                super::register_landing_multiplier(&mut slot, 0.2),
                code::DUPLICATE_ID
            );
        }
        let mut slot = None;
        for multiplier in [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(
                super::register_landing_multiplier(&mut slot, multiplier),
                code::INVALID_DEFINITION
            );
            assert!(slot.is_none());
        }
    }

    #[tokio::test]
    async fn landing_multiplier_uses_native_damage_and_protections() -> std::io::Result<()> {
        use pumpkin_config::world::LevelConfig;
        use pumpkin_core::{
            block::{OnLandedUponArgs, registry::default_registry},
            entity::{Entity, living::LivingEntity},
            world::World,
        };
        use pumpkin_data::{attributes::Attributes, dimension::Dimension, entity::EntityType};
        use pumpkin_util::{math::vector3::Vector3, world_seed::Seed};
        use pumpkin_world::{level::Level, world_info::LevelData};
        use std::sync::{Arc, Weak};
        let position = super::block_pos(moddedmc_api::Pos { x: 0, y: 63, z: 0 });

        let folder =
            std::env::temp_dir().join(format!("moddedmc-landing-{}", uuid::Uuid::new_v4()));
        let dimension = Dimension::OVERWORLD.clone();
        let world = World::load(
            Level::from_root_folder(
                &LevelConfig::default(),
                folder.clone(),
                0,
                dimension.clone(),
            ),
            Arc::new(Arc::new(LevelData::default(Seed(0))).into()),
            dimension,
            default_registry(),
            Weak::new(),
        );
        let land = |multiplier, distance, safe_distance, entity_type| {
            let entity = LivingEntity::new(Entity::new(
                world.clone(),
                Vector3::new(0.5, 64.0, 0.5),
                entity_type,
            ));
            entity.set_attribute_base(&Attributes::SAFE_FALL_DISTANCE, safe_distance);
            super::land_on_content(
                OnLandedUponArgs {
                    world: &world,
                    block: &Block::STONE,
                    position,
                    state_id: Block::STONE.default_state.id,
                    fall_distance: distance,
                    entity: &entity,
                },
                multiplier,
            );
            entity.last_damage_taken.load()
        };
        // Ten blocks above the three-block safe threshold, not half the distance.
        for (multiplier, expected) in [
            (None, 10.0),
            (Some(0.0), 0.0),
            (Some(0.5), 5.0),
            (Some(1.0), 10.0),
        ] {
            assert!(
                (land(multiplier, 13.0, 3.0, &EntityType::ZOMBIE) - expected).abs() < f32::EPSILON
            );
        }
        assert!(land(Some(0.5), 3.0, 3.0, &EntityType::ZOMBIE).abs() < f32::EPSILON);
        assert!((land(Some(0.5), 13.0, 7.0, &EntityType::ZOMBIE) - 3.0).abs() < f32::EPSILON);
        assert!(land(Some(1.0), 13.0, 3.0, &EntityType::BAT).abs() < f32::EPSILON);

        // Ordinary vanilla blocks still use their own registry dispatch and hay protection.
        for (block, expected) in [(&Block::STONE, 10.0), (&Block::HAY_BLOCK, 2.0)] {
            let entity = LivingEntity::new(Entity::new(
                world.clone(),
                Vector3::new(0.5, 64.0, 0.5),
                &EntityType::ZOMBIE,
            ));
            world.block_registry.on_landed_upon(OnLandedUponArgs {
                world: &world,
                block,
                position,
                state_id: block.default_state.id,
                fall_distance: 13.0,
                entity: &entity,
            });
            assert!((entity.last_damage_taken.load() - expected).abs() < f32::EPSILON);
        }
        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(folder)
    }

    unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, _key: u64, value: Str) {
        // SAFETY: ctx is the String the test passed, and value is live until we return.
        unsafe { (*ctx.cast::<String>()).push_str(value.str()) };
    }

    /// Every vanilla state's selector reads back as the same state.
    #[test]
    fn describe_state_round_trips() {
        let mut checked = 0;
        for block in [&Block::OAK_STAIRS, &Block::REDSTONE_WIRE, &Block::STONE] {
            for block_state in block.states {
                let mut text = String::new();
                let out = Sink {
                    ctx: (&raw mut text).cast(),
                    put: collect,
                };
                let id = block_state.id.as_u32();
                // SAFETY: the sink writes into `text` for the call.
                assert!(unsafe { describe_state(id, out) });
                // SAFETY: the selector is borrowed for the call.
                assert_eq!(unsafe { state(Str::new(text.as_bytes())) }, id, "{text}");
                checked += 1;
            }
        }
        assert!(checked > 1000);
    }

    /// Crops name their seed or produce item, and blocks without an item give vanilla's air.
    #[test]
    fn block_item_matches_vanilla_as_item() {
        for (block, item) in [
            (&Block::CARROTS, "minecraft:carrot"),
            (&Block::WHEAT, "minecraft:wheat_seeds"),
            (&Block::OAK_STAIRS, "minecraft:oak_stairs"),
            (&Block::WATER, "minecraft:air"),
        ] {
            let mut text = String::new();
            let out = Sink {
                ctx: (&raw mut text).cast(),
                put: collect,
            };
            let id = block.default_state.id.as_u32();
            // SAFETY: the sink writes into `text` for the call.
            assert!(unsafe { block_item(id, out) });
            assert_eq!(text, item, "{}", block.name);
        }
    }

    fn overflow_cube_registration(index: usize) -> (usize, super::Registration) {
        let state = super::RegisteredState {
            map_color: None,
            properties: std::sync::Arc::default(),
            comparator_output: None,
            luminance: None,
            face_support: None,
            connections: None,
            predicates: None,
            water_fill: None,
            physical: Block::STONE.default_state,
            shape: Vec::new(),
            outline_shape: None,
            collision_callback: None,
            collision_envelope: None,
            visual: crate::content_pack::StateAssets {
                model: format!("test:block/cube_{index}"),
                rotating_model: if index.is_multiple_of(2) {
                    String::new()
                } else {
                    "test:block/shaft".into()
                },
                overflow_body: String::new(),
                x: 90,
                y: 90,
                orientation: [0.0, 0.0, 0.0, 1.0],
                bounded: false,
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
            },
        };
        let registration = super::Registration {
            id: format!("test:cube_{index:04}"),
            name: String::new(),
            entity: "test:cube".into(),
            default_entity: false,
            item_model: String::new(),
            item_alias: None,
            potted_plant: false,
            stripped_to: None,
            item_components: None,
            item_tick: None,
            states: vec![state],
            material: None,
            falling: false,
            falling_landing: None,
            mining_experience: None,
            placement: None,
            native_placement: None,
            sign_wall: None,
            item_input: None,
            hopper_transfer: None,
            hopper_entity_output: None,
            item_insert_plan: None,
            item_extract_plan: None,
            item_output: None,
            item_output_candidates: None,
            item_output_view: None,
            item_stack_access: None,
            dispense_target: None,
            random_tick: None,
            active_entity_tick_end: None,
            scheduled_tick: None,
            comparator_output: None,
            tooltip: None,
            physics: None,
            sound_profile: None,
            landing_damage_multiplier: None,
            step: None,
            land: None,
            landing_bounce: None,
            allows_sneak_use: false,
            fire: None,
            copper_stage: None,
            copper_ids: None,
            model_tints: std::collections::BTreeMap::new(),
        };
        (0, registration)
    }

    #[test]
    fn identical_glass_states_share_slots_without_merging_cull_groups() -> std::io::Result<()> {
        let make_state = |index: usize| {
            let mut state = overflow_cube_registration(index)
                .1
                .states
                .pop()
                .ok_or_else(|| std::io::Error::other("missing glass fixture state"))?;
            state.physical = Block::GLASS.default_state;
            state.visual.model = "test:block/glass".into();
            state.visual.rotating_model.clear();
            state.visual.glass_render = Some(crate::content_pack::GlassRender::Cutout);
            std::sync::Arc::make_mut(&mut state.properties)
                .insert("variant".into(), index.to_string());
            Ok::<_, std::io::Error>(state)
        };
        let pool_size = super::full_cube_carriers().count();
        let mut blocks = [overflow_cube_registration(0), overflow_cube_registration(1)];
        blocks[0].1.states = (0..=pool_size)
            .map(make_state)
            .collect::<std::io::Result<_>>()?;
        std::sync::Arc::make_mut(&mut blocks[0].1.states[pool_size].properties)
            .insert("axis".into(), "x".into());
        blocks[1].1.states = vec![make_state(0)?];

        let definitions = super::block_definitions(&mut blocks)?;
        let shared = definitions[0].states[0].carrier;
        assert!(
            definitions[0].states[..pool_size]
                .iter()
                .all(|state| state.carrier == shared)
        );
        assert_ne!(definitions[0].states[pool_size].carrier, shared);
        assert_ne!(definitions[1].states[0].carrier, shared);
        Ok(())
    }

    #[test]
    fn biome_tinted_block_retains_a_carrier_when_the_pool_overflows() -> std::io::Result<()> {
        let mut blocks: Vec<_> = (0..2000).map(overflow_cube_registration).collect();
        let (_, tinted) = blocks
            .last_mut()
            .ok_or_else(|| std::io::Error::other("missing tint fixture"))?;
        tinted.states[0].visual.rotating_model.clear();
        tinted.model_tints.insert(
            0,
            crate::content_pack::ModelTint {
                kind: 2,
                rgb: 0,
                item_rgb: 0,
                position_noise: None,
            },
        );

        let definitions = super::block_definitions(&mut blocks)?;
        let tinted = definitions
            .iter()
            .find(|block| block.name == "test:cube_1999")
            .ok_or_else(|| std::io::Error::other("tinted block did not register"))?;
        assert!(tinted.states[0].carrier_replacement.is_some());
        Ok(())
    }

    #[test]
    fn entityless_terrain_cube_retains_a_carrier_when_the_pool_overflows() -> std::io::Result<()> {
        let mut blocks: Vec<_> = (0..2000).map(overflow_cube_registration).collect();
        let (_, terrain) = blocks
            .last_mut()
            .ok_or_else(|| std::io::Error::other("missing terrain fixture"))?;
        terrain.entity.clear();
        terrain.default_entity = true;
        terrain.states[0].visual.rotating_model.clear();

        let definitions = super::block_definitions(&mut blocks)?;
        let terrain = definitions
            .iter()
            .find(|block| block.name == "test:cube_1999")
            .ok_or_else(|| std::io::Error::other("terrain block did not register"))?;
        assert!(terrain.states[0].carrier_replacement.is_some());
        Ok(())
    }

    #[test]
    fn explicit_outline_keeps_a_carrier_when_terrain_cubes_fill_the_pool() -> std::io::Result<()> {
        let mut blocks: Vec<_> = (0..2000).map(overflow_cube_registration).collect();
        for (_, block) in &mut blocks {
            block.entity.clear();
            block.default_entity = true;
            block.states[0].visual.rotating_model.clear();
        }
        let (_, plant) = blocks
            .last_mut()
            .ok_or_else(|| std::io::Error::other("missing plant fixture"))?;
        plant.states[0].physical = Block::SHORT_GRASS.default_state;
        plant.states[0].outline_shape =
            Some(vec![pumpkin_util::math::boundingbox::BoundingBox::new(
                pumpkin_util::math::vector3::Vector3::new(0.125, 0.0, 0.125),
                pumpkin_util::math::vector3::Vector3::new(0.875, 0.1875, 0.875),
            )]);

        let definitions = super::block_definitions(&mut blocks)?;
        let plant = definitions
            .iter()
            .find(|block| block.name == "test:cube_1999")
            .ok_or_else(|| std::io::Error::other("plant did not register"))?;
        assert!(plant.states[0].carrier_replacement.is_some());
        Ok(())
    }

    /// More distinct cube looks than the stock pool holds still register (#170): the first looks
    /// keep their own carriers and the rest share one carrier and draw a static display.
    #[test]
    fn looks_beyond_the_carrier_pool_fall_back_to_displays() -> std::io::Result<()> {
        let mut blocks: Vec<_> = (0..2000).map(overflow_cube_registration).collect();
        let definitions = super::block_definitions(&mut blocks)?;
        let carriers: Vec<_> = definitions
            .iter()
            .map(|block| block.states[0].carrier)
            .collect();
        let displays: Vec<_> = blocks
            .iter()
            .zip(&carriers)
            .filter(|((_, block), _)| {
                let visual = &block.states[0].visual;
                visual.bounded || !visual.overflow_body.is_empty()
            })
            .collect();
        assert!(!displays.is_empty(), "the test should overflow the pool");
        let overflow = *displays[0].1;
        for ((_, block), carrier) in &displays {
            let visual = &block.states[0].visual;
            assert_eq!(**carrier, overflow);
            assert!(visual.model.is_empty());
            if visual.bounded {
                assert!(visual.rotating_model.starts_with("test:block/cube_"));
                assert_eq!(
                    visual.orientation,
                    super::content_pack::blockstate_orientation(90, 90)
                );
                assert!(visual.overflow_body.is_empty());
            } else {
                assert_eq!(visual.rotating_model, "test:block/shaft");
                assert!(visual.overflow_body.starts_with("test:block/cube_"));
                assert_eq!(visual.orientation, [0.0, 0.0, 0.0, 1.0]);
            }
        }
        assert!(
            displays
                .iter()
                .any(|((_, b), _)| b.states[0].visual.bounded)
        );
        assert!(
            displays
                .iter()
                .any(|((_, b), _)| !b.states[0].visual.overflow_body.is_empty())
        );
        let own: Vec<_> = carriers
            .iter()
            .filter(|&&carrier| carrier != overflow)
            .collect();
        assert_eq!(own.len() + displays.len(), blocks.len());
        assert_eq!(
            own.iter().collect::<std::collections::HashSet<_>>().len(),
            own.len(),
            "looks below the pool keep distinct carriers"
        );
        Ok(())
    }
}
