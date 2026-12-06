//! Flutter's homing pollen actor (Alex's Mobs 1.22.9).
use moddedmc_api::{
    abi,
    content::World,
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai, mobs,
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};

pub(super) fn factory_payload() -> Option<Vec<u8>> {
    serde_json::to_vec(&Pollen::default()).ok()
}

#[derive(Default, Serialize, Deserialize)]
struct Pollen {
    pollen_owner: [u8; 16],
    motion: [f64; 3],
    #[serde(default)]
    left_owner: bool,
}

pub(super) fn spawn(world: World<'_>, owner: [u8; 16], at: [f64; 3], motion: [f64; 3]) -> bool {
    serde_json::to_vec(&Pollen {
        pollen_owner: owner,
        motion,
        left_owner: false,
    })
    .is_ok_and(|data| super::gust::spawn_projectile(world, "alexsmobs:pollen_ball", at, &data))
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
    let Some((hit, block)) = super::hemolymph::impact_filtered(
        world,
        actor,
        at,
        shot.motion,
        &mut shot.left_owner,
        owner,
        Some(0.35),
        |e| {
            Some(e.id()) != owner
                && !owner_pet.is_some_and(|u| m.uuid(e) == Some(u) || m.pet_owner(e) == Some(u))
                && !owner.is_some_and(|source| {
                    es.with_entity(world, source, |s| m.allied(s, e))
                        .unwrap_or(false)
                })
        },
    ) else {
        return false;
    };
    if let Some(id) = hit {
        if let Some(owner) = owner {
            es.with_entity(world, owner, |source| {
                if source
                    .view()
                    .is_some_and(|v| v.kind & (abi::ENTITY_LIVING | abi::ENTITY_PLAYER) != 0)
                {
                    es.with_entity(world, id, |target| {
                        m.hurt_from(target, actor, source, "minecraft:mob_projectile", 3.)
                    });
                }
            });
        }
        return false;
    }
    if block || !super::hemolymph::mob_projectile_can_continue(world, at, 0.35, true) {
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

#[test]
fn pollen_saves_owner_clearance_and_accepts_older_payloads() {
    let owner = [0_u8; 16];
    let data = serde_json::json!({"pollen_owner": owner, "motion": [0.35, 0., 0.]});
    let mut shot: Pollen = serde_json::from_value(data).unwrap();
    assert!(!shot.left_owner);
    shot.left_owner = true;
    let loaded: Pollen = serde_json::from_slice(&serde_json::to_vec(&shot).unwrap()).unwrap();
    assert!(loaded.left_owner);
    assert_eq!(loaded.pollen_owner, [0; 16]);
}
