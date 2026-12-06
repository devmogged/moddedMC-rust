//! The rendered item is transient. Its authoritative stack is in the saved projectile.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable,
    native_entity::Event,
    stacks::{ItemBillboards, ItemDisplay, require_item_billboards},
};

use crate::{
    DISPLAYS,
    steam_engine::{compose, spin},
};

use super::projectile::{Flight, Stuck};
use super::projectile_type::RenderMode;

type Displays = HashMap<(usize, i32), (i32, u8)>;
static ACTIVE: Mutex<Option<Displays>> = Mutex::new(None);

const ROTATION: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const GROUND: u8 = 7;
const CENTER: u8 = 3;
const FIXED: u8 = 0;
static BILLBOARDS: OnceLock<ItemBillboards> = OnceLock::new();

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = BILLBOARDS.set(require_item_billboards()?);
    Ok(())
}

pub(super) fn remove(event: &Event<'_>) {
    let key = (event.world.id(), event.actor.entity.id());
    let id = ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|active| active.remove(&key));
    if let Some((displays, (id, _))) = DISPLAYS.get().zip(id) {
        displays.remove(event.world, id);
    }
}

pub(super) fn update(event: &Event<'_>, shot: &Flight, mode: &RenderMode, position: [f64; 3]) {
    let (Some(displays), Some(billboards)) = (DISPLAYS.get(), BILLBOARDS.get()) else {
        return;
    };
    let key = (event.world.id(), event.actor.entity.id());
    let display = ItemDisplay {
        position,
        rotation: rotation(shot, mode, key.1),
        scale: 1.0,
        context: GROUND,
        interpolation: 1,
    };
    let billboard =
        if shot.stuck.is_none() && matches!(mode, RenderMode::Billboard | RenderMode::Tumble) {
            CENTER
        } else {
            FIXED
        };
    let shown = ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|active| active.get(&key).copied());
    if let Some((id, previous)) = shown
        && displays.update(event.world, id, &display)
    {
        if previous == billboard {
            return;
        }
        if !billboards.set(event.world, id, billboard) {
            return;
        }
        remember(key, id, billboard);
        return;
    }
    let Ok(item) = fastnbt::to_bytes(&shot.item) else {
        return;
    };
    if let Some(id) = displays.spawn_item(event.world, &item, &display) {
        billboards.set(event.world, id, billboard);
        remember(key, id, billboard);
    }
}

fn remember(key: (usize, i32), id: i32, billboard: u8) {
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(key, (id, billboard));
}

fn stuck_rotation(offset: [f64; 3]) -> [f32; 4] {
    spin(1, offset[0].atan2(offset[2]) as f32)
}

fn rotation(shot: &Flight, mode: &RenderMode, id: i32) -> [f32; 4] {
    if let Some(Stuck { offset, .. }) = shot.stuck.as_ref() {
        return stuck_rotation(*offset);
    }

    let age = shot.age as f32;
    let seed = id.wrapping_mul(31);
    match mode {
        RenderMode::Billboard => ROTATION,
        RenderMode::Tumble => compose(
            spin(2, (age * 2.0 * (seed % 16) as f32).to_radians()),
            spin(0, (age * (seed % 32) as f32).to_radians()),
        ),
        RenderMode::TowardMotion {
            sprite_angle_offset,
            spin: spin_speed,
        } => {
            let [x, y, z] = shot.motion;
            let world_yaw = x.atan2(z) as f32;
            let world_pitch = 270.0_f32.to_radians() + y.atan2(-x.hypot(z)) as f32;
            let spiral = (age * 20.0 * spin_speed + (seed % 360) as f32).to_radians();
            compose(
                compose(spin(1, world_yaw), spin(0, world_pitch)),
                compose(
                    spin(1, spiral),
                    spin(2, -(*sprite_angle_offset as f32).to_radians()),
                ),
            )
        }
        RenderMode::StuckToEntity { offset } => stuck_rotation(*offset),
    }
}
