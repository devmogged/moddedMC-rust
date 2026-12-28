//! `moddedmc:block_displays` v1: transient block displays for blocks that aren't in the world.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, LazyLock, Mutex, atomic::Ordering},
};

use moddedmc_api::abi::{self, WorldRef};
use pumpkin_core::{
    entity::{
        Entity, EntityBase,
        decoration::display::{BlockDisplayEntity, DisplayEntity, ItemDisplayEntity},
        player::Player,
    },
    plugin::{
        BoxFuture, EventRwHandler,
        api::events::player::player_custom_payload::PlayerCustomPayloadEvent,
    },
    server::Server,
    world::World,
};
use pumpkin_data::{BlockStateId, entity::EntityType};
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};
use pumpkin_world::clip::{ClipBlock, ClipContext, ClipFluid};

use crate::{
    content::{moving_block_overlay, shared, world},
    lock,
};

/// Vanilla `Display.TELEPORT_DURATION` is clamped to this.
const MAX_TELEPORT_DURATION: i32 = 59;
/// Vanilla `Brightness.pack`: block light in bits 4 to 7, sky light in bits 20 to 23.
const BRIGHTNESS_BITS: i32 = 0xF << 4 | 0xF << 20;

const USE_CHANNEL: &str = "moddedmc:block_display_use";
const MAX_PENDING_CLICKS: usize = 16;

static CLICKABLE: LazyLock<Mutex<HashMap<i32, VecDeque<abi::BlockDisplayClickWithPlayer>>>> =
    LazyLock::new(Mutex::default);

static DISPLAYS: LazyLock<Mutex<HashMap<i32, Arc<TrackedDisplay>>>> = LazyLock::new(Mutex::default);

fn finite<const N: usize, T: Into<f64> + Copy>(values: [T; N]) -> bool {
    values.iter().all(|value| (*value).into().is_finite())
}

/// -1, or a vanilla `Brightness.pack` value.
const fn valid_brightness(packed: i32) -> bool {
    packed == -1 || packed & !BRIGHTNESS_BITS == 0
}

/// Validated display fields, or `None` when any is out of range.
fn display(display: *const abi::BlockDisplay) -> Option<(Vector3<f64>, abi::BlockDisplay)> {
    // SAFETY: the caller borrows the display for this call.
    let display = *unsafe { display.as_ref() }?;
    let valid = finite(display.position)
        && finite(display.translation)
        && finite(display.rotation)
        && finite(display.scale)
        && display.transform_interpolation >= 0
        && (0..=MAX_TELEPORT_DURATION).contains(&display.position_interpolation)
        && valid_brightness(display.brightness);
    let [x, y, z] = display.position;
    valid.then(|| (Vector3::new(x, y, z), display))
}

struct DisplayState {
    visual: Option<Arc<ItemDisplayEntity>>,
    last_pose: abi::BlockDisplay,
    block_spin: crate::display_spin::SpinTracker,
    visual_spin: crate::display_spin::SpinTracker,
}

impl DisplayState {
    fn discard_visual(&mut self, world: &World) {
        if let Some(old) = self.visual.take() {
            self.visual_spin.retire(old.get_entity().entity_id);
            world.remove_entity(old.as_ref());
        } else {
            self.visual_spin = crate::display_spin::SpinTracker::default();
        }
    }
}

struct TrackedDisplay {
    block: Arc<BlockDisplayEntity>,
    state: Mutex<DisplayState>,
}

impl TrackedDisplay {
    fn position(&self) -> Vector3<f64> {
        self.block.get_entity().pos.load()
    }

    fn draw(
        &self,
        world: &Arc<World>,
        block: BlockStateId,
        display: &abi::BlockDisplay,
        state: &mut DisplayState,
    ) {
        state.discard_visual(world);
        let position = self.position();
        if let Some(item) = moving_block_overlay(world, BlockPos::floored_v(position), block) {
            item.get_entity().set_pos(position);
            apply(&item.display, display);
            world.spawn_entity_non_save(item.clone());
            state.visual = Some(item);
        }
        self.block.set_block_state(block.as_u32() as i32);
    }

    fn remove(&self, world: &World) {
        let mut state = lock(&self.state);
        crate::display_spin::remove_entity(self.block.get_entity().entity_id);
        if !self.block.get_entity().removed.load(Ordering::Relaxed) {
            world.remove_entity(self.block.as_ref());
        }
        state.discard_visual(world);
    }
}

fn f32_arr_eq<const N: usize>(a: [f32; N], b: [f32; N]) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(x, y)| x.to_bits() == y.to_bits())
}

fn f64_arr_eq<const N: usize>(a: [f64; N], b: [f64; N]) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(x, y)| x.to_bits() == y.to_bits())
}

fn pose_eq(a: &abi::BlockDisplay, b: &abi::BlockDisplay) -> bool {
    f64_arr_eq(a.position, b.position)
        && f32_arr_eq(a.translation, b.translation)
        && f32_arr_eq(a.rotation, b.rotation)
        && f32_arr_eq(a.scale, b.scale)
        && a.transform_interpolation == b.transform_interpolation
        && a.position_interpolation == b.position_interpolation
        && a.brightness == b.brightness
}

/// Send the interpolation start even when the current start delay is already zero.
fn apply(entity: &DisplayEntity, display: &abi::BlockDisplay) {
    let [x, y, z] = display.translation;
    let [sx, sy, sz] = display.scale;
    entity.set_teleport_duration(display.position_interpolation);
    entity.set_interpolation_duration(display.transform_interpolation);
    entity.set_translation(Vector3::new(x, y, z));
    entity.set_left_rotation(display.rotation);
    entity.set_scale(Vector3::new(sx, sy, sz));
    entity.set_brightness(display.brightness);
    entity.restart_interpolation();
}

/// Apply only the display metadata fields that changed since `prev`.
fn apply_diff(entity: &DisplayEntity, prev: &abi::BlockDisplay, next: &abi::BlockDisplay) {
    if prev.position_interpolation != next.position_interpolation {
        entity.set_teleport_duration(next.position_interpolation);
    }
    let interp_changed = prev.transform_interpolation != next.transform_interpolation;
    let trans_changed = !f32_arr_eq(prev.translation, next.translation);
    let rot_changed = !f32_arr_eq(prev.rotation, next.rotation);
    let scale_changed = !f32_arr_eq(prev.scale, next.scale);
    if interp_changed {
        entity.set_interpolation_duration(next.transform_interpolation);
    }
    if trans_changed {
        let [x, y, z] = next.translation;
        entity.set_translation(Vector3::new(x, y, z));
    }
    if rot_changed {
        entity.set_left_rotation(next.rotation);
    }
    if scale_changed {
        let [sx, sy, sz] = next.scale;
        entity.set_scale(Vector3::new(sx, sy, sz));
    }
    if prev.brightness != next.brightness {
        entity.set_brightness(next.brightness);
    }
    if interp_changed || trans_changed || rot_changed || scale_changed {
        entity.restart_interpolation();
    }
}

fn current_pose(entity: &DisplayEntity, position: Vector3<f64>) -> abi::BlockDisplay {
    let translation = entity.get_translation();
    let scale = entity.get_scale();
    abi::BlockDisplay {
        position: [position.x, position.y, position.z],
        translation: [translation.x, translation.y, translation.z],
        rotation: entity.get_left_rotation(),
        scale: [scale.x, scale.y, scale.z],
        transform_interpolation: entity.get_interpolation_duration(),
        position_interpolation: entity.get_teleport_duration(),
        brightness: entity.get_brightness(),
    }
}

fn pose_for_replacement(
    primary_offloaded: bool,
    requested: abi::BlockDisplay,
    physical: impl FnOnce() -> abi::BlockDisplay,
) -> abi::BlockDisplay {
    if primary_offloaded {
        requested
    } else {
        physical()
    }
}

fn live(id: i32) -> Option<Arc<TrackedDisplay>> {
    let mut displays = lock(&DISPLAYS);
    let display = displays.get(&id)?.clone();
    if display.block.display.entity.removed.load(Ordering::Relaxed) {
        displays.remove(&id);
        drop(displays);
        lock(&CLICKABLE).remove(&id);
        let world = display.block.get_entity().world.load();
        display.remove(&world);
        return None;
    }
    Some(display)
}

unsafe extern "C" fn spawn(raw: WorldRef, block: u32, shown: *const abi::BlockDisplay) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(block), Some((position, shown))) = (
        unsafe { world(raw) }.and_then(shared),
        BlockStateId::from_runtime_id(block),
        display(shown),
    ) else {
        return 0;
    };
    let entity = Entity::new(world.clone(), position, &EntityType::BLOCK_DISPLAY);
    entity.set_has_no_gravity(true);
    let id = entity.entity_id;
    let primary = BlockDisplayEntity::transient(entity);
    primary.init_data_tracker();
    apply(&primary.display, &shown);
    let display = Arc::new(TrackedDisplay {
        block: primary.clone(),
        state: Mutex::new(DisplayState {
            visual: None,
            last_pose: shown,
            block_spin: crate::display_spin::SpinTracker::default(),
            visual_spin: crate::display_spin::SpinTracker::default(),
        }),
    });
    display.draw(&world, block, &shown, &mut lock(&display.state));
    world.spawn_entity_non_save(primary);
    lock(&DISPLAYS).insert(id, display);
    id
}

unsafe extern "C" fn update(raw: WorldRef, id: i32, shown: *const abi::BlockDisplay) -> bool {
    // SAFETY: the world is borrowed for the call.
    let (Some(world), Some(entity), Some((position, shown))) = (
        unsafe { world(raw) }.and_then(shared),
        live(id),
        display(shown),
    ) else {
        return false;
    };
    if !Arc::ptr_eq(&entity.block.get_entity().world.load(), &world) {
        return false;
    }
    let mut state = lock(&entity.state);
    if entity.block.display.entity.removed.load(Ordering::Relaxed) {
        return false;
    }
    let prev = state.last_pose;
    let same_pose = pose_eq(&prev, &shown);
    let pos_changed = !f64_arr_eq(prev.position, shown.position);
    let now = world.get_world_age();
    let sample = crate::display_spin::PoseSample {
        position: shown.position,
        translation: shown.translation,
        rotation: shown.rotation,
        scale: shown.scale,
        brightness: shown.brightness,
        transform_interpolation: shown.transform_interpolation,
        position_interpolation: shown.position_interpolation,
    };
    if !same_pose || state.block_spin.is_streaming() {
        let block_id = entity.block.get_entity().entity_id;
        match state.block_spin.observe(&world, block_id, now, sample) {
            crate::display_spin::SpinOutcome::Offloaded => {}
            crate::display_spin::SpinOutcome::StoppedAndRestore => {
                apply(&entity.block.display, &shown);
                entity.block.get_entity().set_pos(position);
            }
            crate::display_spin::SpinOutcome::PassThrough => {
                if !same_pose {
                    apply_diff(&entity.block.display, &prev, &shown);
                    if pos_changed {
                        entity.block.get_entity().set_pos(position);
                    }
                }
            }
        }
    }
    if let Some(item) = state.visual.as_ref() {
        if item.get_entity().removed.load(Ordering::Relaxed) {
            if let Some(block) =
                BlockStateId::from_runtime_id(entity.block.get_block_state() as u32)
            {
                entity.draw(&world, block, &shown, &mut state);
            } else {
                state.discard_visual(&world);
            }
        } else if !same_pose || state.visual_spin.is_streaming() {
            let item_id = item.get_entity().entity_id;
            let item_arc = item.clone();
            match state.visual_spin.observe(&world, item_id, now, sample) {
                crate::display_spin::SpinOutcome::Offloaded => {}
                crate::display_spin::SpinOutcome::StoppedAndRestore => {
                    apply(&item_arc.display, &shown);
                    item_arc.get_entity().set_pos(position);
                }
                crate::display_spin::SpinOutcome::PassThrough => {
                    if !same_pose {
                        apply_diff(&item_arc.display, &prev, &shown);
                        if pos_changed {
                            item_arc.get_entity().set_pos(position);
                        }
                    }
                }
            }
        }
    }
    state.last_pose = shown;
    true
}

unsafe extern "C" fn set_state(raw: WorldRef, id: i32, block: u32) -> bool {
    // SAFETY: the world is borrowed for the call.
    let (Some(world), Some(display), Some(block)) = (
        unsafe { world(raw) }.and_then(shared),
        live(id),
        BlockStateId::from_runtime_id(block),
    ) else {
        return false;
    };
    if !Arc::ptr_eq(&display.block.get_entity().world.load(), &world) {
        return false;
    }
    let mut state = lock(&display.state);
    if display.block.display.entity.removed.load(Ordering::Relaxed) {
        return false;
    }
    if display.block.get_block_state() as u32 != block.as_u32() {
        // Offloaded primary rotations deliberately leave its metadata at the
        // last transmitted pose. Initialize the replacement at the latest
        // requested pose while the primary's existing spin continues.
        let pose = pose_for_replacement(
            state.block_spin.is_streaming(),
            state.last_pose,
            || current_pose(&display.block.display, display.position()),
        );
        display.draw(&world, block, &pose, &mut state);
        state.last_pose = pose;
    }
    true
}

unsafe extern "C" fn enable_use(raw: WorldRef, id: i32) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(display) = live(id) else {
        return false;
    };
    if !std::ptr::eq(display.block.get_entity().world.load().as_ref(), world) {
        return false;
    }
    lock(&CLICKABLE).entry(id).or_default();
    true
}

fn pending_click(world: &World, id: i32) -> Option<abi::BlockDisplayClickWithPlayer> {
    let display = live(id)?;
    if !std::ptr::eq(display.block.get_entity().world.load().as_ref(), world) {
        return None;
    }
    lock(&CLICKABLE).get_mut(&id).and_then(VecDeque::pop_front)
}

unsafe extern "C" fn next_click(raw: WorldRef, id: i32, out: *mut abi::BlockDisplayClick) -> bool {
    // SAFETY: the world and output are borrowed for this call.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let Some(click) = pending_click(world, id) else {
        return false;
    };
    *out = click.click;
    true
}

unsafe extern "C" fn next_click_with_player(
    raw: WorldRef,
    id: i32,
    out: *mut abi::BlockDisplayClickWithPlayer,
) -> bool {
    // SAFETY: the world and output are borrowed for this call.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let Some(click) = pending_click(world, id) else {
        return false;
    };
    *out = click;
    true
}

fn use_click(player: &Player, id: i32) {
    if !player.has_client_loaded()
        || player.is_spectator()
        || !player.living_entity.is_alive()
        || !lock(&CLICKABLE).contains_key(&id)
        || !crate::player_actions::permit_display_use(player.entity_id())
    {
        return;
    }
    let Some(display) = live(id) else {
        return;
    };
    let world = player.world();
    if !Arc::ptr_eq(&display.block.get_entity().world.load(), &world) {
        return;
    }
    let from = player.get_entity().get_eye_pos();
    let to = from + player.get_looking_vector() * player.block_interaction_range();
    let hit = world.clip(&ClipContext::new(
        from,
        to,
        ClipBlock::Outline,
        ClipFluid::None,
    ));
    let end = if hit.is_miss { to } else { hit.location };
    let to = world
        .ray_trace_entities(from, end)
        .into_iter()
        .find(|(target, _, _)| {
            target.get_entity().entity_id != player.entity_id() && target.can_be_hit_by_projectile()
        })
        .map_or(end, |(_, hit, _)| hit);
    let pos = player.position();
    if let Some(queue) = lock(&CLICKABLE).get_mut(&id)
        && queue.len() < MAX_PENDING_CLICKS
    {
        queue.push_back(abi::BlockDisplayClickWithPlayer {
            click: abi::BlockDisplayClick {
                from: [from.x, from.y, from.z],
                to: [to.x, to.y, to.z],
                player_position: [pos.x, pos.y, pos.z],
            },
            player: player.entity_id(),
        });
    }
}

pub struct UseDisplay;

impl EventRwHandler<PlayerCustomPayloadEvent> for UseDisplay {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel == USE_CHANNEL
                && let Ok(bytes) = <[u8; 4]>::try_from(event.data.as_ref())
            {
                use_click(&event.player, i32::from_be_bytes(bytes));
            }
        })
    }
}

unsafe extern "C" fn remove(raw: WorldRef, id: i32) {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return;
    };
    let mut displays = lock(&DISPLAYS);
    let Some(display) = displays.get(&id) else {
        return;
    };
    if !std::ptr::eq(display.block.get_entity().world.load().as_ref(), world) {
        return;
    }
    let display = displays.remove(&id);
    drop(displays);
    lock(&CLICKABLE).remove(&id);
    if let Some(display) = display {
        display.remove(world);
    }
}

pub static BLOCK_DISPLAYS: abi::BlockDisplaysV1Offset = abi::BlockDisplaysV1Offset {
    base: abi::BlockDisplaysV1Use {
        base: abi::BlockDisplaysV1 {
            size: size_of::<abi::BlockDisplaysV1Offset>(),
            spawn,
            update,
            set_state,
            remove,
        },
        enable_use,
        next_click,
        next_click_with_player,
    },
    set_static_offset: crate::content::set_static_display_offset,
};

#[cfg(test)]
mod tests {
    use super::{abi, pose_eq, pose_for_replacement};

    #[test]
    fn replacing_overlay_uses_requested_pose_only_for_offloaded_primary() {
        let physical = abi::BlockDisplay {
            position: [7.0, 8.0, 9.0],
            translation: [1.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
            transform_interpolation: 4,
            position_interpolation: 0,
            brightness: -1,
        };
        let requested = abi::BlockDisplay {
            translation: [0.0, 0.0, -1.0],
            rotation: [
                0.0,
                std::f32::consts::FRAC_1_SQRT_2,
                0.0,
                std::f32::consts::FRAC_1_SQRT_2,
            ],
            ..physical
        };
        let read = std::cell::Cell::new(false);
        let choose = |offloaded| {
            pose_for_replacement(offloaded, requested, || {
                read.set(true);
                physical
            })
        };
        assert!(pose_eq(choose(true), requested));
        assert!(!read.get());
        assert!(pose_eq(choose(false), physical));
        assert!(read.get());
    }
}
