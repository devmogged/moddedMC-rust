//! Stationary Skyfall damage and visual actors from Saints Dragons 0.9.88.
use super::{Effect, spawn, spawn_with_uuid, uuid};
use crate::{ENTITIES, MOBS, abilities, vfx};
use moddedmc_api::{
    content::World,
    entities::{ENTITY_LIVING, Entity, EntityChange, SET_MOTION},
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

const DURATION: u32 = 20;
const MAX_RADIUS: f64 = 48.0;
const DEFAULT_DAMAGE: f32 = 100.0;
const FIRE_TICKS: u32 = 8 * 20;

#[derive(Serialize, Deserialize)]
pub(crate) struct Nova {
    owner: Option<[u8; 16]>,
    age: u32,
}

// Java saves only Age and Owner. Damage and the per-entity hit set reset when
// the actor is reconstructed from disk.
struct Runtime {
    damage: f32,
    hit: HashSet<[u8; 16]>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            damage: DEFAULT_DAMAGE,
            hit: HashSet::new(),
        }
    }
}

static NOVAS: LazyLock<Mutex<HashMap<[u8; 16], Runtime>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static RINGS: LazyLock<Mutex<HashMap<[u8; 16], i32>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Serialize, Deserialize)]
pub(crate) struct Ring {
    age: u32,
}

pub(crate) fn spawn_nova(world: World<'_>, mob: Entity<'_>, at: [f64; 3], air: bool) {
    let owner = MOBS.get().and_then(|mobs| mobs.uuid(mob));
    let id = uuid();
    NOVAS.lock().unwrap_or_else(|e| e.into_inner()).insert(
        id,
        Runtime {
            damage: crate::dragon_config::damage("ignivorus", "ultimate", 200.0),
            ..Default::default()
        },
    );
    if !spawn_with_uuid(
        world,
        id,
        [at[0], at[1] + 1.0, at[2]],
        1.0,
        1.0,
        Effect::Skyfall(Nova { owner, age: 0 }),
    ) {
        NOVAS.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    }
    if !air {
        spawn(
            world,
            [at[0], at[1] + 0.1, at[2]],
            1.0,
            0.1,
            Effect::SkyfallRing(Ring { age: 0 }),
        );
    }
}

fn radius(age: u32) -> Option<f64> {
    (1..DURATION)
        .contains(&age)
        .then(|| f64::from(age as f32 / DURATION as f32) * MAX_RADIUS)
}

fn delta(center: [f64; 3], target: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| target[i] - center[i])
}

fn length_squared(v: [f64; 3]) -> f64 {
    v.iter().map(|x| x * x).sum()
}

fn knockback(offset: [f64; 3]) -> [f64; 3] {
    let len = length_squared(offset).sqrt();
    let factor = if len < 1.0e-4 { 0.0 } else { 1.2 / len };
    [offset[0] * factor, 0.4, offset[2] * factor]
}

impl Nova {
    pub(super) fn event(&mut self, event: &Event<'_>) -> bool {
        let id = event.actor.uuid;
        if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
            NOVAS.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            return false;
        }
        if event.phase != Phase::Tick {
            return true;
        }
        self.age += 1;
        let Some(radius) = radius(self.age) else {
            NOVAS.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            event.actor.entity.discard();
            return false;
        };
        let mut runtime = NOVAS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id)
            .unwrap_or_default();
        self.damage_targets(event, radius, &mut runtime);
        NOVAS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, runtime);
        true
    }

    fn damage_targets(&self, event: &Event<'_>, radius: f64, runtime: &mut Runtime) {
        let (Some(entities), Some(mobs), Some(view)) =
            (ENTITIES.get(), MOBS.get(), event.actor.entity.view())
        else {
            return;
        };
        let world = event.world;
        let center = view.position;
        let owner = self.owner.and_then(|uuid| mobs.by_uuid(world, &uuid));
        for id in entities.entities_in(
            world,
            [
                center[0] - radius - 0.5,
                center[1] - radius,
                center[2] - radius - 0.5,
            ],
            [
                center[0] + radius + 0.5,
                center[1] + radius + 1.0,
                center[2] + radius + 0.5,
            ],
            event.actor.entity.id(),
        ) {
            entities.with_entity(world, id, |target| {
                let (Some(uuid), Some(view)) = (mobs.uuid(target), target.view()) else {
                    return;
                };
                let offset = delta(center, view.position);
                if Some(uuid) == self.owner
                    || runtime.hit.contains(&uuid)
                    || target.is_attackable() != Some(true)
                    || abilities::fire_immune(target)
                    || (mobs.kind(target) == Some("saintsdragons:ignivorus")
                        && crate::eggs::is_juvenile(target))
                    || length_squared(offset) > radius * radius
                {
                    return;
                }
                let mut living_owner = None;
                if let Some(owner_id) = owner {
                    let protected = entities
                        .with_entity(world, owner_id, |mob| {
                            if mob.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0) {
                                living_owner = Some(owner_id);
                            }
                            mobs.passengers(mob).contains(&id)
                                || (mobs.kind(mob) == Some("saintsdragons:ignivorus")
                                    && abilities::impact_ally(world, mob, target))
                        })
                        .unwrap_or(false);
                    if protected {
                        return;
                    }
                }
                if let Some(owner_id) = living_owner {
                    target.hurt_by(owner_id, "minecraft:mob_attack", runtime.damage);
                } else {
                    target.hurt("minecraft:generic", runtime.damage);
                }
                // Java applies fire, additive push and the UUID hit marker even
                // when the damage call returns false (e.g. invulnerability).
                mobs.set_on_fire(target, FIRE_TICKS);
                let impulse = knockback(offset);
                let motion = target.view().map_or(view.motion, |v| v.motion);
                target.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: std::array::from_fn(|i| motion[i] + impulse[i]),
                    ..Default::default()
                });
                runtime.hit.insert(uuid);
            });
        }
    }
}

impl Ring {
    pub(super) fn event(&mut self, event: &Event<'_>) -> bool {
        let id = event.actor.uuid;
        if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
            self.remove_display(event);
            return false;
        }
        if event.phase == Phase::Used {
            return false;
        }
        if event.phase == Phase::Tick {
            self.age += 1;
        }
        if self.age >= DURATION {
            self.remove_display(event);
            event.actor.entity.discard();
            return false;
        }
        let mut displays = RINGS.lock().unwrap_or_else(|e| e.into_inner());
        if let std::collections::hash_map::Entry::Vacant(entry) = displays.entry(id)
            && let Some(view) = event.actor.entity.view()
            && let Some(display) = vfx::skyfall_ring(event.world, view.position, self.age)
        {
            entry.insert(display);
        }
        true
    }

    fn remove_display(&self, event: &Event<'_>) {
        if let Some(id) = RINGS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&event.actor.uuid)
        {
            vfx::remove(event.world, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nova_only_damages_on_ticks_one_through_nineteen() {
        assert_eq!(radius(0), None);
        assert!((radius(1).unwrap() - 2.4).abs() < 1.0e-6);
        assert_eq!(radius(10), Some(24.0));
        assert!((radius(19).unwrap() - 45.6).abs() < 1.0e-6);
        assert_eq!(radius(20), None);
        assert_eq!(radius(21), None);
        assert_eq!(FIRE_TICKS, 160);
    }

    #[test]
    fn nova_uses_three_dimensional_distance_and_fixed_vertical_push() {
        assert_eq!(length_squared(delta([0.0; 3], [3.0, 4.0, 0.0])), 25.0);
        let push = knockback([3.0, 4.0, 0.0]);
        assert!((push[0] - 0.72).abs() < 1.0e-10);
        assert_eq!(push[1], 0.4);
        assert_eq!(knockback([0.0; 3]), [0.0, 0.4, 0.0]);
    }

    #[test]
    fn saved_nova_keeps_owner_and_age_but_resets_runtime_damage_and_hits() {
        let nova = Nova {
            owner: Some([7; 16]),
            age: 12,
        };
        let bytes = serde_json::to_vec(&nova).unwrap();
        let loaded: Nova = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(loaded.owner, nova.owner);
        assert_eq!(loaded.age, 12);
        let mut runtime = Runtime::default();
        assert_eq!(runtime.damage, 100.0);
        assert!(runtime.hit.insert([2; 16]));
        assert!(!runtime.hit.insert([2; 16]));
        assert!(Runtime::default().hit.is_empty());
    }
}
