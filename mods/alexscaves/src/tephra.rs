//! Released Tephra emitted by Luxtructosaurus' roar.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{
        BlockDisplay, ENTITY_ALIVE, ENTITY_LIVING, ENTITY_NO_PHYSICS, ENTITY_PLAYER, EntityChange,
        SET_MOTION, SOUND_BLOCKS,
    },
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    mobs,
    native_entity::{Event, Phase},
    projectile_world::{self, ProjectileFactory, Summon},
};
use serde::{Deserialize, Serialize};

use crate::terrain_actor::{Component, Key, Views};

pub(crate) mod fissure;

pub const ID: &str = "alexscaves:tephra";
const WHISTLE: &str = "alexscaves:tephra_whistle";
const IMPACT: &str = "alexscaves:tephra_hit";
const LUX: &str = "alexscaves:luxtructosaurus";
const STOP: &str = "alexscaves:unmovable";
const DRAG: f64 = 0.899_999_976_158_142_1;
const GRAVITY: f64 = 0.100_000_001_490_116_12;

#[derive(Serialize, Deserialize)]
struct Flight {
    kind: String,
    owner: Option<[i8; 16]>,
    motion: [f64; 3],
    #[serde(rename = "MaxScale")]
    max_scale: f32,
    age: u16,
}

impl Flight {
    fn valid(&self) -> bool {
        self.kind == ID
            && (0.1..=4.0).contains(&self.max_scale)
            && self.motion.iter().all(|v| (-16.0..=16.0).contains(v))
    }
}

pub struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        Self::payload(kind, None, [0.0; 3], 1.0)
    }

    fn summon_payload(kind: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        let scale = summon.number("MaxScale").map_or(1.0, |value| value as f32);
        Self::payload(kind, summon.uuid("Owner"), summon.motion(), scale)
    }
}

impl Factory {
    fn payload(
        kind: &str,
        owner: Option<[u8; 16]>,
        motion: [f64; 3],
        max_scale: f32,
    ) -> Option<Vec<u8>> {
        let flight = Flight {
            kind: kind.to_owned(),
            // NBT list bytes are signed on disk, including high UUID bits.
            owner: owner.map(|uuid| uuid.map(u8::cast_signed)),
            motion,
            max_scale,
            age: 0,
        };
        flight
            .valid()
            .then(|| fastnbt::to_bytes(&flight).ok())
            .flatten()
    }
}

static VIEW: LazyLock<Mutex<HashMap<Key, Views>>> = LazyLock::new(Mutex::default);

static ENABLED: OnceLock<bool> = OnceLock::new();

pub fn enable_support() -> bool {
    *ENABLED.get_or_init(|| require().is_ok())
}

fn enabled() -> bool {
    ENABLED.get().copied().unwrap_or(false)
}

fn require() -> Result<(), InterfaceUnavailable> {
    projectile_world::require_named_commands()?;
    projectile_world::require_actor_contact()?;
    moddedmc_api::block_displays::require()?;
    let content = content::require()?;
    for extension in [
        WorldExtension::BlockSolid,
        WorldExtension::DimensionMinimumY,
        WorldExtension::RandomDistributions,
        WorldExtension::DescribeState,
        WorldExtension::CompareTransition,
    ] {
        content.require_extension(extension)?;
    }
    effects::require()?;
    moddedmc_api::tags::require()?;
    content.require_random_tick()?;
    moddedmc_api::block_ticks::require()?.require_neighbor()?;
    mobs::require()?.require_tracked_living_kind()?;
    effects::require_world_explosion()?.require_flat_mob_terrain()
}

fn length(v: [f64; 3]) -> f64 {
    v.iter().map(|n| n * n).sum::<f64>().sqrt()
}

/// Sample the authored ceiling without loading or editing it. Original
/// Tephra is freshly emitted beneath the roof, not a stolen roof block.
pub fn roar(world: World<'_>, boss: Entity<'_>) {
    if !enabled() {
        return;
    }
    let (Some(view), Ok(api), Ok(actors)) = (
        boss.view(),
        mobs::require(),
        projectile_world::require_named(),
    ) else {
        return;
    };
    let (Some(owner), Some(dx), Some(dz)) = (
        api.uuid(boss),
        boss.combat_random_int(20),
        boss.combat_random_int(20),
    ) else {
        return;
    };
    let mut roof = Pos::from_coords(view.position);
    roof.x += dx - 10;
    roof.z += dz - 10;
    roof.y += 2;
    // The original also emits below the vertical limit when the chosen
    // column has no ceiling. An unavailable column never becomes a spawn.
    for _ in 0..98 {
        match world.block_solid(roof) {
            Some(true) => break,
            Some(false) => roof.y += 1,
            None => return,
        }
    }
    roof.y -= 1;
    if world.block_state(roof).is_none() {
        return;
    }
    let below = [roof.x, roof.y, roof.z];
    let (Some(x), Some(z), Some(speed), Some(variation), Some(scale)) = (
        world.random_float(),
        world.random_float(),
        world.random_float(),
        world.random_float(),
        world.random_float(),
    ) else {
        return;
    };
    let axis = [f64::from(x - 0.5), -1.0, f64::from(z - 0.5)];
    let len = length(axis);
    let speed = f64::from(5.0 + speed * 2.0);
    let deviation = f64::from(0.017_227_5_f32 * (1.0 + variation * 0.5));
    let velocity = axis.map(|component| {
        let scatter = world.random_double().unwrap_or(0.5) - world.random_double().unwrap_or(0.5);
        (component / len + scatter * deviation) * speed
    });
    let Some(data) = Factory::payload(ID, Some(owner), velocity, 1.0 + scale * 2.0) else {
        return;
    };
    let mut uuid: [u8; 16] = rand::random();
    uuid[6] = uuid[6] & 0x0f | 0x40;
    uuid[8] = uuid[8] & 0x3f | 0x80;
    actors.spawn(world, ID, uuid, below.map(|v| f64::from(v) + 0.5), &data);
}

fn draw(event: &Event<'_>, key: Key, center: [f64; 3], scale: f32) {
    let mut views = VIEW.lock().unwrap_or_else(PoisonError::into_inner);
    let view = views.entry(key).or_insert_with(|| Views::new(1));
    let block = Component {
        offset: [0; 3],
        state: "alexscaves:primal_magma".to_owned(),
    };
    let size = (scale * 0.34).max(0.1);
    view.draw(event.world, &[block], |_| BlockDisplay {
        position: center,
        translation: [-size / 2.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [size; 3],
        transform_interpolation: 2,
        position_interpolation: 1,
        brightness: -1,
    });
}

fn segment(from: [f64; 3], to: [f64; 3], min: [f64; 3], max: [f64; 3]) -> Option<f64> {
    let (mut enter, mut exit) = (0.0_f64, 1.0_f64);
    for i in 0..3 {
        let (lo, hi, delta) = (min[i] - 0.3, max[i] + 0.3, to[i] - from[i]);
        if delta == 0. {
            if from[i] < lo || from[i] > hi {
                return None;
            }
        } else {
            let a = (lo - from[i]) / delta;
            let b = (hi - from[i]) / delta;
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
            if enter > exit {
                return None;
            }
        }
    }
    Some(enter)
}

fn first_living_contact(
    world: World<'_>,
    actor: Entity<'_>,
    from: [f64; 3],
    to: [f64; 3],
    owner: Option<i32>,
    limit: f64,
) -> Option<f64> {
    let api = entities::require().ok()?;
    let min = std::array::from_fn(|i| from[i].min(to[i]) - 1.0);
    let max = std::array::from_fn(|i| from[i].max(to[i]) + 1.0);
    api.entities_matching(world, min, max, actor.id(), ENTITY_NO_PHYSICS)
        .into_iter()
        .filter(|id| Some(*id) != owner)
        .filter_map(|id| {
            api.with_entity(world, id, |target| {
                let view = target.view()?;
                if target.flags() & ENTITY_ALIVE == 0
                    || view.kind & (ENTITY_PLAYER | ENTITY_LIVING) == 0
                    || (view.kind & ENTITY_PLAYER != 0
                        && mobs::require().ok()?.game_mode(target) == Some(3))
                {
                    return None;
                }
                let body = target.body()?;
                segment(from, to, body.min, body.max).filter(|at| *at < limit)
            })
            .flatten()
        })
        .min_by(f64::total_cmp)
}

fn tick(event: &Event<'_>, key: Key, from: [f64; 3], mut flight: Flight) {
    let (Ok(mobs), Ok(contact), Ok(fx), Ok(entities)) = (
        mobs::require(),
        projectile_world::require_actor_contact(),
        effects::require(),
        entities::require(),
    ) else {
        return;
    };
    let (world, actor) = (event.world, event.actor.entity);
    if flight.age == 0 {
        fx.play_sound(
            world,
            from,
            WHISTLE,
            SOUND_BLOCKS,
            8.0,
            (2.0 - flight.max_scale * 0.5).clamp(0.5, 2.0),
        );
    }
    let to = std::array::from_fn(|i| from[i] + flight.motion[i]);
    let at = |fraction| std::array::from_fn(|i| from[i] + flight.motion[i] * fraction);
    let owner = flight
        .owner
        .and_then(|uuid| mobs.by_uuid(world, &uuid.map(i8::cast_unsigned)));
    let block = contact.sweep(world, from, to);
    if block.as_ref().is_some_and(|hit| !hit.loaded) {
        return;
    }
    if flight.age >= 5 {
        let limit = block.as_ref().map_or(1.0, |hit| hit.fraction);
        // An earlier living intersection is not an accepted native block
        // contact. The current actor contact API cannot negotiate the released
        // neutral entity impact; hold this flight rather than invent damage,
        // pass through to a later block, create a blast, or retire the actor.
        if first_living_contact(world, actor, from, to, owner, limit).is_some() {
            return;
        }
        let impact = if let Some(hit) = block {
            let center = at(hit.fraction);
            // The native contact is authoritative; a rejected or unavailable
            // swept block hit cannot create a blast or retire this actor.
            if !contact.block(actor, owner, false, hit.block, center) {
                return;
            }
            Some(center)
        } else {
            None
        };
        if let Some(mut center) = impact {
            center[1] += 0.3;
            let power = 1.0 + flight.max_scale;
            let range = f64::from(power) * 2.0;
            if let (Ok(blast), Some(replacement_state)) = (
                effects::require_world_explosion(),
                fissure::initial_state(),
            ) {
                blast.flat_mob_terrain_with(
                    actor,
                    center,
                    power,
                    effects::FlatMobTerrain {
                        stop_tag: STOP,
                        regeneration_tag: fissure::REGENERATES,
                        replacement_state,
                    },
                    || {
                        if owner
                            .and_then(|id| {
                                entities.with_entity(world, id, |living| {
                                    apply_impact(world, actor, living, center, range);
                                })
                            })
                            .is_none()
                        {
                            apply_impact(world, actor, actor, center, range);
                        }
                        if same_live_world(entities, world, event.actor.uuid, actor.id()) {
                            impact_cue(world, center);
                        }
                    },
                );
            }
            // A reentrant effect may already have removed or transferred the
            // actor. Retire only the same live UUID in the original world.
            entities.with_entity_uuid(world, event.actor.uuid, |live_world, live| {
                if live_world.id() == world.id() && live.id() == actor.id() {
                    live.discard();
                }
            });
            return;
        }
    }
    flight.age = flight.age.saturating_add(1);
    if to[1] < f64::from(world.min_y().unwrap_or(-64)) || flight.age >= 1_200 {
        actor.discard();
        return;
    }
    flight.motion = flight.motion.map(|v| v * DRAG);
    flight.motion[1] -= GRAVITY;
    if let Ok(raw) = fastnbt::to_bytes(&flight)
        && event.actor.set_data(&raw)
    {
        actor.set_position(to);
        draw(
            event,
            key,
            to,
            flight.max_scale.min(f32::from(flight.age) * 0.1),
        );
    }
}

pub fn actor_event(event: &Event<'_>) -> bool {
    if !enabled() {
        return false;
    }
    let (Some(dimension), Some(pose)) = (event.world.dimension_id(), event.actor.entity.view())
    else {
        return false;
    };
    let key = (dimension, event.actor.uuid);
    match event.phase {
        Phase::Loaded | Phase::Tick => {
            let Some(flight) = event
                .actor
                .data()
                .and_then(|data| fastnbt::from_bytes::<Flight>(&data).ok())
                .filter(Flight::valid)
            else {
                return false;
            };
            if event.phase == Phase::Loaded {
                draw(event, key, pose.position, 0.1);
            } else {
                tick(event, key, pose.position, flight);
            }
            true
        }
        Phase::Removed | Phase::Unloaded => {
            let view = VIEW
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&key);
            if let Some(view) = view {
                view.remove(event.world);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

fn same_live_world(
    entities: entities::Entities,
    world: World<'_>,
    uuid: [u8; 16],
    id: i32,
) -> bool {
    entities.with_entity_uuid(world, uuid, |live_world, live| {
        live_world.id() == world.id() && live.id() == id
    }) == Some(true)
}

fn apply_impact(
    world: World<'_>,
    actor: Entity<'_>,
    source: Entity<'_>,
    center: [f64; 3],
    range: f64,
) {
    let (Ok(ents), Ok(mobs), Ok(contact)) = (
        entities::require(),
        mobs::require(),
        projectile_world::require_actor_contact(),
    ) else {
        return;
    };
    let (Some(actor_uuid), Some(source_uuid)) = (mobs.uuid(actor), mobs.uuid(source)) else {
        return;
    };
    let min = center.map(|v| (v - range - 1.0).floor());
    let max = center.map(|v| (v + range + 1.0).floor());
    for id in ents.entities_matching(world, min, max, actor.id(), 0) {
        if !same_live_world(ents, world, actor_uuid, actor.id())
            || !same_live_world(ents, world, source_uuid, source.id())
        {
            break;
        }
        if id == source.id() {
            continue;
        }
        ents.with_entity(world, id, |target| {
            let (Some(view), Some(body), Some(target_uuid)) =
                (target.view(), target.body(), mobs.uuid(target))
            else {
                return;
            };
            let kind = crate::mob_catalog::logical_entity_id(target);
            if kind == LUX
                || target.flags() & ENTITY_ALIVE == 0
                || (view.kind & ENTITY_PLAYER != 0 && mobs.game_mode(target) == Some(3))
            {
                return;
            }
            let mut delta = std::array::from_fn(|axis| view.position[axis] - center[axis]);
            let distance = length(delta);
            if distance > range {
                return;
            }
            if kind != "minecraft:tnt" {
                delta[1] += target.eye_height().unwrap_or(0.0);
            }
            let distance_to_eyes = length(delta);
            if distance_to_eyes == 0.0 {
                return;
            }
            let seen = crate::frostmint_spear::exposure(world, contact, center, body.min, body.max);
            let intensity = (1.0 - distance / range) * seen;
            let damage =
                (((intensity * intensity + intensity) / 2.0 * 9.0 * range) + 1.0) as i32 as f32;
            let damage_id = if source.id() == actor.id() {
                "minecraft:explosion"
            } else {
                "minecraft:player_explosion"
            };
            mobs.hurt_from(target, actor, source, damage_id, damage);
            // Damage may have applied its own motion. Add to the authoritative
            // post-hit motion, not the pre-hit view.
            if !same_live_world(ents, world, actor_uuid, actor.id())
                || !same_live_world(ents, world, source_uuid, source.id())
            {
                return;
            }
            ents.with_entity_uuid(world, target_uuid, |live_world, live| {
                if live_world.id() != world.id() || live.id() != target.id() {
                    return;
                }
                let Some(after_hit) = live.view() else {
                    return;
                };
                let strength = if view.kind & (ENTITY_PLAYER | ENTITY_LIVING) != 0 {
                    crate::frostmint_spear::blast_knockback(live, intensity)
                } else {
                    intensity
                };
                live.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: std::array::from_fn(|i| {
                        after_hit.motion[i] + delta[i] / distance_to_eyes * strength
                    }),
                    ..Default::default()
                });
            });
        });
    }
}

fn impact_cue(world: World<'_>, center: [f64; 3]) {
    let Ok(fx) = effects::require() else {
        return;
    };
    let rng = || world.random_float().unwrap_or(0.5);
    fx.play_sound(
        world,
        center,
        IMPACT,
        SOUND_BLOCKS,
        4.0,
        (1.0 + (rng() - rng()) * 0.2) * 0.7,
    );
    fx.particles(world, "minecraft:flame", center, [0.5; 3], 0.12, 20);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_owner_round_trips_all_uuid_byte_values() -> Result<(), Box<dyn std::error::Error>> {
        let owner = [
            0, 127, 128, 255, 5, 100, 205, 250, 91, 0, 255, 11, 12, 13, 14, 15,
        ];
        let raw = Factory::payload(ID, Some(owner), [1.2, -4.1, 0.7], 2.5)
            .ok_or("valid authored launch")?;
        let decoded: Flight = fastnbt::from_bytes(&raw)?;
        assert_eq!(
            decoded.owner.map(|uuid| uuid.map(i8::cast_unsigned)),
            Some(owner)
        );
        assert_eq!(decoded.motion, [1.2, -4.1, 0.7]);
        Ok(())
    }
}
