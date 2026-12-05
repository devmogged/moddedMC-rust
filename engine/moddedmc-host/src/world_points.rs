use std::ffi::c_void;
use std::sync::atomic::Ordering;

use moddedmc_api::abi::{BeaconBeamSection, Pos, Str, WorldPointsV1, WorldRef};
use pumpkin_core::block::entities::beacon::BeaconBlockEntity;
use pumpkin_core::world::World;
use pumpkin_data::{Block, dye_color::DyeColor, poi_type::PoiType};
use pumpkin_util::math::{position::BlockPos, vector2::Vector2};
use pumpkin_world::{chunk::ChunkHeightmapType, poi::Occupancy};

pub static API: WorldPointsV1 = WorldPointsV1 {
    size: size_of::<WorldPointsV1>(),
    points,
    beacon_beam,
};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beam_keeps_first_tint_and_blends_subsequent_tints() {
        let cells = [
            Some((None, false)),
            Some((Some(0xff_0000), false)),
            Some((Some(0xff_0000), false)),
            Some((Some(0x00_00ff), false)),
        ];
        let result = beam_sections(cells.into_iter());
        assert_eq!(
            result,
            Some(vec![
                BeaconBeamSection {
                    rgb: DyeColor::White.texture_diffuse_color(),
                    height: 2
                },
                BeaconBeamSection {
                    rgb: 0xff_0000,
                    height: 2
                },
                BeaconBeamSection {
                    rgb: 0x7f_007f,
                    height: 1
                },
            ])
        );
        assert_eq!(
            beam_sections([Some((None, true))].into_iter()),
            Some(vec![])
        );
        assert_eq!(beam_sections([None].into_iter()), None);
    }
}
