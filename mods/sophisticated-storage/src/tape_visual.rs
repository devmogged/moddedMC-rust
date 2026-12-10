use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{
    Pos,
    block_displays::{self, BlockDisplay},
    content::{self, ContentEvent, World},
};

use crate::{
    API,
    blocks::{CHEST_SHAPE, Family, storage},
    packing,
};

type Wraps = HashMap<(usize, Pos), [Option<i32>; 2]>;
static WRAPS: LazyLock<Mutex<Wraps>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const BAND_START: f32 = 6.0 / 16.0;
const BAND_WIDTH: f32 = 4.0 / 16.0;
const SURFACE_OFFSET: f32 = 0.002;

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if storage(event.state).is_none()
            && storage(event.previous).is_none()
            && !crate::tanks::is_state(event.state)
            && !crate::tanks::is_state(event.previous)
        {
            continue;
        }
        if event.reason == content::UNLOADED {
            remove(world, event.position);
        } else {
            refresh(world, event.position);
        }
    }
}

fn remove(world: World<'_>, pos: Pos) {
    let Some(handles) = WRAPS
        .lock()
        .ok()
        .and_then(|mut wraps| wraps.remove(&(world.id(), pos)))
    else {
        return;
    };
    let Ok(displays) = block_displays::require() else {
        return;
    };
    for handle in handles.into_iter().flatten() {
        displays.remove(world, handle);
    }
}

pub(crate) fn refresh(world: World<'_>, pos: Pos) {
    let data = || {
        let api = API.get()?;
        let snapshot = world.entity_snapshot(pos)?;
        let family = storage(snapshot.state).map(|storage| storage.family);
        if !packing::is_packed_bytes(&snapshot.nbt)
            || family == Some(Family::Shulker)
            || (family.is_none() && !crate::tanks::is_state(snapshot.state))
        {
            return None;
        }
        Some((api.content.state("minecraft:yellow_terracotta")?, family))
    };
    let Some((material, family)) = data() else {
        remove(world, pos);
        return;
    };
    let (Ok(displays), Ok(mut wraps)) = (block_displays::require(), WRAPS.lock()) else {
        return;
    };
    wraps.entry((world.id(), pos)).or_insert_with(|| {
        let (start, width, height) = if family == Some(Family::Chest) {
            let bounds = CHEST_SHAPE[0];
            (
                f32::from(bounds.min[0]) / 16.0,
                f32::from(bounds.max[0] - bounds.min[0]) / 16.0,
                f32::from(bounds.max[1]) / 16.0,
            )
        } else {
            (0.0, 1.0, 1.0)
        };
        let edge = start - SURFACE_OFFSET;
        let width = width + SURFACE_OFFSET * 2.0;
        let height = height + SURFACE_OFFSET * 2.0;
        let position = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
        [
            (
                [edge, -SURFACE_OFFSET, BAND_START],
                [width, height, BAND_WIDTH],
            ),
            (
                [BAND_START, -SURFACE_OFFSET / 2.0, edge],
                [BAND_WIDTH, height, width],
            ),
        ]
        .map(|(translation, scale)| {
            displays.spawn(
                world,
                material,
                &BlockDisplay {
                    position,
                    translation,
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale,
                    transform_interpolation: 0,
                    position_interpolation: 0,
                    brightness: -1,
                },
            )
        })
    });
}
