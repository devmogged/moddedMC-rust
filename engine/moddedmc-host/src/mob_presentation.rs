//! Transient, public visual state for tracked registered mobs.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::abi::{self, EntityRef, Str, WorldRef};
use pumpkin_core::{entity::EntityBase, net::java::JavaClient, server::Server, world::World};
use pumpkin_protocol::java::client::play::CCustomPayload;
use uuid::Uuid;

const CHANNEL: &str = "moddedmc:mob_presentation";
const MAX_PARTS: usize = abi::MAX_MOB_PART_TRANSFORMS;
const MAX_PACKET: usize = 32768;

/// Stable registry identity travels once per pairing, independently of pose leases.
pub fn send_identity(client: &JavaClient, base: &dyn EntityBase) {
    const HEADER: usize = 1 + size_of::<i32>() + 16;
    if client.extension_flags & crate::companion::MOB_IDENTITY == 0 {
        return;
    }
    let kind = if base.get_mob().is_some() {
        crate::mobs::registered_kind(base)
    } else {
        base.named_entity_type()
            .filter(|kind| crate::player_actions::needs_mount_identity(kind))
    };
    let Some(kind) = kind else {
        return;
    };
    let entity = base.get_entity();
    if kind.len() > MAX_PACKET - HEADER {
        return;
    }
    let mut data = Vec::with_capacity(HEADER + kind.len());
    data.push(1);
    data.extend_from_slice(&entity.entity_id.to_be_bytes());
    data.extend_from_slice(entity.entity_uuid.as_bytes());
    data.extend_from_slice(kind.as_bytes());
    let payload = CCustomPayload::new("moddedmc:mob_identity", &data);
    if let Ok(packet) = client.serialize_packet(&payload) {
        client.try_enqueue_packet(packet);
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes &T"
)]
const fn is_default_uv_scale(uv_scale: &[f32; 2]) -> bool {
    uv_scale[0].to_bits() == 1.0f32.to_bits() && uv_scale[1].to_bits() == 1.0f32.to_bits()
}

#[derive(PartialEq, serde::Serialize)]
struct PartSample {
    translation: [f32; 3],
    rotation: [f32; 3],
    scale: [f32; 3],
    #[serde(skip_serializing_if = "is_default_uv_scale")]
    uv_scale: [f32; 2],
    visible: bool,
}

type Parts = BTreeMap<String, PartSample>;

#[derive(PartialEq, serde::Serialize)]
struct ScatterSample {
    part: String,
    first: u32,
    last: u32,
    previous_last: u32,
    seed: u32,
    ticks: u32,
    progress: f32,
    spread: f32,
    bob: f32,
    basis: [f32; 9],
    origin: [f32; 3],
    scale: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
struct ActorStyle {
    version: u8,
    orientation: &'static str,
    material: &'static str,
    argb: u32,
}

const fn decode_actor_style(orientation: u8, material: u8, argb: u32) -> Option<ActorStyle> {
    let orientation = match orientation {
        0 => "motion",
        1 => "upright",
        _ => return None,
    };
    let material = match material {
        0 if argb >> 24 == 255 => "cutout",
        1 => "translucent",
        _ => return None,
    };
    Some(ActorStyle {
        version: 1,
        orientation,
        material,
        argb,
    })
}

#[derive(Default)]
struct Presentation {
    entity: i32,
    kind: String,
    projectile: bool,
    actor_style: Option<ActorStyle>,
    fallback: Option<(i32, Uuid)>,
    pose: String,
    variant: String,
    overlay: String,
    parts: Parts,
    scatter: Option<ScatterSample>,
    since: Option<u64>,
    viewers: Vec<Uuid>,
}

type Presentations = HashMap<(Uuid, Uuid), Presentation>;
static ACTIVE: LazyLock<Mutex<Presentations>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_ACTIVE: AtomicBool = AtomicBool::new(false);

pub static NAMED_ACTOR_TABLE: abi::NamedActorPresentationV1 = abi::NamedActorPresentationV1 {
    size: size_of::<abi::NamedActorPresentationV1>(),
    set: set_named_actor_presentation,
};

pub static TABLE: abi::MobPresentationV1 = abi::MobPresentationV1 {
    size: size_of::<abi::MobPresentationV1>(),
    set,
    set_parts,
    set_scatter,
};

fn valid_name(name: &str) -> bool {
    name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

impl Presentation {
    fn update(&mut self, id: i32, kind: &str, pose: &str, variant: &str) {
        if self.entity == id && self.kind == kind && self.pose == pose && self.variant == variant {
            return;
        }
        if self.entity != id || self.kind != kind {
            self.overlay.clear();
            self.parts.clear();
            self.scatter = None;
            self.actor_style = None;
        }
        self.entity = id;
        kind.clone_into(&mut self.kind);
        pose.clone_into(&mut self.pose);
        variant.clone_into(&mut self.variant);
        self.since = None;
        self.viewers.clear();
    }

    fn actor_style(&mut self, style: Option<ActorStyle>) {
        if self.actor_style != style {
            self.actor_style = style;
            self.viewers.clear();
        }
    }

    fn overlay(&mut self, id: i32, kind: &'static str, overlay: &str) {
        if self.entity != id || self.kind != kind {
            self.update(id, kind, "", "");
        }
        if self.overlay != overlay {
            overlay.clone_into(&mut self.overlay);
            self.viewers.clear();
        }
    }

    fn payload(&self, uuid: Uuid, age: u64) -> Option<Vec<u8>> {
        #[derive(serde::Serialize)]
        struct Payload<'a> {
            version: u8,
            entity: i32,
            uuid: Uuid,
            kind: &'a str,
            pose: &'a str,
            variant: &'a str,
            #[serde(skip_serializing_if = "str::is_empty")]
            overlay: &'a str,
            age: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            actor: Option<&'a ActorStyle>,
            #[serde(skip_serializing_if = "Option::is_none")]
            fallback: Option<(i32, Uuid)>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            parts: &'a Parts,
            #[serde(skip_serializing_if = "Option::is_none")]
            scatter: Option<&'a ScatterSample>,
        }
        let bytes = serde_json::to_vec(&Payload {
            version: 1,
            entity: self.entity,
            uuid,
            kind: &self.kind,
            pose: &self.pose,
            variant: &self.variant,
            overlay: &self.overlay,
            age: age.min(u64::from(u32::MAX)),
            actor: self.actor_style.as_ref(),
            fallback: self.fallback,
            parts: &self.parts,
            scatter: self.scatter.as_ref(),
        })
        .ok()?;
        (bytes.len() <= MAX_PACKET).then_some(bytes)
    }
}

/// Quantize animation part floats to 1e-3 to suppress subnormal decay and float jitter
/// that would otherwise trigger 20 Hz full-JSON presentation rebroadcasts.
fn quantize_part_f32(value: f32) -> f32 {
    let rounded = (value * 1000.0).round() / 1000.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

fn decode_part(part: &abi::MobPartTransform) -> Option<(&str, PartSample)> {
    if part.name.len == 0 || part.name.len > 64 || part.name.ptr.is_null() {
        return None;
    }
    // SAFETY: the caller lends each bounded name with the part slice.
    let name = unsafe { part.name.str() };
    if name.is_empty()
        || !valid_name(name)
        || part
            .translation
            .iter()
            .chain(&part.rotation)
            .any(|v| !v.is_finite() || v.abs() > 4096.0)
        || part
            .scale
            .iter()
            .chain(&part.uv_scale)
            .any(|v| !v.is_finite() || !(0.0..=16.0).contains(v))
    {
        return None;
    }
    Some((
        name,
        PartSample {
            translation: part.translation.map(quantize_part_f32),
            rotation: part.rotation.map(quantize_part_f32),
            scale: part.scale.map(quantize_part_f32),
            uv_scale: part.uv_scale.map(quantize_part_f32),
            visible: part.visible,
        },
    ))
}

fn validate_parts(parts: &[abi::MobPartTransform]) -> bool {
    if parts.len() > MAX_PARTS {
        return false;
    }
    for (index, part) in parts.iter().enumerate() {
        let Some((name, _)) = decode_part(part) else {
            return false;
        };
        if parts[..index].iter().any(|prev| {
            // SAFETY: prior elements were already validated by `decode_part`.
            unsafe { prev.name.str() == name }
        }) {
            return false;
        }
    }
    true
}

fn apply_validated_parts(target: &mut Parts, parts: &[abi::MobPartTransform]) -> bool {
    let same_keys = target.len() == parts.len()
        && parts.iter().all(|part| {
            // SAFETY: `validate_parts` verified every part name and uniqueness.
            target.contains_key(unsafe { part.name.str() })
        });
    if same_keys {
        let mut changed = false;
        for part in parts {
            if let Some((name, sample)) = decode_part(part)
                && let Some(existing) = target.get_mut(name)
                && *existing != sample
            {
                *existing = sample;
                changed = true;
            }
        }
        return changed;
    }
    let mut rebuilt = Parts::new();
    for part in parts {
        if let Some((name, sample)) = decode_part(part) {
            rebuilt.insert(name.to_owned(), sample);
        }
    }
    *target = rebuilt;
    true
}

unsafe extern "C" fn set_parts(
    raw: WorldRef,
    mob: EntityRef,
    parts: *const abi::MobPartTransform,
    count: usize,
) -> bool {
    if count > MAX_PARTS || (count != 0 && parts.is_null()) {
        return false;
    }
    // SAFETY: the caller supplies valid borrowed world/entity handles and a readable part slice.
    let (Some(world), Some(mob), parts) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(mob),
            if count == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(parts, count)
            },
        )
    }) else {
        return false;
    };
    if !validate_parts(parts) {
        return false;
    }
    with_presentation(world, mob, |state, id, kind| {
        if state.entity != id || state.kind != kind {
            state.update(id, kind, "", "");
        }
        if apply_validated_parts(&mut state.parts, parts) {
            state.viewers.clear();
        }
    })
}

fn decode_scatter(sample: &abi::MobPartScatter) -> Option<ScatterSample> {
    if sample.part.len == 0
        || sample.part.len > 64
        || sample.part.ptr.is_null()
        || sample.first == 0
        || sample.last < sample.first
        || !(0.0..=1.0).contains(&sample.progress)
        || !(0.0..=16.0).contains(&sample.spread)
        || !(0.0..=16.0).contains(&sample.bob)
        || sample
            .basis
            .iter()
            .chain(&sample.origin)
            .any(|v| !v.is_finite() || v.abs() > 256.0)
        || sample.scale.iter().any(|v| !(0.0..=16.0).contains(v))
    {
        return None;
    }
    // SAFETY: the caller lends the bounded part name for this call.
    let part = unsafe { sample.part.str() };
    if part.is_empty() || !valid_name(part) {
        return None;
    }
    Some(ScatterSample {
        part: part.to_owned(),
        first: sample.first,
        last: sample.last,
        previous_last: sample.previous_last,
        seed: sample.seed,
        ticks: sample.ticks,
        progress: sample.progress,
        spread: sample.spread,
        bob: sample.bob,
        basis: sample.basis,
        origin: sample.origin,
        scale: sample.scale,
    })
}

unsafe extern "C" fn set_scatter(
    raw: WorldRef,
    mob: EntityRef,
    sample: *const abi::MobPartScatter,
) -> bool {
    // SAFETY: the caller lends live handles and an optional readable sample.
    let (Some(world), Some(mob), sample) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(mob),
            sample.as_ref(),
        )
    }) else {
        return false;
    };
    let scatter = match sample {
        Some(sample) => {
            let Some(scatter) = decode_scatter(sample) else {
                return false;
            };
            Some(scatter)
        }
        None => None,
    };
    with_presentation(world, mob, |state, id, kind| {
        if state.entity != id || state.kind != kind {
            state.update(id, kind, "", "");
        }
        if state.scatter != scatter {
            state.scatter = scatter;
            state.viewers.clear();
        }
    })
}

unsafe extern "C" fn set(raw: WorldRef, mob: EntityRef, pose: Str, variant: Str) -> bool {
    // SAFETY: the world, entity and names are borrowed for this call.
    let (Some(world), Some(mob), pose, variant) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(mob),
            pose.str(),
            variant.str(),
        )
    }) else {
        return false;
    };
    if !valid_name(pose) || !valid_name(variant) {
        return false;
    }
    with_presentation(world, mob, |state, id, kind| {
        state.update(id, kind, pose, variant);
    })
}

pub unsafe extern "C" fn set_overlay(raw: WorldRef, mob: EntityRef, overlay: Str) -> bool {
    // SAFETY: the world, mob and name are borrowed for this call.
    let (Some(world), Some(mob), overlay) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(mob),
            overlay.str(),
        )
    }) else {
        return false;
    };
    valid_name(overlay)
        && with_presentation(world, mob, |state, id, kind| {
            state.overlay(id, kind, overlay);
        })
}

fn with_presentation(
    world: &pumpkin_core::world::World,
    mob: &dyn pumpkin_core::entity::EntityBase,
    apply: impl FnOnce(&mut Presentation, i32, &'static str),
) -> bool {
    let Some(kind) = crate::mobs::registered_kind(mob) else {
        return false;
    };
    let entity = mob.get_entity();
    let id = entity.entity_id;
    let uuid = entity.entity_uuid;
    if world
        .get_entity_by_id(id)
        .is_none_or(|current| current.get_entity().entity_uuid != uuid)
    {
        return false;
    }
    let mut active = crate::lock(&ACTIVE);
    apply(active.entry((world.uuid, uuid)).or_default(), id, kind);
    HAS_ACTIVE.store(true, Ordering::Release);
    true
}

const ACTOR_VISUAL: &str = "moddedmc:actor_visual";

pub fn set_actor_visual(world: &World, visual: &dyn EntityBase, pose: &str) {
    let entity = visual.get_entity();
    let mut active = crate::lock(&ACTIVE);
    active
        .entry((world.uuid, entity.entity_uuid))
        .or_default()
        .update(entity.entity_id, ACTOR_VISUAL, pose, "");
    HAS_ACTIVE.store(true, Ordering::Release);
}

pub fn publish_projectile(projectile: &dyn EntityBase) {
    record_projectile(projectile, "", None);
}

pub unsafe extern "C" fn set_projectile_presentation(
    projectile: EntityRef,
    variant: Str,
    fallback: i32,
) -> bool {
    if variant.len > 64 || (variant.len != 0 && variant.ptr.is_null()) {
        return false;
    }
    // SAFETY: the projectile and variant are borrowed for the call.
    let (Some(projectile), variant) =
        (unsafe { (crate::content::entity(projectile), variant.str()) })
    else {
        return false;
    };
    let entity = projectile.get_entity();
    if !valid_name(variant) || entity.is_removed() || projectile.named_entity_type().is_none() {
        return false;
    }
    let Ok(fallback) = resolve_actor_fallback(entity, fallback) else {
        return false;
    };
    record_projectile(projectile, variant, fallback);
    true
}

fn resolve_actor_fallback(
    entity: &pumpkin_core::entity::Entity,
    fallback: i32,
) -> Result<Option<(i32, Uuid)>, ()> {
    if fallback < 0 {
        return Ok(None);
    }
    let display = entity.world.load().get_entity_by_id(fallback).ok_or(())?;
    let display = display.get_entity();
    if display.entity_type != &pumpkin_data::entity::EntityType::BLOCK_DISPLAY
        || display.is_removed()
    {
        return Err(());
    }
    Ok(Some((fallback, display.entity_uuid)))
}

unsafe extern "C" fn set_named_actor_presentation(
    actor: EntityRef,
    visual: *const abi::NamedActorVisual,
) -> bool {
    // SAFETY: the caller lends this fixed descriptor and actor handle for the call.
    let (Some(actor), Some(visual)) = (unsafe { crate::content::entity(actor) }, unsafe {
        visual.as_ref()
    }) else {
        return false;
    };
    if !(1..=64).contains(&visual.pose.len)
        || visual.pose.ptr.is_null()
        || visual.variant.len > 64
        || (visual.variant.len != 0 && visual.variant.ptr.is_null())
        || visual.fallback < -1
    {
        return false;
    }
    // SAFETY: both bounded byte strings are borrowed by the descriptor.
    let (Ok(pose), Ok(variant)) = (
        std::str::from_utf8(unsafe { visual.pose.bytes() }),
        std::str::from_utf8(unsafe { visual.variant.bytes() }),
    ) else {
        return false;
    };
    let Some(style) = decode_actor_style(visual.orientation, visual.material, visual.argb) else {
        return false;
    };
    let entity = actor.get_entity();
    if !valid_name(pose)
        || !valid_name(variant)
        || entity.is_removed()
        || actor.named_entity_type().is_none()
        || !actor
            .cast_any()
            .is::<pumpkin_core::entity::interaction::InteractionEntity>()
        || entity
            .world
            .load()
            .get_entity_by_id(entity.entity_id)
            .is_none_or(|live| !std::ptr::addr_eq(live.as_ref(), actor))
    {
        return false;
    }
    let Ok(fallback) = resolve_actor_fallback(entity, visual.fallback) else {
        return false;
    };
    record_actor_pose(actor, pose, variant, fallback, Some(style));
    true
}

fn record_projectile(projectile: &dyn EntityBase, variant: &str, fallback: Option<(i32, Uuid)>) {
    record_actor_pose(projectile, "flight", variant, fallback, None);
}

fn record_actor_pose(
    projectile: &dyn EntityBase,
    pose: &str,
    variant: &str,
    fallback: Option<(i32, Uuid)>,
    style: Option<ActorStyle>,
) {
    let Some(kind) = projectile.named_entity_type() else {
        return;
    };
    let entity = projectile.get_entity();
    let world = entity.world.load();
    let mut active = crate::lock(&ACTIVE);
    HAS_ACTIVE.store(true, Ordering::Release);
    let entry = active.entry((world.uuid, entity.entity_uuid)).or_default();
    entry.update(entity.entity_id, kind, pose, variant);
    entry.projectile = true;
    entry.actor_style(style);
    if entry.fallback != fallback {
        entry.fallback = fallback;
        entry.viewers.clear();
    }
}

pub fn tick(server: &Server, time: u64) {
    if !HAS_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let mut active = crate::lock(&ACTIVE);
    if active.is_empty() {
        HAS_ACTIVE.store(false, Ordering::Release);
        return;
    }
    let worlds = server.worlds.load();
    let mut current = Vec::new();
    active.retain(|(world_id, uuid), entry| {
        let Some(world) = worlds.iter().find(|world| world.uuid == *world_id) else {
            return false;
        };
        let tracked = world.entity_tracker.get_tracked_entity(entry.entity);
        let fallback_entity;
        let entity: &dyn EntityBase = if let Some(ref tracked) = tracked
            && !tracked.entity.get_entity().is_removed()
        {
            tracked.entity.as_ref()
        } else if let Some(e) = world.get_entity_by_id(entry.entity) {
            fallback_entity = e;
            fallback_entity.as_ref()
        } else {
            return false;
        };
        let matches_kind = if entry.projectile {
            entity.named_entity_type() == Some(entry.kind.as_str())
        } else if entry.kind == ACTOR_VISUAL {
            crate::actor_visual::horizontal_pose(entity) == Some(entry.pose.as_str())
        } else {
            crate::mobs::registered_kind(entity) == Some(entry.kind.as_str())
        };
        if entity.get_entity().entity_uuid != *uuid || !matches_kind {
            return false;
        }
        let since = *entry.since.get_or_insert(time);
        current.clear();
        if let Some(tracked) = tracked {
            let mut payload = None;
            tracked.for_each_viewer(|id, player| {
                current.push(id);
                if !crate::companion::player_should_refresh_entity_lease(
                    player,
                    time,
                    entry.viewers.contains(&id),
                ) {
                    return;
                }
                let bytes =
                    payload.get_or_insert_with(|| entry.payload(*uuid, time.saturating_sub(since)));
                if let Some(bytes) = bytes {
                    player.try_send_client_packet(&CCustomPayload::new(CHANNEL, bytes));
                }
            });
        }
        std::mem::swap(&mut entry.viewers, &mut current);
        true
    });
    if active.is_empty() {
        HAS_ACTIVE.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Parts, Presentation, apply_validated_parts, decode_actor_style, quantize_part_f32,
        validate_parts,
    };
    use moddedmc_api::abi::{MobPartTransform, Str};
    use uuid::Uuid;

    fn make_part(name: &str, rx: f32) -> MobPartTransform {
        MobPartTransform {
            name: Str::new(name.as_bytes()),
            translation: [0.0, 0.0, 0.0],
            rotation: [rx, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            uv_scale: [1.0, 1.0],
            visible: true,
        }
    }

    #[test]
    fn apply_validated_parts_rejects_duplicates_and_updates_in_place() {
        let dup = [make_part("head", 0.1), make_part("head", 0.2)];
        assert!(!validate_parts(&dup));

        let initial = [make_part("body", 0.0), make_part("head", 0.25)];
        assert!(validate_parts(&initial));
        let mut parts = Parts::new();
        assert!(apply_validated_parts(&mut parts, &initial));
        assert!(!apply_validated_parts(&mut parts, &initial));

        // Sub-milliradian jitter quantizes away and does not mark parts dirty.
        let jittered = [make_part("body", 0.0001), make_part("head", 0.2502)];
        assert!(validate_parts(&jittered));
        assert!(!apply_validated_parts(&mut parts, &jittered));

        // Real change with same key set updates values in place and reports dirty.
        let moved = [make_part("body", 0.0), make_part("head", 0.5)];
        assert!(validate_parts(&moved));
        assert!(apply_validated_parts(&mut parts, &moved));
        assert_eq!(parts["head"].rotation[0], 0.5);

        // Key set change rebuilds cleanly.
        let reduced = [make_part("head", 0.5)];
        assert!(validate_parts(&reduced));
        assert!(apply_validated_parts(&mut parts, &reduced));
        assert_eq!(parts.len(), 1);
    }

    #[test]
    fn named_actor_style_is_bounded_and_does_not_restart_unchanged_pose()
    -> Result<(), Box<dyn std::error::Error>> {
        let opaque = decode_actor_style(1, 0, 0xffff_cc88).ok_or("opaque style missing")?;
        let transparent =
            decode_actor_style(0, 1, 0x4080_4020).ok_or("translucent style missing")?;
        assert!(decode_actor_style(2, 0, u32::MAX).is_none());
        assert!(decode_actor_style(0, 2, u32::MAX).is_none());
        assert!(decode_actor_style(1, 0, 0x00ff_ffff).is_none());
        let mut entry = Presentation::default();
        let uuid = Uuid::from_u128(1);
        entry.update(7, "test:marker", "active", "");
        entry.actor_style(Some(opaque));
        entry.since = Some(12);
        entry.viewers.push(uuid);
        entry.update(7, "test:marker", "active", "");
        entry.actor_style(Some(opaque));
        assert_eq!(entry.viewers, [uuid]);
        assert_eq!(entry.since, Some(12));
        entry.actor_style(Some(transparent));
        assert!(entry.viewers.is_empty());
        assert_eq!(entry.since, Some(12));
        let payload: serde_json::Value =
            serde_json::from_slice(&entry.payload(uuid, 9).ok_or("actor payload missing")?)?;
        assert_eq!(payload["age"], 9);
        assert_eq!(payload["actor"]["version"], 1);
        assert_eq!(payload["actor"]["orientation"], "motion");
        assert_eq!(payload["actor"]["material"], "translucent");
        assert_eq!(payload["actor"]["argb"], 0x4080_4020u32);
        entry.update(7, "test:marker", "fade", "");
        assert_eq!(entry.since, None);
        entry.actor_style(None);
        let legacy: serde_json::Value =
            serde_json::from_slice(&entry.payload(uuid, 0).ok_or("legacy payload missing")?)?;
        assert!(legacy.get("actor").is_none());
        Ok(())
    }

    #[test]
    fn quantizes_subnormal_and_tiny_part_values_to_zero() {
        assert_eq!(quantize_part_f32(1e-12), 0.0);
        assert_eq!(quantize_part_f32(-1e-12).to_bits(), 0.0f32.to_bits());
        assert_eq!(quantize_part_f32(0.0004), 0.0);
        assert_eq!(quantize_part_f32(0.1234), 0.123);
        assert_eq!(quantize_part_f32(-1.2567), -1.257);
    }
}
