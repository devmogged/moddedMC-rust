//! Shared Alex's Caves 2.0.2 Water Bolt: Mage and Sea Staff launch the same actor.
use moddedmc_api::{
    abi::{EntityChange, SET_MOTION},
    content::World,
    effects::{self, SOUND_HOSTILE},
    entities::{self, ENTITY_ALIVE, ENTITY_NON_LIVING, Entity},
    mobs,
    native_entity::{Event, Phase},
    projectile_world,
};

use crate::abyssal_waves::{is_deep_one, new_uuid, read_uuid, uuid_words};

pub(crate) const ID: &str = "alexscaves:water_bolt";
const BUBBLED: &str = "alexscaves:bubbled";
const SEEK: f32 = 0.3;

#[derive(serde::Serialize, serde::Deserialize)]
struct Bolt {
    spell: String,
    owner: fastnbt::IntArray,
    target: fastnbt::IntArray,
    #[serde(default)]
    staff_owner: bool,
    #[serde(default = "default_seeking")]
    seek_strength: f32,
    #[serde(default)]
    ricochet: bool,
    velocity: [f64; 3],
    bubbling: bool,
    age: u32,
    dying: Option<u8>,
    woosh: u8,
    splash_sound: bool,
}

fn default_seeking() -> f32 {
    SEEK
}

fn normalized(vector: [f64; 3]) -> Option<[f64; 3]> {
    let length = vector[0].hypot(vector[1]).hypot(vector[2]);
    (length > f64::EPSILON).then(|| vector.map(|axis| axis / length))
}

pub(crate) fn shot_velocity(
    world: World<'_>,
    direction: [f64; 3],
    speed: f32,
    spread: f32,
) -> Option<[f64; 3]> {
    let mut velocity = normalized(direction)?;
    for axis in &mut velocity {
        *axis = (*axis
            + (world.random_double()? - world.random_double()?)
                * (0.017_227_5 * f64::from(spread)))
            * f64::from(speed);
    }
    Some(velocity)
}

pub(crate) struct StaffBolt {
    pub origin: [f64; 3],
    pub velocity: [f64; 3],
    pub target: Option<[u8; 16]>,
    pub seek_strength: f32,
    pub bubbling: bool,
    pub ricochet: bool,
}

pub(crate) fn spawn_staff_bolt(world: World<'_>, player: Entity<'_>, cast: StaffBolt) -> bool {
    let (Ok(mobs), Ok(named), Some(uuid), Some(_)) = (
        mobs::require(),
        projectile_world::require_named(),
        new_uuid(world),
        player.as_player(),
    ) else {
        return false;
    };
    let Some(owner) = mobs.uuid(player) else {
        return false;
    };
    let state = Bolt {
        spell: ID.into(),
        owner: uuid_words(owner),
        target: cast
            .target
            .map_or_else(|| fastnbt::IntArray::new(Vec::new()), uuid_words),
        staff_owner: true,
        seek_strength: cast.seek_strength,
        ricochet: cast.ricochet,
        velocity: cast.velocity,
        bubbling: cast.bubbling,
        age: 0,
        dying: None,
        woosh: 0,
        splash_sound: false,
    };
    fastnbt::to_bytes(&state).is_ok_and(|bytes| named.spawn(world, ID, uuid, cast.origin, &bytes))
}

pub(crate) fn spawn_bolt(world: World<'_>, mage: Entity<'_>, victim: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(named), Some(mage_view), Some(victim_view), Some(eyes), Some(body)) = (
        mobs::require(),
        projectile_world::require_named(),
        mage.view(),
        victim.view(),
        mage.eye_height(),
        victim.body(),
    ) else {
        return false;
    };
    let (Some(owner), Some(target), Some(uuid), Some(roll)) = (
        mobs.uuid(mage),
        mobs.uuid(victim),
        new_uuid(world),
        world.random_int(2),
    ) else {
        return false;
    };
    let mut origin = mage_view.position;
    origin[1] += eyes - f64::from(0.1_f32);
    let [dx, dy, dz] = std::array::from_fn(|i| victim_view.position[i] - origin[i]);
    let aim = [
        dx,
        dy + (body.max[1] - body.min[1]) / 3. + dx.hypot(dz) * f64::from(0.67_f32),
        dz,
    ];
    let Some(velocity) = shot_velocity(world, aim, 0.6, 30.) else {
        return false;
    };
    let state = Bolt {
        spell: ID.into(),
        owner: uuid_words(owner),
        target: uuid_words(target),
        staff_owner: false,
        seek_strength: SEEK,
        ricochet: false,
        velocity,
        bubbling: roll == 0,
        age: 0,
        dying: None,
        woosh: 0,
        splash_sound: false,
    };
    fastnbt::to_bytes(&state).is_ok_and(|data| named.spawn(world, ID, uuid, origin, &data))
}

pub(crate) fn segment_box(
    from: [f64; 3],
    next: [f64; 3],
    min: [f64; 3],
    max: [f64; 3],
) -> Option<f64> {
    let mut near = 0.0_f64;
    let mut far = 1.0_f64;
    for i in 0..3 {
        let delta = next[i] - from[i];
        if delta.abs() <= f64::EPSILON {
            if !(min[i]..=max[i]).contains(&from[i]) {
                return None;
            }
        } else {
            let enter = (min[i] - from[i]) / delta;
            let leave = (max[i] - from[i]) / delta;
            near = near.max(enter.min(leave));
            far = far.min(enter.max(leave));
            if far < near {
                return None;
            }
        }
    }
    Some(near)
}

fn may_hit(world: World<'_>, actor: Entity<'_>, owner: Entity<'_>, target: Entity<'_>) -> bool {
    target.id() != actor.id()
        && target.id() != owner.id()
        && target.flags() & ENTITY_ALIVE != 0
        && !is_deep_one(target)
        && !crate::deep_one_reputation::friendly_to(world, owner, target)
        && mobs::require()
            .is_ok_and(|mobs| !mobs.allied(target, owner) && !mobs.allied(actor, target))
}

fn near_targets(
    world: World<'_>,
    actor: Entity<'_>,
    owner: Entity<'_>,
    from: [f64; 3],
    end: [f64; 3],
) -> Option<f64> {
    let Ok(entities) = entities::require() else {
        return None;
    };
    let min = std::array::from_fn(|i| from[i].min(end[i]) - 1.);
    let max = std::array::from_fn(|i| from[i].max(end[i]) + 1.);
    entities
        .entities_matching(world, min, max, actor.id(), ENTITY_NON_LIVING)
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    if !may_hit(world, actor, owner, target) {
                        return None;
                    }
                    let body = target.body()?;
                    segment_box(
                        from,
                        end,
                        body.min.map(|n| n - 0.3),
                        body.max.map(|n| n + 0.3),
                    )
                })
                .flatten()
        })
        .min_by(f64::total_cmp)
}

fn do_splash(
    world: World<'_>,
    actor: Entity<'_>,
    owner: Entity<'_>,
    bolt: &mut Bolt,
    rebound_origin: [f64; 3],
) {
    let (Ok(entities), Ok(mobs), Some(body), Some(view)) = (
        entities::require(),
        mobs::require(),
        actor.body(),
        actor.view(),
    ) else {
        return;
    };
    if !bolt.splash_sound
        && let Ok(effects) = effects::require()
    {
        effects.play_sound(
            world,
            view.position,
            "alexscaves:sea_staff_hit",
            SOUND_HOSTILE,
            1.,
            1.,
        );
        bolt.splash_sound = true;
    }
    let mut ricochet_from = None;
    for id in entities.entities_matching(
        world,
        body.min.map(|n| n - 2.),
        body.max.map(|n| n + 2.),
        actor.id(),
        ENTITY_NON_LIVING,
    ) {
        entities.with_entity(world, id, |target| {
            if !may_hit(world, actor, owner, target) {
                return;
            }
            let accepted =
                mobs.hurt_from(target, actor, owner, "minecraft:mob_projectile", 3.) == Some(true);
            if accepted && bolt.bubbling {
                target.add_effect(BUBBLED, 200, 0, false, true);
            }
            ricochet_from = Some(id);
        });
    }
    if bolt.ricochet
        && let Some(hit) = ricochet_from
    {
        bolt.ricochet = false;
        entities.with_entity(world, hit, |victim| {
            ricochet(world, actor, owner, victim, rebound_origin, bolt.bubbling);
        });
    }
    bolt.dying.get_or_insert(5);
}

// The released secondary bolt starts at the impact and aims at the top of the
// new living target plus 0.3, not a multiple of its height. This matters for
// short prey, and keeps the rebound's initial direction consistent with the
// subsequently turning Water Bolt.
fn rebound_velocity(from: [f64; 3], mut target: [f64; 3], height: f64) -> Option<[f64; 3]> {
    target[1] += f64::from(SEEK + height as f32);
    normalized(std::array::from_fn(|i| target[i] - from[i]))
}

fn ricochet(
    world: World<'_>,
    actor: Entity<'_>,
    owner: Entity<'_>,
    hit: Entity<'_>,
    origin: [f64; 3],
    bubbling: bool,
) {
    let (Ok(entities), Ok(mobs), Some(body), Some(impact)) =
        (entities::require(), mobs::require(), hit.body(), hit.view())
    else {
        return;
    };
    let nearest = entities
        .entities_matching(
            world,
            body.min.map(|n| n - 32.),
            body.max.map(|n| n + 32.),
            hit.id(),
            ENTITY_NON_LIVING,
        )
        .into_iter()
        .filter_map(|id| {
            entities.with_entity(world, id, |target| {
                if !may_hit(world, actor, owner, target) {
                    return None;
                }
                let at = target.view()?.position;
                let size = target.body()?;
                let distance = (0..3)
                    .map(|i| (at[i] - impact.position[i]).powi(2))
                    .sum::<f64>();
                (distance > 9.).then_some((
                    distance,
                    at,
                    size.max[1] - size.min[1],
                    mobs.uuid(target)?,
                ))
            })?
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let Some((_, target, height, uuid)) = nearest else {
        return;
    };
    let Some(velocity) = rebound_velocity(origin, target, height) else {
        return;
    };
    spawn_staff_bolt(
        world,
        owner,
        StaffBolt {
            origin,
            velocity,
            target: Some(uuid),
            seek_strength: SEEK,
            bubbling,
            ricochet: false,
        },
    );
}

fn seek(world: World<'_>, origin: [f64; 3], bolt: &mut Bolt) {
    let strength = bolt.seek_strength;
    let stronger_than_java_double = f64::from(strength) > 0.3;
    if bolt.dying.is_some()
        || (bolt.age <= 3 && !stronger_than_java_double)
        || (bolt.age >= 20 && (!stronger_than_java_double || bolt.age >= 40))
    {
        return;
    }
    let (Ok(mobs), Ok(entities), Some(target)) = (
        mobs::require(),
        entities::require(),
        read_uuid(&bolt.target),
    ) else {
        return;
    };
    let Some(target) = mobs.by_uuid(world, &target) else {
        return;
    };
    entities.with_entity(world, target, |target| {
        let (Some(view), Some(body)) = (target.view(), target.body()) else {
            return;
        };
        let mut delta = std::array::from_fn(|i| view.position[i] - origin[i]);
        if delta[0].hypot(delta[1]).hypot(delta[2]) <= 1.5 {
            return;
        }
        delta[1] += f64::from(0.85_f32) * (body.max[1] - body.min[1]);
        if let Some(direction) = normalized(delta) {
            for (velocity, delta) in bolt.velocity.iter_mut().zip(direction) {
                *velocity = *velocity * f64::from(1. - (strength - 0.3_f32) * 0.3_f32)
                    + delta * f64::from(strength);
            }
        }
    });
}

fn approach_side(point: [f64; 3], from: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| {
        if point[i] > from[i] {
            point[i].next_down()
        } else if point[i] < from[i] {
            point[i].next_up()
        } else {
            point[i]
        }
    })
}

fn step(world: World<'_>, actor: Entity<'_>, owner: Entity<'_>, bolt: &mut Bolt) {
    let (Some(view), Ok(colliders)) = (actor.view(), projectile_world::require_actor_contact())
    else {
        return;
    };
    bolt.age = bolt.age.saturating_add(1);
    seek(world, view.position, bolt);
    if bolt.woosh == 0 {
        if let Ok(effects) = effects::require() {
            effects.play_sound(
                world,
                view.position,
                "alexscaves:sea_staff_woosh",
                SOUND_HOSTILE,
                1.,
                1.,
            );
        }
        bolt.woosh = 30 + world.random_int(30).unwrap_or_default() as u8;
    }
    bolt.woosh = bolt.woosh.saturating_sub(1);
    let from = view.position;
    let next = std::array::from_fn(|i| from[i] + bolt.velocity[i]);
    let block = colliders.sweep(world, from, next);
    let contact = near_targets(world, actor, owner, from, next);
    let geometry = block.as_ref().map_or(1., |hit| hit.fraction);
    if let Some(contact) = contact.filter(|&contact| contact <= geometry && bolt.age > 2) {
        let point = std::array::from_fn(|i| from[i] + bolt.velocity[i] * contact);
        actor.set_position(point);
        do_splash(world, actor, owner, bolt, point);
    } else if let Some(block) = block {
        if !block.loaded {
            return;
        }
        let point = std::array::from_fn(|i| from[i] + bolt.velocity[i] * block.fraction);
        actor.set_position(point);
        if colliders.block(actor, Some(owner.id()), false, block.block, point) {
            // The native sweep parks the original bolt exactly on a closed
            // collision face. Launch a rebound from its incoming (air) side:
            // a zero-length re-hit would otherwise consume it before takeoff.
            // An actual wall in the rebound's path is still hit normally.
            let launch = approach_side(point, from);
            do_splash(world, actor, owner, bolt, launch);
        }
    } else {
        actor.set_position(next);
    }
    if let Some(dying) = &mut bolt.dying {
        *dying = dying.saturating_sub(1);
        if *dying == 0 {
            actor.discard();
            return;
        }
    }
    bolt.velocity = bolt.velocity.map(|axis| axis * f64::from(0.9_f32));
    if !actor
        .water_contact()
        .is_some_and(|(water, _, lava)| water || lava)
    {
        bolt.velocity[1] -= f64::from(0.07_f32);
    }
    actor.change(&EntityChange {
        mask: SET_MOTION,
        motion: bolt.velocity,
        ..Default::default()
    });
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let Some(mut bolt) = event
        .actor
        .data()
        .as_deref()
        .and_then(|data| fastnbt::from_bytes::<Bolt>(data).ok())
    else {
        return false;
    };
    if bolt.spell != ID {
        return false;
    }
    let (Ok(mobs), Ok(entities), Some(owner)) =
        (mobs::require(), entities::require(), read_uuid(&bolt.owner))
    else {
        return false;
    };
    let Some(id) = mobs.by_uuid(event.world, &owner) else {
        return false;
    };
    entities.with_entity(event.world, id, |owner| {
        let authentic = if bolt.staff_owner {
            owner.as_player().is_some()
        } else {
            crate::mob_catalog::logical_entity_id(owner) == "alexscaves:deep_one_mage"
        };
        if authentic && owner.flags() & ENTITY_ALIVE != 0 {
            step(event.world, event.actor.entity, owner, &mut bolt);
        }
    });
    if let Ok(data) = fastnbt::to_bytes(&bolt) {
        event.actor.set_data(&data);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebound_starts_on_the_incoming_side_of_a_closed_wall_face() {
        let p = [9., 7., -4.];
        assert_eq!(
            approach_side(p, [10., 7., -5.]),
            [9f64.next_up(), 7., (-4f64).next_down()]
        );
        assert_eq!(approach_side(p, p), p);
    }

    #[test]
    fn ricochet_aims_above_short_and_tall_targets_by_the_same_offset() {
        for height in [0.5, 2., 4.] {
            let direction = rebound_velocity([2., 10., 3.], [6., 10., 3.], height).unwrap();
            assert!((4. * direction[1] / direction[0] - (height + 0.3)).abs() < 1e-6);
            assert_eq!(direction[2], 0.);
        }
    }

    #[test]
    fn swept_body_uses_nearest_fraction_and_rejects_parallel_miss() {
        assert_eq!(
            segment_box([0., 0., 0.], [0., 0., 4.], [-0.2, -0.2, 2.], [0.2, 0.2, 3.]),
            Some(0.5)
        );
        assert_eq!(
            segment_box([1., 0., 0.], [1., 0., 4.], [-0.2, -0.2, 2.], [0.2, 0.2, 3.]),
            None
        );
    }
}
