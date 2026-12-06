//! EntityMudBall: an independently ticking native actor.
use moddedmc_api::{
    abi,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange},
    mobs,
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};

const SIZE: f32 = 0.35;

pub(super) fn factory_payload() -> Option<Vec<u8>> {
    serde_json::to_vec(&MudBall::default()).ok()
}

#[derive(Default, Serialize, Deserialize)]
struct MudBall {
    mud_ball_owner: [u8; 16],
    left_owner: bool,
    motion: [f64; 3],
}

pub(super) fn spawn(world: World<'_>, owner: [u8; 16], at: [f64; 3], motion: [f64; 3]) -> bool {
    let shot = MudBall {
        mud_ball_owner: owner,
        left_owner: false,
        motion,
    };
    serde_json::to_vec(&shot)
        .is_ok_and(|data| super::gust::spawn_projectile(world, "alexsmobs:mud_ball", at, &data))
}

fn before_move(motion: [f64; 3]) -> [f64; 3] {
    let mut motion = motion.map(|v| v * f64::from(0.9_f32));
    motion[1] -= f64::from(0.06_f32);
    motion
}

fn after_move(motion: [f64; 3]) -> [f64; 3] {
    motion.map(|v| v * f64::from(0.99_f32))
}

fn damage(roll: u64) -> f32 {
    (1 + roll % 3) as f32
}

fn impact_particles(world: World<'_>, at: [f64; 3]) {
    if let (Ok(fx), Ok(content)) = (effects::require(), content::require())
        && let Some(state) = content.state("minecraft:mud")
    {
        fx.particles_with_options(
            world,
            "minecraft:block",
            at,
            [0.; 3],
            0.,
            8,
            effects::ParticleOption::Block(state),
            None,
        );
    }
}

fn tick(world: World<'_>, actor: Entity<'_>, shot: &mut MudBall) -> bool {
    let (Some(view), Ok(es), Ok(m)) = (actor.view(), entities::require(), mobs::require()) else {
        return false;
    };
    let owner = m.by_uuid(world, &shot.mud_ball_owner);
    let motion = before_move(shot.motion);
    let eligible = |target: Entity<'_>| {
        owner.is_none_or(|id| {
            !es.with_entity(world, id, |source| {
                super::mudskipper::projectile_allied(m, source, target)
            })
            .unwrap_or(false)
        })
    };
    let Some((target, block)) = super::hemolymph::impact_filtered(
        world,
        actor,
        view.position,
        motion,
        &mut shot.left_owner,
        owner,
        None,
        eligible,
    ) else {
        return false;
    };
    if let Some(id) = target {
        es.with_entity(world, id, |target| {
            if let Some(owner) = owner {
                es.with_entity(world, owner, |source| {
                    if source
                        .view()
                        .is_some_and(|v| v.kind & (abi::ENTITY_LIVING | abi::ENTITY_PLAYER) != 0)
                    {
                        m.hurt_from(
                            target,
                            actor,
                            source,
                            "minecraft:mob_projectile",
                            damage(super::random(3)),
                        );
                    }
                });
            }
            if target
                .view()
                .is_some_and(|v| v.kind & (abi::ENTITY_LIVING | abi::ENTITY_PLAYER) != 0)
                && let Ok(fx) = effects::require()
            {
                fx.add_effect_with_flags(target, "minecraft:slowness", 60, 0, false, true, true);
            }
        });
    }
    if target.is_some() || block {
        impact_particles(world, view.position);
        return false;
    }
    if !super::hemolymph::mob_projectile_can_continue(world, view.position, SIZE, false) {
        return false;
    }
    // The Java projectile survives water and has no arbitrary age limit.
    actor.set_position(std::array::from_fn(|i| view.position[i] + motion[i]));
    shot.motion = after_move(motion);
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: shot.motion,
        ..Default::default()
    });
    true
}

pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let Ok(mut shot) = serde_json::from_slice::<MudBall>(data) else {
        event.actor.entity.discard();
        return false;
    };
    if tick(event.world, event.actor.entity, &mut shot) {
        if let Ok(data) = serde_json::to_vec(&shot) {
            event.actor.set_data(&data);
        }
    } else {
        event.actor.entity.discard();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gravity_precedes_move_and_drag_follows_it() {
        let first = before_move([1., 0., 0.]);
        assert!((first[0] - 0.9).abs() < 1e-7);
        assert!((first[1] + 0.06).abs() < 1e-7);
        let next = before_move(after_move(first));
        assert!((next[0] - 0.8019).abs() < 1e-7);
        assert!((next[1] + 0.11346).abs() < 1e-7);
        assert_eq!([damage(0), damage(1), damage(2)], [1., 2., 3.]);
    }

    #[test]
    fn payload_persists_owner_and_motion_without_mob_state() {
        let shot = MudBall {
            mud_ball_owner: [5; 16],
            left_owner: true,
            motion: [0.5, -0.2, 0.],
        };
        let loaded: MudBall = serde_json::from_slice(&serde_json::to_vec(&shot).unwrap()).unwrap();
        assert_eq!(loaded.mud_ball_owner, [5; 16]);
        assert!(loaded.left_owner);
        assert_eq!(loaded.motion, shot.motion);
    }
}
