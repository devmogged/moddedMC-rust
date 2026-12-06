//! Froststalker ice shard from Alex's Mobs 1.22.9.
use moddedmc_api::{
    abi,
    content::World,
    effects,
    entities::{self, Entity, EntityChange},
    mobs,
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};

const SIZE: f32 = 0.45;
const FLOAT_ROLLS: u64 = 1 << 24;

pub(super) fn factory_payload() -> Option<Vec<u8>> {
    serde_json::to_vec(&Shard::default()).ok()
}

#[derive(Default, Serialize, Deserialize)]
struct Shard {
    ice_shard_owner: [u8; 16],
    left_owner: bool,
    motion: [f64; 3],
}

fn unit() -> f64 {
    super::random(FLOAT_ROLLS) as f64 / FLOAT_ROLLS as f64
}

fn gaussian() -> f64 {
    (-2. * (1. - unit()).ln()).sqrt() * (std::f64::consts::TAU * unit()).cos()
}

fn launch(pitch: f64, yaw: f64, speed: f64, noise: [f64; 3], inherited: [f64; 3]) -> [f64; 3] {
    let (pitch, yaw) = (pitch.to_radians(), yaw.to_radians());
    let direction = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    std::array::from_fn(|i| {
        (direction[i] + noise[i] * f64::from(0.0075_f32)) * speed + inherited[i]
    })
}

pub(super) fn burst(world: World<'_>, mob: Entity<'_>) {
    let (Some(v), Ok(m)) = (mob.view(), mobs::require()) else {
        return;
    };
    let Some(owner) = m.uuid(mob) else { return };
    let Some(body) = mob.body() else { return };
    let width = body.max[0] - body.min[0];
    let eye = mob.eye_height().unwrap_or(0.98);
    let mut inherited = v.motion;
    if v.on_ground {
        inherited[1] = 0.;
    }
    let count = 2 + super::random(4);
    for i in 1..=count {
        let at = [
            v.position[0] + (unit() - 0.5) * width,
            v.position[1] + eye + f64::from(0.1_f32),
            v.position[2] + (unit() - 0.5) * width,
        ];
        let motion = launch(
            f64::from(v.pitch) - super::random(40) as f64,
            i as f64 / count as f64 * 360.,
            0.15 + unit() * 0.2,
            [(); 3].map(|_| gaussian()),
            inherited,
        );
        let shard = Shard {
            ice_shard_owner: owner,
            left_owner: false,
            motion,
        };
        if let Ok(data) = serde_json::to_vec(&shard) {
            super::gust::spawn_projectile(world, "alexsmobs:ice_shard", at, &data);
        }
    }
}

fn damage(roll: f64) -> f32 {
    2. + roll as f32 * 3.
}

fn tick(world: World<'_>, actor: Entity<'_>, shard: &mut Shard) -> bool {
    let (Some(v), Ok(es), Ok(m)) = (actor.view(), entities::require(), mobs::require()) else {
        return false;
    };
    let at = v.position;
    if super::random(2) == 0
        && let Ok(fx) = effects::require()
    {
        let jitter = [(); 3].map(|_| (unit() - 0.5) * 0.5);
        fx.particles(
            world,
            "minecraft:snowflake",
            std::array::from_fn(|i| at[i] + jitter[i]),
            jitter.map(|x| x * 0.1),
            1.,
            0,
        );
    }
    let owner = m.by_uuid(world, &shard.ice_shard_owner);
    let Some((target, block)) = super::hemolymph::impact_sized(
        world,
        actor,
        at,
        shard.motion,
        &mut shard.left_owner,
        owner,
        SIZE,
    ) else {
        return false;
    };
    if let (Some(id), Some(owner)) = (target, owner)
        && id != owner
    {
        es.with_entity(world, owner, |source| {
            if source
                .view()
                .is_some_and(|v| v.kind & (abi::ENTITY_LIVING | abi::ENTITY_PLAYER) != 0)
            {
                es.with_entity(world, id, |target| {
                    if m.kind(target) != Some(super::froststalker::KIND) {
                        m.hurt_from(
                            target,
                            actor,
                            source,
                            "minecraft:mob_projectile",
                            damage(unit()),
                        );
                    }
                });
            }
        });
    }
    if block || !super::hemolymph::can_continue_sized(world, at, SIZE) {
        return false;
    }
    actor.set_position(std::array::from_fn(|i| at[i] + shard.motion[i]));
    shard.motion = super::hemolymph::drag(shard.motion);
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: shard.motion,
        ..Default::default()
    });
    true
}

pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase == Phase::Tick
        && let Ok(mut shard) = serde_json::from_slice::<Shard>(data)
    {
        if tick(event.world, event.actor.entity, &mut shard) {
            if let Ok(data) = serde_json::to_vec(&shard) {
                event.actor.set_data(&data);
            }
        } else {
            event.actor.entity.discard();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_inherits_motion_and_shards_have_release_damage() {
        let motion = launch(-30., 90., 0.25, [0.; 3], [0.1, 0.2, 0.3]);
        assert!((motion[0] - (0.1 - 0.25 * 30_f64.to_radians().cos())).abs() < 1e-9);
        assert!((motion[1] - 0.325).abs() < 1e-9);
        assert!((motion[2] - 0.3).abs() < 1e-9);
        assert_eq!(damage(0.), 2.);
        assert_eq!(damage(0.5), 3.5);
        assert!(damage(0.999) < 5.);
        let shard = Shard {
            ice_shard_owner: [42; 16],
            left_owner: true,
            motion,
        };
        let restored: Shard = serde_json::from_slice(&serde_json::to_vec(&shard).unwrap()).unwrap();
        assert_eq!(restored.ice_shard_owner, [42; 16]);
        assert!(restored.left_owner);
        assert!((restored.motion[0] - motion[0]).abs() < 1e-9);
    }
}
