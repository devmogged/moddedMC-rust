//! `moddedmc:block_displays` v1: transient block displays for blocks that aren't in the world.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, LazyLock, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

use moddedmc_api::abi::{self, WorldRef};
use pumpkin_core::{
    entity::{Entity, EntityBase, decoration::display::BlockDisplayEntity, player::Player},
    plugin::{
        BoxFuture, EventRwHandler,
        api::events::player::player_custom_payload::PlayerCustomPayloadEvent,
    },
    server::Server,
    world::World,
};
use pumpkin_data::{BlockStateId, entity::EntityType};
use pumpkin_util::math::vector3::Vector3;
use pumpkin_world::clip::{ClipBlock, ClipContext, ClipFluid};

use crate::{
    content::{shared, world},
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

/// Total queued clicks across all clickable displays; lets per-tick click polling return in O(1)
/// without locking `DISPLAYS` or `CLICKABLE` when no player has clicked a display.
static PENDING_CLICKS: AtomicUsize = AtomicUsize::new(0);

struct TrackedDisplay {
    entity: Arc<BlockDisplayEntity>,
    last: abi::BlockDisplay,
}

static DISPLAYS: LazyLock<Mutex<HashMap<i32, TrackedDisplay>>> = LazyLock::new(Mutex::default);

#[inline]
fn f64_arr_eq<const N: usize>(a: [f64; N], b: [f64; N]) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(x, y)| x.to_bits() == y.to_bits())
}

#[inline]
fn f32_arr_eq<const N: usize>(a: [f32; N], b: [f32; N]) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(x, y)| x.to_bits() == y.to_bits())
}

#[inline]
fn display_eq(a: &abi::BlockDisplay, b: &abi::BlockDisplay) -> bool {
    f64_arr_eq(a.position, b.position)
        && f32_arr_eq(a.translation, b.translation)
        && f32_arr_eq(a.rotation, b.rotation)
        && f32_arr_eq(a.scale, b.scale)
        && a.position_interpolation == b.position_interpolation
        && a.transform_interpolation == b.transform_interpolation
        && a.brightness == b.brightness
}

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

fn state(state: u32) -> Option<i32> {
    let id = BlockStateId::from_runtime_id(state)?;
    Some(id.as_u32() as i32)
}

/// Vanilla starts a new transformation blend when `interpolation_start_delta_ticks` is set
/// alongside the new transformation.
fn apply(entity: &BlockDisplayEntity, display: &abi::BlockDisplay) {
    let shown = &entity.display;
    let [x, y, z] = display.translation;
    let [sx, sy, sz] = display.scale;
    shown.set_teleport_duration(display.position_interpolation);
    shown.set_interpolation_duration(display.transform_interpolation);
    shown.set_translation(Vector3::new(x, y, z));
    shown.set_left_rotation(display.rotation);
    shown.set_scale(Vector3::new(sx, sy, sz));
    shown.set_brightness(display.brightness);
    shown.set_interpolation_start_delta_ticks(0);
}

fn apply_delta(entity: &BlockDisplayEntity, prev: &abi::BlockDisplay, display: &abi::BlockDisplay) {
    let shown = &entity.display;
    if display.position_interpolation != prev.position_interpolation {
        shown.set_teleport_duration(display.position_interpolation);
    }
    if display.transform_interpolation != prev.transform_interpolation {
        shown.set_interpolation_duration(display.transform_interpolation);
    }
    let translation_changed = !f32_arr_eq(display.translation, prev.translation);
    if translation_changed {
        let [x, y, z] = display.translation;
        shown.set_translation(Vector3::new(x, y, z));
    }
    let rotation_changed = !f32_arr_eq(display.rotation, prev.rotation);
    if rotation_changed {
        shown.set_left_rotation(display.rotation);
    }
    let scale_changed = !f32_arr_eq(display.scale, prev.scale);
    if scale_changed {
        let [sx, sy, sz] = display.scale;
        shown.set_scale(Vector3::new(sx, sy, sz));
    }
    if display.brightness != prev.brightness {
        shown.set_brightness(display.brightness);
    }
    if translation_changed || rotation_changed || scale_changed {
        shown.set_interpolation_start_delta_ticks(0);
    }
}

fn drop_clickable(id: i32) {
    if let Some(removed) = lock(&CLICKABLE).remove(&id)
        && !removed.is_empty()
    {
        PENDING_CLICKS.fetch_sub(removed.len(), Ordering::Relaxed);
    }
}

fn live(id: i32) -> Option<Arc<BlockDisplayEntity>> {
    let mut displays = DISPLAYS.lock().unwrap_or_else(PoisonError::into_inner);
    let entity = displays.get(&id)?.entity.clone();
    if entity.display.entity.removed.load(Ordering::Relaxed) {
        displays.remove(&id);
        drop_clickable(id);
        return None;
    }
    Some(entity)
}

unsafe extern "C" fn spawn(raw: WorldRef, block: u32, shown: *const abi::BlockDisplay) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(block), Some((position, shown))) = (
        unsafe { world(raw) }.and_then(shared),
        state(block),
        display(shown),
    ) else {
        return 0;
    };
    let entity = Entity::new(world.clone(), position, &EntityType::BLOCK_DISPLAY);
    entity.set_has_no_gravity(true);
    let id = entity.entity_id;
    let display = BlockDisplayEntity::transient(entity);
    display.init_data_tracker();
    display.set_block_state(block);
    apply(&display, &shown);
    world.spawn_entity_non_save(display.clone());
    DISPLAYS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            id,
            TrackedDisplay {
                entity: display,
                last: shown,
            },
        );
    id
}

unsafe extern "C" fn update(raw: WorldRef, id: i32, shown: *const abi::BlockDisplay) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(_), Some((position, shown))) = (unsafe { world(raw) }, display(shown)) else {
        return false;
    };
    let (entity, prev) = {
        let mut displays = DISPLAYS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(entry) = displays.get_mut(&id) else {
            return false;
        };
        if entry.entity.display.entity.removed.load(Ordering::Relaxed) {
            displays.remove(&id);
            drop_clickable(id);
            return false;
        }
        if display_eq(&entry.last, &shown) {
            return true;
        }
        let prev = entry.last;
        entry.last = shown;
        (entry.entity.clone(), prev)
    };
    apply_delta(&entity, &prev, &shown);
    if !f64_arr_eq(prev.position, shown.position) {
        entity.display.entity.set_pos(position);
    }
    true
}

unsafe extern "C" fn set_state(raw: WorldRef, id: i32, block: u32) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(_), Some(entity), Some(block)) = (unsafe { world(raw) }, live(id), state(block))
    else {
        return false;
    };
    entity.set_block_state(block);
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
    if !std::ptr::eq(display.get_entity().world.load().as_ref(), world) {
        return false;
    }
    lock(&CLICKABLE).entry(id).or_default();
    true
}

fn pending_click(world: &World, id: i32) -> Option<abi::BlockDisplayClickWithPlayer> {
    if PENDING_CLICKS.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let display = live(id)?;
    if !std::ptr::eq(display.get_entity().world.load().as_ref(), world) {
        return None;
    }
    let click = lock(&CLICKABLE).get_mut(&id).and_then(VecDeque::pop_front);
    if click.is_some() {
        PENDING_CLICKS.fetch_sub(1, Ordering::Relaxed);
    }
    click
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
    if !Arc::ptr_eq(&display.get_entity().world.load(), &world) {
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
        PENDING_CLICKS.fetch_add(1, Ordering::Relaxed);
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
    let entry = DISPLAYS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
    drop_clickable(id);
    if let Some(entry) = entry {
        world.remove_entity(entry.entity.as_ref());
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
