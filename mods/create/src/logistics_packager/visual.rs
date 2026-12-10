//! Create 6.0.10 PackagerRenderer: hatch, sliding tray and rendered package.
//! The display entities are transient; the block entity owns the actual stack.
use super::{CYCLE, Data, PackagerState};
use crate::{
    EFFECTS, FACES,
    display_model::ModelDisplay,
    logistics_package::is_package,
    processing_recipes::item_id,
    steam_engine::{compose, spin},
};
use moddedmc_api::{Pos, content::World, effects::SOUND_BLOCKS, stacks::ItemDisplay};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

const HATCH_OPEN: &str = "create:moddedmc/parts/logistics/packager/hatch_open";
const HATCH_CLOSED: &str = "create:moddedmc/parts/logistics/packager/hatch_closed";
const TRAY: &str = "create:moddedmc/parts/logistics/packager/tray";
const REPACKAGER_TRAY: &str = "create:moddedmc/parts/logistics/repackager/tray";

fn hatch_open(data: &Data) -> bool {
    data.animation_ticks > if data.animation_inward { 1 } else { 5 }
        && data.animation_ticks < CYCLE - if data.animation_inward { 5 } else { 1 }
}

fn tray_offset(data: &Data, partial: f32) -> f32 {
    let cycle = data.animation_ticks as f32 - if data.animation_inward { 0. } else { 5. } - partial;
    let progress = (cycle / (CYCLE - 5) as f32 * 2. - 1.).clamp(-1., 1.);
    (1. - progress * progress).powi(2)
}

fn rendered_box(data: &Data) -> Option<&str> {
    let stack = if data.animation_inward {
        if data.animation_ticks > CYCLE / 2 {
            data.inserted_box.as_ref()
        } else {
            None
        }
    } else {
        if data.animation_ticks < CYCLE / 2 {
            data.held_box.as_ref()
        } else {
            None
        }
    };
    stack
        .filter(|item| crate::belt_inventory::count(item) > 0)
        .and_then(item_id)
        .filter(|id| is_package(id))
}

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5)
}

fn at(pos: Pos, facing: u8, distance: f32) -> [f64; 3] {
    let center = center(pos);
    let normal = FACES[usize::from(facing)];
    std::array::from_fn(|i| center[i] + f64::from(normal[i]) * f64::from(distance))
}

fn hatch_rotation(facing: u8) -> [f32; 4] {
    let yaw = f32::from(crate::belt::horizontal_angle(facing)).to_radians();
    let pitch = match facing {
        0 => 90_f32,
        1 => -90_f32,
        _ => 0_f32,
    }
    .to_radians();
    compose(spin(1, yaw), spin(0, pitch))
}

fn tray_rotation(facing: u8) -> [f32; 4] {
    let yaw = match facing {
        2 => 180_f32,
        4 => 90_f32,
        5 => 270_f32,
        _ => 0_f32,
    };
    spin(1, yaw.to_radians())
}

fn transform(position: [f64; 3], rotation: [f32; 4], scale: f32, context: u8) -> ItemDisplay {
    ItemDisplay {
        position,
        rotation,
        scale,
        context,
        interpolation: 1,
    }
}

#[derive(PartialEq, Eq)]
struct Frame {
    facing: u8,
    repack: bool,
    inward: bool,
    ticks: i32,
    package: Option<String>,
}

#[derive(Default)]
struct Visual {
    hatch: ModelDisplay,
    tray: ModelDisplay,
    package: ModelDisplay,
    frame: Option<Frame>,
}

impl Visual {
    fn clear(&mut self, world: World<'_>) {
        self.hatch.clear(world);
        self.tray.clear(world);
        self.package.clear(world);
    }

    fn tick(&mut self, world: World<'_>, pos: Pos, state: PackagerState, data: &Data, time: u64) {
        let facing = state.facing ^ 1;
        let package = rendered_box(data);
        let frame = Frame {
            facing,
            repack: state.repack,
            inward: data.animation_inward,
            ticks: data.animation_ticks,
            package: package.map(str::to_owned),
        };
        if self.frame.as_ref() == Some(&frame) && !time.is_multiple_of(20) {
            return;
        }
        self.hatch.show_exterior(
            world,
            if hatch_open(data) {
                HATCH_OPEN
            } else {
                HATCH_CLOSED
            },
            &transform(at(pos, facing, 0.49999), hatch_rotation(facing), 1., 0),
        );
        let rotation = tray_rotation(facing);
        let mut position = at(pos, facing, tray_offset(data, 0.));
        self.tray.show_exterior(
            world,
            if state.repack { REPACKAGER_TRAY } else { TRAY },
            &transform(position, rotation, 1., 0),
        );
        if let Some(id) = package.and_then(|id| id.strip_prefix("create:")) {
            position[1] += 2. / 16.;
            self.package.show_exterior(
                world,
                &format!("create:moddedmc/parts/logistics/package/{id}"),
                &transform(position, rotation, 1.49, 8),
            );
        } else {
            self.package.clear(world);
        }
        self.frame = Some(frame);
    }
}

type Visuals = HashMap<usize, HashMap<Pos, Visual>>;
static VISUALS: Mutex<Option<Visuals>> = Mutex::new(None);

pub(super) fn update(world: World<'_>, pos: Pos, state: PackagerState, data: &Data, time: u64) {
    VISUALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default()
        .entry(pos)
        .or_default()
        .tick(world, pos, state, data, time);
}

pub(super) fn remove(world: World<'_>, pos: Pos) {
    if let Some(mut visual) = VISUALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|worlds| worlds.get_mut(&world.id()))
        .and_then(|visuals| visuals.remove(&pos))
    {
        visual.clear(world);
    }
}

/// Called only after the preceding animation tick has been durably saved.
pub(super) fn sound(world: World<'_>, pos: Pos, before: i32, inward: bool) {
    let Some(effects) = EFFECTS.get() else { return };
    let sound = if before == CYCLE - if inward { 5 } else { 1 } {
        Some(("create:packager", 1., 1.))
    } else if before == if inward { 1 } else { 5 } {
        Some(("minecraft:block.iron_trapdoor.close", 0.25, 0.75))
    } else {
        None
    };
    if let Some((id, volume, pitch)) = sound {
        effects.play_sound(world, center(pos), id, SOUND_BLOCKS, volume, pitch);
    }
}
