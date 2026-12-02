//! StegonautGroundChunkEntity: saved projectile with the block under the dragon.
use crate::{CONTENT, EFFECTS, ENTITIES, MOBS, abilities, flight};
use moddedmc_api::{
    InterfaceUnavailable,
    block_displays::{BlockDisplay, BlockDisplays},
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, Entity, EntityChange, SET_MOTION},
    mobs::ProjectileStep,
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};

const SCALE: f32 = 1.2;
const RADIUS: f64 = 3.2;
const LIFETIME: u32 = 80;
static BLOCKS: OnceLock<BlockDisplays> = OnceLock::new();
static DISPLAYS: LazyLock<Mutex<HashMap<[u8; 16], i32>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
// Java keeps the owner only in memory, not in the projectile's NBT.
static OWNERS: LazyLock<Mutex<HashMap<[u8; 16], [u8; 16]>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = BLOCKS.set(moddedmc_api::block_displays::require()?);
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub(crate) struct GroundChunk {
    state: u32,
    damage: f32,
    motion: [f64; 3],
    age: u32,
}

fn is_air(state: u32) -> bool {
    CONTENT.get().is_some_and(|content| {
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
            .iter()
            .any(|id| content.state(id) == Some(state))
    })
}

fn ground_state(world: World<'_>, position: [f64; 3]) -> Option<u32> {
    let content = CONTENT.get()?;
    let mut below = flight::cell(position);
    below.y -= 1;
    let mut state = [0];
    if world.read(&[below], &mut state) && !is_air(state[0]) {
        return Some(state[0]);
    }
    content.state("minecraft:dirt")
}

pub(crate) fn launch(world: World<'_>, dragon: Entity<'_>, origin: [f64; 3], aim: [f64; 3]) {
    let (Some(view), Some(owner)) = (dragon.view(), MOBS.get().and_then(|m| m.uuid(dragon))) else {
        return;
    };
    let Some(state) = ground_state(world, view.position) else {
        return;
    };
    let position = flight::add(origin, aim.map(|v| v * 1.2));
    let uuid = super::uuid();
    OWNERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(uuid, owner);
    if !super::spawn_with_uuid(
        world,
        uuid,
        position,
        0.98 * SCALE,
        0.98 * SCALE,
        super::Effect::GroundChunk(GroundChunk {
            state,
            damage: crate::dragon_config::damage("stegonaut", "ground_eating", 10.0),
            motion: aim.map(|v| v * 2.5),
            age: 0,
        }),
    ) {
        OWNERS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&uuid);
    }
}

fn step_motion(motion: [f64; 3]) -> [f64; 3] {
    [motion[0], motion[1] - 0.05, motion[2]]
}

fn expired(age: u32) -> bool {
    age > LIFETIME
}

fn impact_sound_position(point: [f64; 3]) -> [f64; 3] {
    point.map(|coordinate| coordinate.floor() + 0.5)
}

fn impulse(point: [f64; 3], target: [f64; 3]) -> [f64; 3] {
    let d = flight::offset(target, point);
    let len = flight::length_squared(d).sqrt();
    let factor = if len < 1e-4 {
        0.0
    } else {
        0.55 * f64::from(SCALE) / len
    };
    [d[0] * factor, 0.16, d[2] * factor]
}

fn eligible(world: World<'_>, owner: Option<i32>, target: Entity<'_>) -> bool {
    target.flags() & ENTITY_ALIVE != 0
        && target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
        && owner != Some(target.id())
        && !owner
            .and_then(|id| {
                ENTITIES.get()?.with_entity(world, id, |dragon| {
                    abilities::impact_ally(world, dragon, target)
                        || MOBS.get().is_some_and(|mobs| mobs.allied(dragon, target))
                })
            })
            .unwrap_or(false)
}

impl GroundChunk {
    pub(super) fn event(&mut self, event: &Event<'_>) -> bool {
        let (Some(blocks), Some(mobs)) = (BLOCKS.get(), MOBS.get()) else {
            return false;
        };
        let world = event.world;
        let uuid = event.actor.uuid;
        let mut display = DISPLAYS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&uuid);
        if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
            OWNERS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&uuid);
            if let Some(id) = display {
                blocks.remove(world, id);
            }
            return false;
        }
        if event.phase == Phase::Used {
            if let Some(id) = display {
                DISPLAYS
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(uuid, id);
            }
            return false;
        }
        let Some(view) = event.actor.entity.view() else {
            return false;
        };
        let mut position = view.position;
        if event.phase == Phase::Loaded && is_air(self.state) {
            if let Some(dirt) = CONTENT
                .get()
                .and_then(|content| content.state("minecraft:dirt"))
            {
                self.state = dirt;
            }
        }
        if event.phase == Phase::Tick {
            if is_air(self.state) {
                if let Some(id) = display {
                    blocks.remove(world, id);
                }
                OWNERS
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&uuid);
                event.actor.entity.discard();
                return false;
            }
            self.age += 1;
            self.motion = step_motion(self.motion);
            let owner_uuid = OWNERS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&uuid)
                .copied();
            let owner = owner_uuid.and_then(|owner| mobs.by_uuid(world, &owner));
            match mobs.step_effect_projectile(
                event.actor.entity,
                self.motion,
                0.3,
                false,
                |target| eligible(world, owner, target),
            ) {
                Some(ProjectileStep::Miss(at)) if !expired(self.age) => {
                    position = at;
                    self.motion = self.motion.map(|v| v * 0.99);
                }
                result => {
                    if let Some(
                        ProjectileStep::Miss(at)
                        | ProjectileStep::Block(at)
                        | ProjectileStep::Entity(at),
                    ) = result
                    {
                        self.explode(world, at, owner, event.actor.entity.id());
                    }
                    if let Some(id) = display {
                        blocks.remove(world, id);
                    }
                    OWNERS
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&uuid);
                    event.actor.entity.discard();
                    return false;
                }
            }
        }
        let shown = BlockDisplay {
            position,
            translation: [-SCALE / 2.0, 0.0, -SCALE / 2.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [SCALE; 3],
            transform_interpolation: 1,
            position_interpolation: 1,
            brightness: -1,
        };
        if !display.is_some_and(|id| blocks.update(world, id, &shown)) {
            display = blocks.spawn(world, self.state, &shown);
        }
        if let Some(id) = display {
            DISPLAYS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(uuid, id);
        }
        true
    }

    fn explode(&self, world: World<'_>, point: [f64; 3], owner: Option<i32>, actor: i32) {
        if let Some(effects) = EFFECTS.get() {
            effects.particles(
                world,
                "minecraft:poof",
                flight::add(point, [0.0, 0.3, 0.0]),
                [0.54, 0.42, 0.54],
                0.05,
                28,
            );
            effects.play_sound(
                world,
                impact_sound_position(point),
                "minecraft:block.stone.break",
                SOUND_NEUTRAL,
                1.2,
                0.9,
            );
        }
        let Some(entities) = ENTITIES.get() else {
            return;
        };
        for id in entities.entities_matching(
            world,
            point.map(|v| v - RADIUS),
            point.map(|v| v + RADIUS),
            actor,
            0,
        ) {
            entities.with_entity(world, id, |target| {
                if !eligible(world, owner, target) {
                    return;
                }
                if let Some(id) = owner {
                    target.hurt_by(id, "minecraft:mob_attack", self.damage);
                } else {
                    target.hurt("minecraft:generic", self.damage);
                }
                if let Some(v) = target.view() {
                    target.change(&EntityChange {
                        mask: SET_MOTION,
                        motion: flight::add(v.motion, impulse(point, v.position)),
                        ..Default::default()
                    });
                }
            });
        }
    }
}

#[test]
fn chunk_gravity_drag_and_impact_impulse() {
    assert_eq!(step_motion([2.5, 0.0, 0.0]), [2.5, -0.05, 0.0]);
    let kick = impulse([0.0; 3], [3.0, 4.0, 0.0]);
    assert!((kick[0] - 0.396).abs() < 1e-6);
    assert_eq!(kick[1], 0.16);
    assert_eq!(impulse([0.0; 3], [0.0; 3]), [0.0, 0.16, 0.0]);
}

#[test]
fn chunk_lifetime_sound_position_and_saved_owner_match_release() {
    assert!(!expired(80));
    assert!(expired(81));
    assert_eq!(impact_sound_position([-0.2, 64.9, 3.0]), [-0.5, 64.5, 3.5]);
    // Old saves with an owner still load, but Java's projectile never restores it.
    let chunk: GroundChunk = serde_json::from_value(serde_json::json!({
        "owner": vec![1; 16], "state": 12, "damage": 10.0,
        "motion": [2.5, 0.0, 0.0], "age": 7
    }))
    .unwrap();
    let saved = serde_json::to_value(chunk).unwrap();
    assert!(saved.get("owner").is_none());
    assert_eq!(saved["age"], 7);
    assert_eq!(saved["state"], 12);
}
