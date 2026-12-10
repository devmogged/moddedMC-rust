//! Transient, public visual state for tracked registered mobs.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

use moddedmc_api::abi::{self, EntityRef, Str, WorldRef};
use pumpkin_core::{entity::EntityBase, server::Server, world::World};
use pumpkin_protocol::java::client::play::CCustomPayload;
use uuid::Uuid;

const CHANNEL: &str = "moddedmc:mob_presentation";
const REFRESH_TICKS: u64 = 400;
const MAX_PARTS: usize = abi::MAX_MOB_PART_TRANSFORMS;
const MAX_PACKET: usize = 32768;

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

#[derive(Default)]
struct Presentation {
    entity: i32,
    kind: String,
    projectile: bool,
    fallback: Option<(i32, Uuid)>,
    pose: String,
    variant: String,
    overlay: String,
    parts: Parts,
    scatter: Option<ScatterSample>,
    since: Option<u64>,
    viewers: HashSet<Uuid>,
}

type Presentations = HashMap<(Uuid, Uuid), Presentation>;
static ACTIVE: LazyLock<Mutex<Presentations>> = LazyLock::new(|| Mutex::new(HashMap::new()));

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
        }
        self.entity = id;
        kind.clone_into(&mut self.kind);
        pose.clone_into(&mut self.pose);
        variant.clone_into(&mut self.variant);
        self.since = None;
        self.viewers.clear();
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
            fallback: self.fallback,
            parts: &self.parts,
            scatter: self.scatter.as_ref(),
        })
        .ok()?;
        (bytes.len() <= MAX_PACKET).then_some(bytes)
    }
}

fn decode_parts(parts: &[abi::MobPartTransform]) -> Option<Parts> {
    if parts.len() > MAX_PARTS {
        return None;
    }
    let mut result = Parts::new();
    for part in parts {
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
        if result
            .insert(
                name.to_owned(),
                PartSample {
                    translation: part.translation,
                    rotation: part.rotation,
                    scale: part.scale,
                    uv_scale: part.uv_scale,
                    visible: part.visible,
                },
            )
            .is_some()
        {
            return None;
        }
    }
    Some(result)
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
    let Some(parts) = decode_parts(parts) else {
        return false;
    };
    with_presentation(world, mob, |state, id, kind| {
        if state.entity != id || state.kind != kind {
            state.update(id, kind, "", "");
        }
        if state.parts != parts {
            state.parts = parts;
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
    true
}

const ACTOR_VISUAL: &str = "moddedmc:actor_visual";

pub fn set_actor_visual(world: &World, visual: &dyn EntityBase, pose: &str) {
    let entity = visual.get_entity();
    crate::lock(&ACTIVE)
        .entry((world.uuid, entity.entity_uuid))
        .or_default()
        .update(entity.entity_id, ACTOR_VISUAL, pose, "");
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
    let fallback = if fallback < 0 {
        None
    } else {
        let Some(display) = entity.world.load().get_entity_by_id(fallback) else {
            return false;
        };
        let display = display.get_entity();
        if display.entity_type != &pumpkin_data::entity::EntityType::BLOCK_DISPLAY
            || display.is_removed()
        {
            return false;
        }
        Some((fallback, display.entity_uuid))
    };
    record_projectile(projectile, variant, fallback);
    true
}

fn record_projectile(projectile: &dyn EntityBase, variant: &str, fallback: Option<(i32, Uuid)>) {
    let Some(kind) = projectile.named_entity_type() else {
        return;
    };
    let entity = projectile.get_entity();
    let world = entity.world.load();
    let mut active = crate::lock(&ACTIVE);
    let entry = active.entry((world.uuid, entity.entity_uuid)).or_default();
    entry.update(entity.entity_id, kind, "flight", variant);
    entry.projectile = true;
    if entry.fallback != fallback {
        entry.fallback = fallback;
        entry.viewers.clear();
    }
}

pub fn tick(server: &Server, time: u64) {
    let mut active = crate::lock(&ACTIVE);
    if active.is_empty() {
        return;
    }
    let worlds = server.worlds.load();
    let mut current = HashSet::new();
    active.retain(|(world_id, uuid), entry| {
        let Some(world) = worlds.iter().find(|world| world.uuid == *world_id) else {
            return false;
        };
        let Some(entity) = world.get_entity_by_id(entry.entity) else {
            return false;
        };
        let matches_kind = if entry.projectile {
            entity.named_entity_type() == Some(entry.kind.as_str())
        } else if entry.kind == ACTOR_VISUAL {
            crate::actor_visual::horizontal_pose(entity.as_ref()) == Some(entry.pose.as_str())
        } else {
            crate::mobs::registered_kind(entity.as_ref()) == Some(entry.kind.as_str())
        };
        if entity.get_entity().entity_uuid != *uuid || !matches_kind {
            return false;
        }
        let since = *entry.since.get_or_insert(time);
        let tracked = world.entity_tracker.get_tracked_entity(entry.entity);
        let players = world.players.load();
        current.clear();
        let mut payload = None;
        for player in players.iter() {
            let id = player.gameprofile.id;
            if !tracked
                .as_ref()
                .is_some_and(|tracked| tracked.is_seen_by(&id))
            {
                continue;
            }
            current.insert(id);
            if !time.is_multiple_of(REFRESH_TICKS) && entry.viewers.contains(&id) {
                continue;
            }
            let bytes =
                payload.get_or_insert_with(|| entry.payload(*uuid, time.saturating_sub(since)));
            if let Some(bytes) = bytes {
                player.try_send_client_packet(&CCustomPayload::new(CHANNEL, bytes));
            }
        }
        std::mem::swap(&mut entry.viewers, &mut current);
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::unwrap_used)]
    fn scatter_range_is_compact_validated_and_reset_on_identity_change() {
        let mut sample = abi::MobPartScatter {
            part: Str::new(b"head"),
            first: 56,
            last: 100,
            previous_last: 55,
            seed: 123,
            ticks: 10,
            progress: 0.5,
            spread: 1.6,
            bob: 0.32,
            basis: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            origin: [0.0; 3],
            scale: [1.0; 3],
        };
        let mut entry = Presentation::default();
        entry.update(42, "example:animal", "idle", "");
        entry.scatter = decode_scatter(&sample);
        let uuid = Uuid::new_v4();
        let ordinary = entry.payload(uuid, 0).unwrap();
        sample.last = u32::MAX;
        entry.scatter = decode_scatter(&sample);
        let extreme = entry.payload(uuid, 0).unwrap();
        assert!(extreme.len() <= ordinary.len() + 10);
        let packet: serde_json::Value = serde_json::from_slice(&extreme).unwrap();
        assert_eq!(packet["scatter"]["last"], u32::MAX);
        sample.first = 0;
        assert!(decode_scatter(&sample).is_none());
        sample.first = 56;
        sample.bob = f32::NAN;
        assert!(decode_scatter(&sample).is_none());
        entry.update(43, "example:animal", "idle", "");
        assert!(entry.scatter.is_none());
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn state_changes_restart_the_pose_and_refreshes_do_not() {
        let mut entry = Presentation::default();
        entry.update(42, "example:animal", "walk", "adult");
        entry.since = Some(10);
        let player = Uuid::new_v4();
        entry.viewers.insert(player);
        entry.update(42, "example:animal", "walk", "adult");
        assert_eq!(entry.since, Some(10));
        assert!(entry.viewers.contains(&player));
        entry.update(42, "example:animal", "bite", "adult");
        assert_eq!(entry.since, None);
        assert!(entry.viewers.is_empty());
        let packet: serde_json::Value =
            serde_json::from_slice(&entry.payload(player, 3).unwrap()).unwrap();
        assert_eq!(packet["entity"], 42);
        assert_eq!(packet["pose"], "bite");
        assert_eq!(packet["uuid"], player.to_string());
        assert_eq!(packet["age"], 3);
    }

    #[test]
    fn rejects_unbounded_and_non_identifier_names() {
        assert!(valid_name(""));
        assert!(valid_name("run.fast"));
        assert!(!valid_name("a/b"));
        assert!(!valid_name("a".repeat(65).as_str()));
    }

    #[test]
    fn overlay_refreshes_viewers_without_restarting_the_pose() {
        let mut entry = Presentation::default();
        entry.update(42, "example:animal", "walk", "adult");
        entry.since = Some(10);
        entry.viewers.insert(Uuid::new_v4());
        entry.overlay(42, "example:animal", "markings");
        assert_eq!(entry.since, Some(10));
        assert_eq!(entry.pose, "walk");
        assert_eq!(entry.overlay, "markings");
        assert!(entry.viewers.is_empty());
        entry.update(42, "example:animal", "bite", "adult");
        assert_eq!(entry.overlay, "markings");
        entry.overlay(42, "example:animal", "");
        assert!(entry.overlay.is_empty());
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn dynamic_parts_are_bounded_and_replayed_without_resetting_pose() {
        let sample = abi::MobPartTransform {
            name: Str::new(b"head"),
            translation: [1.0, -3.0, 0.0],
            rotation: [0.0, 0.5, 0.0],
            scale: [1.0, 0.5, 2.0],
            uv_scale: [2.0, 1.0],
            visible: false,
        };
        assert!(decode_parts(&[sample, sample]).is_none());
        for invalid in [
            abi::MobPartTransform {
                name: Str::EMPTY,
                ..sample
            },
            abi::MobPartTransform {
                translation: [f32::NAN; 3],
                ..sample
            },
            abi::MobPartTransform {
                rotation: [4097.0; 3],
                ..sample
            },
            abi::MobPartTransform {
                scale: [-1.0; 3],
                ..sample
            },
        ] {
            assert!(decode_parts(&[invalid]).is_none());
        }
        assert!(decode_parts(&[sample; MAX_PARTS + 1]).is_none());
        let mut entry = Presentation::default();
        entry.update(42, "example:animal", "idle", "adult");
        entry.since = Some(10);
        entry.parts = decode_parts(&[sample]).unwrap();
        let uuid = Uuid::new_v4();
        let packet: serde_json::Value =
            serde_json::from_slice(&entry.payload(uuid, 6).unwrap()).unwrap();
        assert_eq!(
            packet["parts"]["head"]["translation"],
            serde_json::json!([1.0, -3.0, 0.0])
        );
        assert_eq!(packet["parts"]["head"]["visible"], false);
        assert_eq!(packet["age"], 6);
        entry.update(42, "example:animal", "bite", "adult");
        assert_eq!(entry.parts.len(), 1);
        entry.update(43, "example:animal", "idle", "adult");
        assert!(entry.parts.is_empty());
        let packet: serde_json::Value =
            serde_json::from_slice(&entry.payload(uuid, 0).unwrap()).unwrap();
        assert!(packet.get("parts").is_none());
    }
}
