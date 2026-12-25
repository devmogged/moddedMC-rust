use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::atomic::Ordering;

use moddedmc_api::abi::{
    BeaconBeamSection, LoadedBlockMatch, Pos, Str, WorldPointsV1, WorldPointsV1LoadedBlocks,
    WorldRef,
};
use pumpkin_core::block::entities::beacon::BeaconBlockEntity;
use pumpkin_core::world::World;
use pumpkin_data::{Block, BlockStateId, dye_color::DyeColor, poi_type::PoiType};
use pumpkin_util::math::{position::BlockPos, vector2::Vector2};
use pumpkin_world::{chunk::ChunkHeightmapType, poi::Occupancy};

pub static API: WorldPointsV1LoadedBlocks = WorldPointsV1LoadedBlocks {
    base: WorldPointsV1 {
        size: size_of::<WorldPointsV1LoadedBlocks>(),
        points,
        beacon_beam,
    },
    match_loaded_blocks,
};

unsafe extern "C" fn match_loaded_blocks(
    raw: WorldRef,
    center: Pos,
    radius: u32,
    states: *const u32,
    count: usize,
    limit: usize,
    ctx: *mut c_void,
    put: unsafe extern "C" fn(*mut c_void, LoadedBlockMatch),
) -> bool {
    if radius > 32
        || [center.x, center.y, center.z]
            .iter()
            .any(|v| v.unsigned_abs() > 30_000_000)
        || states.is_null()
        || !(1..=64).contains(&count)
        || !(1..=4096).contains(&limit)
    {
        return false;
    }
    // SAFETY: the caller borrows its world and IDs for the call.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    // SAFETY: non-null, bounded input is a borrowed slice per the ABI contract.
    let Some(states) = unsafe { std::slice::from_raw_parts(states, count) }
        .iter()
        .copied()
        .map(BlockStateId::from_runtime_id)
        .collect::<Option<HashSet<_>>>()
    else {
        return false;
    };
    let center = crate::content::block_pos(center);
    let radius = radius as i32;
    let square = i64::from(radius * radius);
    let mut hits = Vec::new();
    for x in (center.0.x - radius).div_euclid(16)..=(center.0.x + radius).div_euclid(16) {
        for z in (center.0.z - radius).div_euclid(16)..=(center.0.z + radius).div_euclid(16) {
            let _ = world.level.read_chunk_sync(&Vector2::new(x, z), |chunk| {
                let palettes = chunk
                    .section
                    .block_sections
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                for (section, palette) in palettes.iter().enumerate() {
                    let y = chunk.section.min_y + section as i32 * 16;
                    if y > center.0.y + radius || y + 15 < center.0.y - radius {
                        continue;
                    }
                    if !palette.any_palette_entry(|state| states.contains(&state)) {
                        continue;
                    }
                    palette.for_each_matching(
                        |state| states.contains(&state),
                        |local_x, local_y, local_z, state| {
                            if hits.len() > limit {
                                return;
                            }
                            let pos = BlockPos::new(
                                x * 16 + local_x as i32,
                                y + local_y as i32,
                                z * 16 + local_z as i32,
                            );
                            if distance_squared(pos, center) <= square {
                                hits.push(LoadedBlockMatch {
                                    pos: Pos {
                                        x: pos.0.x,
                                        y: pos.0.y,
                                        z: pos.0.z,
                                    },
                                    state: state.as_u32(),
                                });
                            }
                        },
                    );
                    if hits.len() > limit {
                        break;
                    }
                }
            });
            if hits.len() > limit {
                return false;
            }
        }
    }
    // Invoke no mod callback while any chunk or palette lock is held.
    for hit in hits {
        // SAFETY: the callback and context are borrowed for the synchronous call.
        unsafe { put(ctx, hit) };
    }
    true
}

unsafe extern "C" fn points(
    raw: WorldRef,
    kind: Str,
    center: Pos,
    radius: u32,
    ctx: *mut c_void,
    put: unsafe extern "C" fn(*mut c_void, Pos),
) -> bool {
    if radius > 128
        || [center.x, center.y, center.z]
            .iter()
            .any(|v| v.unsigned_abs() > 30_000_000)
    {
        return false;
    }
    // SAFETY: the caller supplies a borrowed world and identifier.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let center = crate::content::block_pos(center);
    let Ok(radius) = i32::try_from(radius) else {
        return false;
    };
    // SAFETY: the string lives throughout this call.
    let kind = unsafe { kind.str() };
    let positions: Vec<_> = if kind == BeaconBlockEntity::ID {
        beacon_points(world, center, radius)
    } else if let Some(kind) = PoiType::from_name(kind) {
        world
            .portal_poi
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_records_in_range(
                &|candidate| candidate == kind,
                center,
                radius,
                Occupancy::Any,
            )
            .into_iter()
            .map(|record| record.pos)
            .collect()
    } else {
        return false;
    };
    for pos in positions {
        if world.is_loaded(&pos) {
            let pos = Pos {
                x: pos.0.x,
                y: pos.0.y,
                z: pos.0.z,
            };
            // SAFETY: the host calls the sink synchronously with a by-value position.
            unsafe { put(ctx, pos) };
        }
    }
    true
}

// Beacons have no vanilla POI type. Use the existing per-chunk block entity index.
fn beacon_points(world: &World, center: BlockPos, radius: i32) -> Vec<BlockPos> {
    let mut result = Vec::new();
    for x in (center.0.x - radius).div_euclid(16)..=(center.0.x + radius).div_euclid(16) {
        for z in (center.0.z - radius).div_euclid(16)..=(center.0.z + radius).div_euclid(16) {
            if let Some(entities) = world.block_entities.get(&Vector2::new(x, z)) {
                result.extend(entities.iter().filter_map(|(pos, entity)| {
                    (entity.resource_location() == BeaconBlockEntity::ID
                        && distance_squared(*pos, center) <= i64::from(radius * radius))
                    .then_some(*pos)
                }));
            }
        }
    }
    result.sort_unstable_by_key(|p| (distance_squared(*p, center), p.0.x, p.0.y, p.0.z));
    result
}

fn distance_squared(a: BlockPos, b: BlockPos) -> i64 {
    let x = i64::from(a.0.x) - i64::from(b.0.x);
    let y = i64::from(a.0.y) - i64::from(b.0.y);
    let z = i64::from(a.0.z) - i64::from(b.0.z);
    x * x + y * y + z * z
}

unsafe extern "C" fn beacon_beam(
    raw: WorldRef,
    pos: Pos,
    ctx: *mut c_void,
    put: unsafe extern "C" fn(*mut c_void, BeaconBeamSection),
) -> bool {
    // SAFETY: the caller supplies a borrowed world.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let pos = crate::content::block_pos(pos);
    if world
        .get_block_state_id_if_loaded(&pos)
        .is_none_or(|id| Block::from_state_id(id).name != "beacon")
    {
        return false;
    }
    let Some(entity) = world.get_block_entity(&pos) else {
        return false;
    };
    let Some(beacon) = entity.as_any().downcast_ref::<BeaconBlockEntity>() else {
        return false;
    };
    if beacon.levels.load(Ordering::Relaxed) == 0 {
        return true;
    }
    let top = (world.get_heightmap_height(ChunkHeightmapType::WorldSurface, pos.0.x, pos.0.z) + 1)
        .min(world.get_top_y());
    let Some(sections) = beam_sections(((pos.0.y + 1)..=top).map(|y| {
        let cell = BlockPos::new(pos.0.x, y, pos.0.z);
        let id = world.get_block_state_id_if_loaded(&cell)?;
        let block = Block::from_state_id(id);
        let state = pumpkin_data::BlockState::from_id(id);
        Some((
            tint(block.name),
            state.opacity >= 15 && block.name != "bedrock",
        ))
    })) else {
        return false;
    };
    for section in sections {
        // SAFETY: the host calls the sink synchronously with a by-value section.
        unsafe { put(ctx, section) };
    }
    true
}

fn tint(name: &str) -> Option<u32> {
    if name == "beacon" {
        return Some(DyeColor::White.texture_diffuse_color() & 0x00ff_ffff);
    }
    let color = name
        .strip_suffix("_stained_glass")
        .or_else(|| name.strip_suffix("_stained_glass_pane"))?;
    DyeColor::ALL
        .iter()
        .find(|dye| dye.name() == color)
        .map(|dye| dye.texture_diffuse_color() & 0x00ff_ffff)
}

fn beam_sections(
    cells: impl Iterator<Item = Option<(Option<u32>, bool)>>,
) -> Option<Vec<BeaconBeamSection>> {
    let mut sections = vec![BeaconBeamSection {
        rgb: DyeColor::White.texture_diffuse_color() & 0x00ff_ffff,
        height: 1,
    }];
    for cell in cells {
        let (rgb, opaque) = cell?;
        let first_tint = sections.len() == 1;
        let previous = sections.last_mut()?;
        if let Some(rgb) = rgb {
            if !first_tint && rgb == previous.rgb {
                previous.height += 1;
            } else {
                let rgb = if first_tint {
                    rgb
                } else {
                    average_rgb(previous.rgb, rgb)
                };
                sections.push(BeaconBeamSection { rgb, height: 1 });
            }
        } else if opaque {
            return Some(Vec::new());
        } else {
            previous.height += 1;
        }
    }
    Some(sections)
}

const fn average_rgb(a: u32, b: u32) -> u32 {
    (a & b) + (((a ^ b) & 0x00fe_fefe) >> 1)
}
