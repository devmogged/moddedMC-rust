//! Dark Arrow's own attributed fixed damage, motion, fade, and no pickup.
use moddedmc_api::{
    Pos,
    content::World,
    entities::{self, ENTITY_ALIVE, Entity},
    mobs,
    native_entity::{Event, Phase},
    projectile_world::{self, ProjectileFactory, Summon},
};

use crate::abyssal_water_bolt::segment_box;
use crate::abyssal_waves::{read_uuid, uuid_words};

pub(crate) const PROJECTILE: &str = "alexscaves:dark_arrow";
const DAMAGE: &str = crate::release_damage_keys::DARK_ARROW;

#[derive(serde::Deserialize, serde::Serialize)]
pub(super) struct DarkArrow {
    kind: String,
    owner: fastnbt::IntArray,
    velocity: [f64; 3],
    damage: f32,
    perfect: bool,
    fading: Option<u8>,
}

impl DarkArrow {
    pub(super) fn new(
        owner: Option<[u8; 16]>,
        velocity: [f64; 3],
        damage: f32,
        perfect: bool,
    ) -> Self {
        Self {
            kind: PROJECTILE.into(),
            owner: owner.map_or_else(|| fastnbt::IntArray::new(Vec::new()), uuid_words),
            velocity,
            damage,
            perfect,
            fading: None,
        }
    }

    pub(super) fn save(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }
}

pub(crate) struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        (kind == PROJECTILE).then_some(())?;
        DarkArrow::new(None, [0.; 3], 0., false).save()
    }

    fn summon_payload(kind: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        (kind == PROJECTILE).then_some(())?;
        DarkArrow::new(summon.uuid("Owner"), summon.motion(), 0., false).save()
    }
}

pub(super) fn aim(
    world: World<'_>,
    direction: [f64; 3],
    speed: f32,
    inaccuracy: f32,
) -> Option<[f64; 3]> {
    crate::abyssal_water_bolt::shot_velocity(world, direction, speed, inaccuracy)
}

pub(crate) fn nearest(
    world: World<'_>,
    excluded: i32,
    from: [f64; 3],
    to: [f64; 3],
    margin: f64,
    accepts: impl Fn(Entity<'_>) -> bool,
) -> Option<(f64, i32)> {
    let api = entities::require().ok()?;
    let min = std::array::from_fn(|i| from[i].min(to[i]) - margin);
    let max = std::array::from_fn(|i| from[i].max(to[i]) + margin);
    api.entities_matching(world, min, max, excluded, 0)
        .into_iter()
        .filter_map(|id| {
            api.with_entity(world, id, |candidate| {
                if candidate.flags() & ENTITY_ALIVE == 0 || !accepts(candidate) {
                    return None;
                }
                let body = candidate.body()?;
                let min = body.min.map(|v| v - margin);
                let max = body.max.map(|v| v + margin);
                Some((segment_box(from, to, min, max)?, id))
            })
            .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
}

fn fade(event: &Event<'_>, shot: &mut DarkArrow, from: [f64; 3], tick: u8) -> bool {
    let tick = tick + 1;
    if tick > 5 {
        return false;
    }
    shot.fading = Some(tick);
    shot.velocity = shot.velocity.map(|v| v * f64::from(0.7_f32));
    let target = std::array::from_fn(|i| from[i] + shot.velocity[i]);
    if event.world.block_state(Pos::from_coords(target)).is_some() {
        event.actor.entity.set_position(target);
    }
    true
}

fn step(event: &Event<'_>, shot: &mut DarkArrow) -> bool {
    let (world, actor) = (event.world, event.actor.entity);
    let (Some(view), Ok(contact), Ok(api), Ok(mobs)) = (
        actor.view(),
        projectile_world::require_actor_contact(),
        entities::require(),
        mobs::require(),
    ) else {
        return false;
    };
    if !shot.velocity.iter().all(|v| v.is_finite()) {
        return false;
    }
    let from = view.position;
    if let Some(tick) = shot.fading {
        return fade(event, shot, from, tick);
    }
    let to = std::array::from_fn(|i| from[i] + shot.velocity[i]);
    let block = contact.sweep(world, from, to);
    let owner = read_uuid(&shot.owner).and_then(|uuid| mobs.by_uuid(world, &uuid));
    let collider = block.as_ref().map_or(1., |b| b.fraction);
    let hit_limit = std::array::from_fn(|i| from[i] + shot.velocity[i] * collider);
    if let Some((fraction, id)) = nearest(world, actor.id(), from, hit_limit, 0.3, |target| {
        Some(target.id()) != owner
            && target.is_pickable() == Some(true)
            && mobs.game_mode(target) != Some(3)
    }) {
        let damage = shot.damage * if shot.perfect { 2. } else { 1. };
        let impact = std::array::from_fn(|i| from[i] + shot.velocity[i] * collider * fraction);
        let accepted = api.with_entity(world, id, |victim| {
            if let Some(owner) = owner {
                api.with_entity(world, owner, |owner| {
                    !mobs.allied(victim, owner)
                        && !mobs.allied(owner, victim)
                        && mobs.hurt_from(victim, owner, owner, DAMAGE, damage) == Some(true)
                }) == Some(true)
            } else {
                victim.hurt(DAMAGE, damage)
            }
        }) == Some(true);
        if accepted {
            actor.set_position(impact);
            shot.fading = Some(0);
            return true;
        }
    }
    if let Some(block) = block {
        if block.loaded {
            actor.set_position(hit_limit);
            contact.block(actor, owner, true, block.block, hit_limit);
            shot.velocity = [0.; 3];
            shot.fading = Some(0);
        }
        return true;
    }
    if to[1] < f64::from(world.min_y().unwrap_or(-64)) - 64. {
        return false;
    }
    actor.set_position(to);
    let drag = if world.fluid_id(Pos::from_coords(to)).as_deref() == Some("minecraft:water") {
        0.9_f32
    } else {
        0.99_f32
    };
    shot.velocity = shot.velocity.map(|v| v * f64::from(drag));
    shot.velocity[1] -= f64::from(0.05_f32);
    true
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let Some(mut shot) = event
        .actor
        .data()
        .as_deref()
        .and_then(|bytes| fastnbt::from_bytes::<DarkArrow>(bytes).ok())
    else {
        return false;
    };
    if shot.kind != PROJECTILE {
        return false;
    }
    match event.phase {
        Phase::Loaded => {
            if let Ok(named) = projectile_world::require_named_actors() {
                named.assign(event.actor.entity, PROJECTILE);
            }
        }
        Phase::Tick => {
            if step(event, &mut shot) {
                if let Some(data) = shot.save() {
                    event.actor.set_data(&data);
                }
            } else {
                event.actor.entity.discard();
            }
        }
        Phase::Removed | Phase::Unloaded | Phase::Used => {}
    }
    true
}
