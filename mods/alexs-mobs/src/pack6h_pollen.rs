//! Flutter's homing pollen actor (Alex's Mobs 1.22.9).
use moddedmc_api::{
    Pos,
    content::World,
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai, mobs,
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Pollen {
    pollen_owner: [u8; 16],
    motion: [f64; 3],
}

pub(super) fn spawn(world: World<'_>, owner: [u8; 16], at: [f64; 3], motion: [f64; 3]) -> bool {
    serde_json::to_vec(&Pollen {
        pollen_owner: owner,
        motion,
    })
    .is_ok_and(|data| super::gust::spawn_actor(world, at, 0.35, &data))
}

fn aim(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    let delta: [f64; 3] = std::array::from_fn(|i| to[i] - from[i]);
    let length = delta.iter().map(|v| v * v).sum::<f64>().sqrt();
    if length < 1e-6 {
        [0.; 3]
    } else {
        delta.map(|v| v / length * f64::from(0.35_f32))
    }
}

fn tick(world: World<'_>, actor: Entity<'_>, shot: &mut Pollen) -> bool {
    let (Some(v), Ok(es), Ok(m), Ok(ai)) = (
        actor.view(),
        entities::require(),
        mobs::require(),
        mob_ai::require(),
    ) else {
        return false;
    };
    let at = v.position;
    let owner = m.by_uuid(world, &shot.pollen_owner);
    let owner_pet = owner.and_then(|id| es.with_entity(world, id, |e| m.pet_owner(e)).flatten());
    if let Some(target) = owner.and_then(|id| es.with_entity(world, id, |e| ai.target(e)).flatten())
        && let Some(center) = es
            .with_entity(world, target, |e| {
                let b = e.body()?;
                Some(std::array::from_fn(|i| (b.min[i] + b.max[i]) / 2.))
            })
            .flatten()
    {
        shot.motion = aim(at, center);
    }
    let next = std::array::from_fn(|i| at[i] + shot.motion[i]);
    let Some((block, _)) = world.raycast(at, next, Some(actor.id())) else {
        return false;
    };
    let cutoff = block.map_or(1., |p| {
        let base = [f64::from(p.x), f64::from(p.y), f64::from(p.z)];
        world
            .collision_shape(p)
            .into_iter()
            .flatten()
            .filter_map(|b| {
                super::gust::entry(
                    at,
                    shot.motion,
                    std::array::from_fn(|i| base[i] + b.min[i]),
                    std::array::from_fn(|i| base[i] + b.max[i]),
                )
            })
            .min_by(f64::total_cmp)
            .unwrap_or(1.)
    });
    let min = std::array::from_fn(|i| at[i].min(next[i]) - 1.);
    let max = std::array::from_fn(|i| at[i].max(next[i]) + 1.);
    let hit = es
        .entities_matching(world, min, max, actor.id(), 0)
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |e| {
                if Some(id) == owner
                    || e.flags() & entities::ENTITY_ALIVE == 0
                    || e.is_attackable() != Some(true)
                    || m.game_mode(e) == Some(3)
                    || owner_pet.is_some_and(|u| m.uuid(e) == Some(u) || m.pet_owner(e) == Some(u))
                    || owner.is_some_and(|source| {
                        es.with_entity(world, source, |s| m.allied(s, e))
                            .unwrap_or(false)
                    })
                {
                    return None;
                }
                let b = e.body()?;
                let t = super::gust::entry(
                    at,
                    shot.motion,
                    b.min.map(|v| v - 0.3),
                    b.max.map(|v| v + 0.3),
                )?;
                (t <= cutoff).then_some((id, t))
            })
            .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((id, _)) = hit {
        if let Some(owner) = owner {
            es.with_entity(world, owner, |source| {
                es.with_entity(world, id, |target| {
                    m.hurt_from(target, actor, source, "minecraft:mob_projectile", 3.)
                });
            });
        }
        return false;
    }
    let cell = Pos {
        x: at[0].floor() as i32,
        y: at[1].floor() as i32,
        z: at[2].floor() as i32,
    };
    if block.is_some()
        || world
            .fluid_id(cell)
            .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
    {
        return false;
    }
    if super::random(2) == 0
        && let Ok(fx) = effects::require()
    {
        fx.particles(world, "minecraft:falling_nectar", at, [0.; 3], 0., 1);
    }
    actor.set_position(next);
    shot.motion = shot.motion.map(|v| v * f64::from(0.99_f32));
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: shot.motion,
        ..Default::default()
    });
    true
}

pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase == Phase::Tick
        && let Ok(mut shot) = serde_json::from_slice::<Pollen>(data)
    {
        if tick(event.world, event.actor.entity, &mut shot) {
            if let Ok(data) = serde_json::to_vec(&shot) {
                event.actor.set_data(&data);
            }
        } else {
            event.actor.entity.discard();
        }
    }
    false
}

#[test]
fn homes_at_source_speed_without_gravity() {
    let v = aim([0.; 3], [3., 4., 0.]);
    assert!((v[0] - 0.21).abs() < 1e-7);
    assert!((v[1] - 0.28).abs() < 1e-7);
    assert_eq!(aim([1.; 3], [1.; 3]), [0.; 3]);
}
