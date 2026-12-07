//! Retexture the level casing profiles using the placed slab's block model.
use moddedmc_api::{
    Pos,
    block_displays::{self, BlockDisplay, BlockDisplays},
    content::{Content, World},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

type DisplayKey = (usize, Pos);
type Signature = (u32, u32, bool, bool);

struct Shown {
    signature: Signature,
    handles: Vec<i32>,
}

static DISPLAYS: LazyLock<Mutex<HashMap<DisplayKey, Shown>>> = LazyLock::new(Mutex::default);

const BLOCK: i32 = 16;
const HALF: i32 = 8;
const THIN: i32 = 3;

pub(super) fn remove(world: World<'_>, pos: Pos) {
    let previous = DISPLAYS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(world.id(), pos));
    if let (Some(previous), Ok(api)) = (previous, block_displays::require()) {
        for handle in previous.handles {
            api.remove(world, handle);
        }
    }
}

pub(super) fn refresh(
    world: World<'_>,
    content: Content,
    pos: Pos,
    track: u32,
    material: Option<&str>,
    alternate: bool,
) {
    let Some((track_id, shape)) = content.describe_state(track).and_then(|name| {
        let (id, shape) = super::track_shape(&name)?;
        Some((id.to_owned(), shape.to_owned()))
    }) else {
        reset_static_offset(world, pos, track);
        remove(world, pos);
        return;
    };
    if !matches!(
        shape.as_str(),
        "xo" | "te" | "tw" | "zo" | "tn" | "ts" | "cr_o"
    ) {
        reset_static_offset(world, pos, track);
        remove(world, pos);
        return;
    }
    let Some((state, material_height)) = material.and_then(|id| {
        content
            .state(&format!("{id}[type=bottom,waterlogged=false]"))
            .map(|state| (state, HALF))
            .or_else(|| content.state(id).map(|state| (state, BLOCK)))
    }) else {
        reset_static_offset(world, pos, track);
        remove(world, pos);
        return;
    };
    let Ok(api) = block_displays::require() else {
        return;
    };
    let rail_base = if alternate { THIN } else { HALF };
    // Oversized track geometry is baked as a fixed item overlay by the host;
    // its block-display carrier is empty. Move that existing overlay directly.
    let host_raised = block_displays::require_static_offsets()
        .is_ok_and(|offsets| offsets.set(world, pos, track, rail_base as f32 / BLOCK as f32));
    let key = (world.id(), pos);
    let signature = (track, state, alternate, host_raised);
    if DISPLAYS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .is_some_and(|display| display.signature == signature)
    {
        return;
    }
    remove(world, pos);

    let wide = track_id.ends_with("_wide");
    let narrow = track_id.ends_with("_narrow");
    let intervals = if alternate {
        if wide {
            &[(-32, 48, THIN)][..]
        } else {
            &[(-16, 32, THIN)][..]
        }
    } else if wide {
        &[
            (-32, -18, HALF),
            (-18, -12, THIN),
            (-12, 28, HALF),
            (28, 34, THIN),
            (34, 48, HALF),
        ][..]
    } else if narrow {
        &[
            (-16, -3, HALF),
            (-3, 3, THIN),
            (3, 13, HALF),
            (13, 19, THIN),
            (19, 32, HALF),
        ][..]
    } else {
        &[
            (-16, -10, HALF),
            (-10, -4, THIN),
            (-4, 20, HALF),
            (20, 26, THIN),
            (26, 32, HALF),
        ][..]
    };

    let mut handles = Vec::new();
    let mut part = |min, max| {
        if let Some(id) = cuboid(api, world, state, pos, min, max, material_height) {
            handles.push(id);
        }
    };
    if shape == "cr_o" {
        crossing(intervals, alternate, narrow, &mut part);
    } else {
        let x_axis = matches!(shape.as_str(), "xo" | "te" | "tw");
        for &(start, end, height) in intervals {
            if x_axis {
                part([0, 0, start], [BLOCK, height, end]);
            } else {
                part([start, 0, 0], [end, height, BLOCK]);
            }
        }
    }
    // Casing raises the track's visible running surface from its uncased position.
    if !host_raised
        && let Some(id) = cuboid(
            api,
            world,
            track,
            pos,
            [0, rail_base, 0],
            [BLOCK, rail_base + BLOCK, BLOCK],
            BLOCK,
        )
    {
        handles.push(id);
    }
    DISPLAYS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, Shown { signature, handles });
}

fn reset_static_offset(world: World<'_>, pos: Pos, track: u32) {
    if let Ok(offsets) = block_displays::require_static_offsets() {
        offsets.set(world, pos, track, 0.0);
    }
}

fn crossing(
    intervals: &[(i32, i32, i32)],
    alternate: bool,
    narrow: bool,
    part: &mut impl FnMut([i32; 3], [i32; 3]),
) {
    let start = intervals[0].0;
    let end = intervals[intervals.len() - 1].1;
    if alternate && narrow {
        part([start, 0, 0], [end, THIN, BLOCK]);
        part([0, 0, start], [BLOCK, THIN, 0]);
        part([0, 0, BLOCK], [BLOCK, THIN, end]);
        return;
    }
    part([start, 0, start], [end, THIN, end]);
    if !alternate {
        for &(x, x_end, x_height) in intervals {
            for &(z, z_end, z_height) in intervals {
                if x_height == HALF && z_height == HALF {
                    part([x, THIN, z], [x_end, HALF, z_end]);
                }
            }
        }
    }
}

fn cuboid(
    api: BlockDisplays,
    world: World<'_>,
    state: u32,
    pos: Pos,
    min: [i32; 3],
    max: [i32; 3],
    material_height: i32,
) -> Option<i32> {
    let origin = [pos.x, pos.y, pos.z];
    let original_size = [BLOCK, material_height, BLOCK];
    api.spawn(
        world,
        state,
        &BlockDisplay {
            position: origin.map(f64::from),
            translation: min.map(|pixel| pixel as f32 / BLOCK as f32),
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: std::array::from_fn(|axis| {
                (max[axis] - min[axis]) as f32 / original_size[axis] as f32
            }),
            transform_interpolation: 0,
            position_interpolation: 0,
            brightness: -1,
        },
    )
}
