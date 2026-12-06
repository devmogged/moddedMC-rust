//! Transient, public visual state for tracked registered mobs.

use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

use moddedmc_api::abi::{self, EntityRef, Str, WorldRef};
use pumpkin_core::{entity::EntityBase, server::Server, world::World};
use pumpkin_protocol::java::client::play::CCustomPayload;
use uuid::Uuid;

const CHANNEL: &str = "moddedmc:mob_presentation";
const REFRESH_TICKS: u64 = 20;

#[derive(Default)]
struct Presentation {
    entity: i32,
    kind: String,
    projectile: bool,
    fallback: Option<(i32, Uuid)>,
    pose: String,
    variant: String,
    overlay: String,
    since: Option<u64>,
    viewers: HashSet<Uuid>,
}

type Presentations = HashMap<(Uuid, Uuid), Presentation>;
static ACTIVE: LazyLock<Mutex<Presentations>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub static TABLE: abi::MobPresentationV1 = abi::MobPresentationV1 {
    size: size_of::<abi::MobPresentationV1>(),
    set,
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
        serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "entity": self.entity,
            "uuid": uuid.to_string(),
            "kind": self.kind,
            "pose": self.pose,
            "variant": self.variant,
            "overlay": self.overlay,
            "age": age.min(u64::from(u32::MAX)),
            "fallback": self.fallback.map(|(id, uuid)| (id, uuid.to_string())),
        }))
        .ok()
    }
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
        let mut current = HashSet::new();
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
        entry.viewers = current;
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
