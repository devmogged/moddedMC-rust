//! Native item and text display state and callbacks.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, Weak, atomic::Ordering},
};

use moddedmc_api::abi::{self, Sink, Str, WorldRef};
use pumpkin_core::{
    entity::{
        Entity, EntityBase,
        decoration::display::{ItemDisplayEntity, TextDisplayEntity},
    },
    world::World,
};
use pumpkin_data::{data_component_impl::CustomDataImpl, entity::EntityType};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_util::{
    math::{position::BlockPos, vector3::Vector3},
    text::{TextComponent, color::RGBColor},
};

use crate::content::{shared, world};

use super::{finite, read_stack, stack_image};

/// Vanilla `Display.TELEPORT_DURATION` is clamped to this.
const MAX_TELEPORT_DURATION: i32 = 59;
/// Vanilla `ItemDisplayContext.ON_SHELF`, the highest id.
const MAX_DISPLAY_CONTEXT: u8 = 9;
const ITEM_DISPLAY_ALTERNATIVE_KEY: &str = "moddedmc:item_display_alternative";

struct TrackedItemDisplay {
    entity: Weak<ItemDisplayEntity>,
    last_position: Vector3<f64>,
    last_display: Option<abi::ItemDisplay>,
    spin: crate::display_spin::SpinTracker,
}

static DISPLAYS: LazyLock<Mutex<HashMap<i32, TrackedItemDisplay>>> = LazyLock::new(Mutex::default);

fn insert_display(
    id: i32,
    display: &Arc<ItemDisplayEntity>,
    position: Vector3<f64>,
    shown: Option<abi::ItemDisplay>,
) {
    let mut displays = crate::lock(&DISPLAYS);
    if displays.len() >= 64 && displays.len() == displays.capacity() {
        displays.retain(|_, entry| {
            entry
                .entity
                .upgrade()
                .is_some_and(|e| !e.display.entity.removed.load(Ordering::Relaxed))
        });
    }
    displays.insert(
        id,
        TrackedItemDisplay {
            entity: Arc::downgrade(display),
            last_position: position,
            last_display: shown,
            spin: crate::display_spin::SpinTracker::default(),
        },
    );
}

/// Validated display fields, or `None` when any is out of range.
fn display(display: *const abi::ItemDisplay) -> Option<(Vector3<f64>, abi::ItemDisplay)> {
    // SAFETY: the caller borrows the display for this call.
    let display = *unsafe { display.as_ref() }?;
    let position = finite(abi::Vec3(display.position))?;
    let valid = display.rotation.iter().all(|value| value.is_finite())
        && display.scale.is_finite()
        && display.context <= MAX_DISPLAY_CONTEXT
        && (0..=MAX_TELEPORT_DURATION).contains(&display.interpolation);
    valid.then_some((position, display))
}

fn apply(entity: &ItemDisplayEntity, display: &abi::ItemDisplay) {
    let shown = &entity.display;
    shown.set_teleport_duration(display.interpolation);
    shown.set_left_rotation(display.rotation);
    shown.set_scale(Vector3::new(display.scale, display.scale, display.scale));
    entity.set_item_display_mode(display.context);
}

fn apply_diff(entity: &ItemDisplayEntity, previous: &abi::ItemDisplay, display: &abi::ItemDisplay) {
    let shown = &entity.display;
    if previous.interpolation != display.interpolation {
        shown.set_teleport_duration(display.interpolation);
    }
    if previous.rotation != display.rotation {
        shown.set_left_rotation(display.rotation);
    }
    if previous.scale.to_bits() != display.scale.to_bits() {
        shown.set_scale(Vector3::new(display.scale, display.scale, display.scale));
    }
    if previous.context != display.context {
        entity.set_item_display_mode(display.context);
    }
}

fn position_changed(a: Vector3<f64>, b: Vector3<f64>) -> bool {
    (a.x - b.x).abs() > 1e-4 || (a.y - b.y).abs() > 1e-4 || (a.z - b.z).abs() > 1e-4
}

fn live(id: i32) -> Option<Arc<ItemDisplayEntity>> {
    let mut displays = crate::lock(&DISPLAYS);
    let entity = displays.get(&id)?.entity.upgrade();
    let Some(entity) = entity.filter(|e| !e.display.entity.removed.load(Ordering::Relaxed)) else {
        displays.remove(&id);
        return None;
    };
    Some(entity)
}

fn live_with_previous(
    id: i32,
    new_pos: Vector3<f64>,
    new_display: abi::ItemDisplay,
) -> Option<(
    Arc<ItemDisplayEntity>,
    Vector3<f64>,
    Option<abi::ItemDisplay>,
)> {
    let mut displays = crate::lock(&DISPLAYS);
    let entry = displays.get_mut(&id)?;
    let entity = entry.entity.upgrade();
    let Some(entity) = entity.filter(|e| !e.display.entity.removed.load(Ordering::Relaxed)) else {
        displays.remove(&id);
        return None;
    };
    let prev_pos = entry.last_position;
    let shared_world = entity.display.entity.world.load();
    let stopped_spin = entry.spin.stop(&shared_world, id);
    let prev_display = (!stopped_spin).then_some(entry.last_display).flatten();
    if position_changed(prev_pos, new_pos) {
        entry.last_position = new_pos;
    }
    entry.last_display = Some(new_display);
    Some((entity, prev_pos, prev_display))
}

unsafe extern "C" fn spawn_item(raw: WorldRef, stack: Str, shown: *const abi::ItemDisplay) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(stack), Some((position, shown))) = (
        unsafe { world(raw) }.and_then(shared),
        read_stack(stack),
        display(shown),
    ) else {
        return 0;
    };
    let entity = Entity::new(world.clone(), position, &EntityType::ITEM_DISPLAY);
    entity.set_has_no_gravity(true);
    let id = entity.entity_id;
    let display = ItemDisplayEntity::transient(entity);
    display.init_data_tracker();
    display.set_item(stack);
    apply(&display, &shown);
    world.spawn_entity_non_save(display.clone());
    insert_display(id, &display, position, Some(shown));
    id
}

unsafe extern "C" fn update(raw: WorldRef, id: i32, shown: *const abi::ItemDisplay) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(_), Some((position, shown))) = (unsafe { world(raw) }, display(shown)) else {
        return false;
    };
    let Some((entity, prev_pos, prev_display)) = live_with_previous(id, position, shown) else {
        return false;
    };
    if let Some(prev_display) = prev_display {
        apply_diff(&entity, &prev_display, &shown);
    } else {
        apply(&entity, &shown);
    }
    if position_changed(prev_pos, position) {
        entity.display.entity.set_pos(position);
    }
    true
}

unsafe extern "C" fn update_item_interpolated(
    raw: WorldRef,
    id: i32,
    shown: *const abi::ItemDisplay,
    duration: i32,
) -> bool {
    // SAFETY: the world and transform are borrowed for this call.
    let (Some(world), Some((position, shown))) = (unsafe { world(raw) }, display(shown)) else {
        return false;
    };
    if !(0..=1200).contains(&duration) {
        return false;
    }
    let Some((entity, spin_outcome, prev_display, pos_changed)) = ({
        let mut displays = crate::lock(&DISPLAYS);
        let Some(entry) = displays.get_mut(&id) else {
            return false;
        };
        let Some(entity) = entry
            .entity
            .upgrade()
            .filter(|e| !e.display.entity.removed.load(Ordering::Relaxed))
        else {
            displays.remove(&id);
            crate::display_spin::remove_entity(id);
            return false;
        };
        let shared_world = entity.display.entity.world.load();
        if !std::ptr::eq(world, shared_world.as_ref()) {
            return false;
        }
        let prev_pos = entry.last_position;
        let prev_display = entry.last_display;
        let pos_changed = position_changed(prev_pos, position);
        let now = shared_world.get_world_age();
        let sample = crate::display_spin::PoseSample {
            position: [position.x, position.y, position.z],
            translation: [0.0, 0.0, 0.0],
            rotation: shown.rotation,
            scale: [shown.scale, shown.scale, shown.scale],
            brightness: i32::from(shown.context),
            transform_interpolation: duration,
            position_interpolation: shown.interpolation,
        };
        let spin_outcome = entry.spin.observe(&shared_world, id, now, sample);
        entry.last_position = position;
        entry.last_display = Some(shown);
        Some((entity, spin_outcome, prev_display, pos_changed))
    }) else {
        return false;
    };
    match spin_outcome {
        crate::display_spin::SpinOutcome::Offloaded => {}
        crate::display_spin::SpinOutcome::StoppedAndRestore => {
            apply(&entity, &shown);
            entity.display.set_interpolation_duration(duration);
            entity.display.restart_interpolation();
            entity.display.entity.set_pos(position);
        }
        crate::display_spin::SpinOutcome::PassThrough => {
            if let Some(prev) = prev_display {
                apply_diff(&entity, &prev, &shown);
            } else {
                apply(&entity, &shown);
            }
            entity.display.set_interpolation_duration(duration);
            entity.display.restart_interpolation();
            if pos_changed {
                entity.display.entity.set_pos(position);
            }
        }
    }
    true
}

unsafe extern "C" fn set_item(raw: WorldRef, id: i32, stack: Str) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(_), Some(entity), Some(stack)) = (unsafe { world(raw) }, live(id), read_stack(stack))
    else {
        return false;
    };
    entity.set_item(stack);
    true
}

unsafe extern "C" fn decorate_item_display(
    stack: Str,
    preference: Str,
    alternative: *const abi::ItemDisplayAlternative,
    out: Sink,
) -> bool {
    if !(1..=128).contains(&preference.len) || preference.ptr.is_null() {
        return false;
    }
    // SAFETY: the name and alternative are borrowed for this synchronous call.
    let (preference, alternative) = unsafe { (preference.str(), alternative.as_ref()) };
    let (Some(mut stack), Some(pose)) = (read_stack(stack), alternative) else {
        return false;
    };
    let rotation_length_squared: f32 = pose.rotation.iter().map(|value| value * value).sum();
    if !crate::content_pack::valid_model(preference)
        || !pose.translation.iter().all(|value| value.abs() <= 16.0)
        || !(0.999..=1.001).contains(&rotation_length_squared)
        || !(0.0..=64.0).contains(&pose.scale)
        || pose.context > MAX_DISPLAY_CONTEXT
    {
        return false;
    }
    let mut metadata = NbtCompound::new();
    metadata.put_string("preference", preference.to_owned());
    metadata.put_list("translation", pose.translation.map(NbtTag::Float).to_vec());
    metadata.put_list("left_rotation", pose.rotation.map(NbtTag::Float).to_vec());
    metadata.put_float("scale", pose.scale);
    metadata.put_byte("context", pose.context as i8);

    let mut custom = stack
        .get_data_component::<CustomDataImpl>()
        .map_or_else(NbtCompound::new, |data| data.data.clone());
    custom.put(ITEM_DISPLAY_ALTERNATIVE_KEY, NbtTag::Compound(metadata));
    stack.set_data_component(CustomDataImpl::new(custom));
    let Some(bytes) = stack_image(&stack).filter(|bytes| bytes.len() <= abi::MAX_STACK_BYTES)
    else {
        return false;
    };
    // SAFETY: output bytes are borrowed until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

pub static ITEM_DISPLAY_ALTERNATIVES_TABLE: abi::ItemDisplayAlternativesV1 =
    abi::ItemDisplayAlternativesV1 {
        size: size_of::<abi::ItemDisplayAlternativesV1>(),
        decorate: decorate_item_display,
    };

unsafe extern "C" fn remove(raw: WorldRef, id: i32) {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return;
    };
    let entity = crate::lock(&DISPLAYS)
        .remove(&id)
        .and_then(|entry| entry.entity.upgrade());
    if let Some(entity) = entity {
        world.remove_entity(entity.as_ref());
    }
}

static TEXT_DISPLAYS: LazyLock<Mutex<HashMap<abi::TextDisplayHandle, Weak<TextDisplayEntity>>>> =
    LazyLock::new(Mutex::default);

fn valid_display_transform(t: &abi::BlockDisplay) -> bool {
    let bounded = |v: &f32| v.is_finite() && v.abs() <= 1024.0;
    t.position
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 30_000_000.0)
        && t.translation.iter().all(bounded)
        && t.scale.iter().all(bounded)
        && t.rotation.iter().all(|v| v.is_finite())
        && (t.rotation.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() <= 0.01
        && (0..=1200).contains(&t.transform_interpolation)
        && (0..=MAX_TELEPORT_DURATION).contains(&t.position_interpolation)
        && (t.brightness == -1 || t.brightness & !(0xF << 4 | 0xF << 20) == 0)
}

fn valid_text_display(shown: &abi::TextDisplay) -> bool {
    valid_display_transform(&shown.transform)
        && shown.billboard <= 3
        && shown.alignment <= 2
        && shown.flags & !7 == 0
        && (1..=4096).contains(&shown.line_width)
}

unsafe extern "C" fn spawn_item_transformed(
    raw: WorldRef,
    stack: Str,
    shown: *const abi::BlockDisplay,
    context: u8,
) -> i32 {
    // SAFETY: world and transform are borrowed for the call.
    let (Some(world), Some(stack), Some(shown)) = (
        unsafe { world(raw) }.and_then(shared),
        read_stack(stack),
        unsafe { shown.as_ref() },
    ) else {
        return 0;
    };
    let [x, y, z] = shown.position;
    let pos = Vector3::new(x, y, z);
    if context > MAX_DISPLAY_CONTEXT
        || !valid_display_transform(shown)
        || !loaded_position(&world, pos)
    {
        return 0;
    }
    let entity = Entity::new(world.clone(), pos, &EntityType::ITEM_DISPLAY);
    entity.set_has_no_gravity(true);
    let id = entity.entity_id;
    let display = ItemDisplayEntity::transient(entity);
    display.init_data_tracker();
    display.set_item(stack);
    display.set_item_display_mode(context);
    let [x, y, z] = shown.translation;
    let [sx, sy, sz] = shown.scale;
    display.display.set_translation(Vector3::new(x, y, z));
    display.display.set_left_rotation(shown.rotation);
    display.display.set_scale(Vector3::new(sx, sy, sz));
    display
        .display
        .set_interpolation_duration(shown.transform_interpolation);
    display
        .display
        .set_teleport_duration(shown.position_interpolation);
    display.display.set_interpolation_start_delta_ticks(0);
    display.display.set_brightness(shown.brightness);
    world.spawn_entity_non_save(display.clone());
    insert_display(id, &display, pos, None);
    id
}

fn loaded_position(world: &World, pos: Vector3<f64>) -> bool {
    let block = BlockPos::floored_v(pos);
    world.is_in_build_limit(block) && world.level.is_chunk_loaded(&block.chunk_position())
}

fn text_component(text: Str, color: u32) -> Option<TextComponent> {
    if text.len > 4096 || (text.len != 0 && text.ptr.is_null()) || color > 0xff_ffff {
        return None;
    }
    // SAFETY: the caller borrows the bytes for this call.
    let text = std::str::from_utf8(unsafe { text.bytes() }).ok()?;
    let [_, r, g, b] = color.to_be_bytes();
    Some(TextComponent::text(text.to_owned()).color_rgb(RGBColor::new(r, g, b)))
}

fn apply_text(entity: &TextDisplayEntity, shown: &abi::TextDisplay) {
    let t = &shown.transform;
    let [x, y, z] = t.translation;
    let [sx, sy, sz] = t.scale;
    entity.display.set_translation(Vector3::new(x, y, z));
    entity.display.set_left_rotation(t.rotation);
    entity.display.set_scale(Vector3::new(sx, sy, sz));
    entity
        .display
        .set_interpolation_duration(t.transform_interpolation);
    entity
        .display
        .set_teleport_duration(t.position_interpolation);
    entity.display.set_interpolation_start_delta_ticks(0);
    entity.display.set_brightness(t.brightness);
    entity.display.set_billboard(shown.billboard);
    entity.set_alignment(shown.alignment);
    entity.set_text_opacity(shown.opacity as i8);
    entity.set_background_color(shown.background as i32);
    entity.set_line_width(shown.line_width);
    entity.set_shadow(shown.flags & 1 != 0);
    entity.set_see_through(shown.flags & 2 != 0);
    entity.set_use_default_background(shown.flags & 4 != 0);
}

fn live_text(world: &World, id: abi::TextDisplayHandle) -> Option<Arc<TextDisplayEntity>> {
    let mut displays = crate::lock(&TEXT_DISPLAYS);
    let entity = displays.get(&id)?.upgrade();
    let Some(entity) = entity.filter(|e| !e.get_entity().removed.load(Ordering::Relaxed)) else {
        displays.remove(&id);
        return None;
    };
    std::ptr::eq(entity.get_entity().world.load().as_ref(), world).then_some(entity)
}

unsafe extern "C" fn spawn_text(
    raw: WorldRef,
    text: Str,
    color: u32,
    shown: *const abi::TextDisplay,
    out: *mut abi::TextDisplayHandle,
) -> bool {
    // SAFETY: the world, settings and output are borrowed for this call.
    let (Some(world), Some(shown), Some(out), Some(text)) = (
        unsafe { world(raw) }.and_then(shared),
        unsafe { shown.as_ref() },
        unsafe { out.as_mut() },
        text_component(text, color),
    ) else {
        return false;
    };
    let [x, y, z] = shown.transform.position;
    let pos = Vector3::new(x, y, z);
    if !valid_text_display(shown) || !loaded_position(&world, pos) {
        return false;
    }
    let entity = Entity::new(world.clone(), pos, &EntityType::TEXT_DISPLAY);
    entity.set_has_no_gravity(true);
    let display = TextDisplayEntity::transient(entity);
    display.init_data_tracker();
    display.set_text(text);
    apply_text(&display, shown);
    world.spawn_entity_non_save(display.clone());
    let mut displays = crate::lock(&TEXT_DISPLAYS);
    if displays.len() >= 64 && displays.len() == displays.capacity() {
        displays.retain(|_, weak| {
            weak.upgrade()
                .is_some_and(|e| !e.get_entity().removed.load(Ordering::Relaxed))
        });
        if displays.capacity() > 128 && displays.len().saturating_mul(4) < displays.capacity() {
            displays.shrink_to_fit();
        }
    }
    let id = abi::TextDisplayHandle(*uuid::Uuid::new_v4().as_bytes());
    displays.insert(id, Arc::downgrade(&display));
    *out = id;
    true
}

unsafe extern "C" fn update_text(
    raw: WorldRef,
    id: abi::TextDisplayHandle,
    shown: *const abi::TextDisplay,
) -> bool {
    // SAFETY: the world and settings are borrowed for this call.
    let (Some(world), Some(shown)) = (unsafe { world(raw) }, unsafe { shown.as_ref() }) else {
        return false;
    };
    let [x, y, z] = shown.transform.position;
    let pos = Vector3::new(x, y, z);
    if !valid_text_display(shown) || !loaded_position(world, pos) {
        return false;
    }
    let Some(entity) = live_text(world, id) else {
        return false;
    };
    apply_text(&entity, shown);
    entity.get_entity().set_pos(pos);
    true
}

unsafe extern "C" fn set_text(
    raw: WorldRef,
    id: abi::TextDisplayHandle,
    text: Str,
    color: u32,
) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(text)) = (unsafe { world(raw) }, text_component(text, color)) else {
        return false;
    };
    let Some(entity) = live_text(world, id) else {
        return false;
    };
    entity.set_text(text);
    true
}

unsafe extern "C" fn remove_text(raw: WorldRef, id: abi::TextDisplayHandle) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(entity) = live_text(world, id) else {
        return false;
    };
    crate::lock(&TEXT_DISPLAYS).remove(&id);
    world.remove_entity(entity.as_ref());
    true
}

unsafe extern "C" fn set_item_billboard(raw: WorldRef, id: i32, mode: u8) -> bool {
    // SAFETY: the world is borrowed for the call.
    let (Some(world), Some(entity)) = (unsafe { world(raw) }, live(id)) else {
        return false;
    };
    if mode > 3 || !std::ptr::eq(world, entity.display.entity.world.load().as_ref()) {
        return false;
    }
    entity.display.set_billboard(mode);
    true
}

pub static DISPLAYS_TABLE: abi::DisplaysV1ItemTransform = abi::DisplaysV1ItemTransform {
    base: abi::DisplaysV1ItemInterpolation {
        base: abi::DisplaysV1ItemBillboard {
            base: abi::DisplaysV1Text {
                base: abi::DisplaysV1 {
                    size: size_of::<abi::DisplaysV1ItemTransform>(),
                    spawn_item,
                    update,
                    set_item,
                    remove,
                },
                spawn_text,
                update_text,
                set_text,
                remove_text,
            },
            set_item_billboard,
        },
        update_item_interpolated,
    },
    spawn_item_transformed,
};
