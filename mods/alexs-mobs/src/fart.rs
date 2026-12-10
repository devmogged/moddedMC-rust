//! EntityFart: the stink ray's short-lived, gravity-free projectile.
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
    serde_json::to_vec(&Fart::default()).ok()
}

#[derive(Default, Serialize, Deserialize)]
struct Fart {
    fart_owner: [u8; 16],
    motion: [f64; 3],
    age: u8,
    left_owner: bool,
}

pub(super) fn spawn(world: World<'_>, owner: [u8; 16], at: [f64; 3], motion: [f64; 3]) -> bool {
    let shot = Fart {
        fart_owner: owner,
        motion,
        age: 0,
        left_owner: false,
    };
    serde_json::to_vec(&shot)
        .is_ok_and(|data| super::gust::spawn_projectile(world, "alexsmobs:fart", at, &data))
}

fn advance(motion: [f64; 3]) -> [f64; 3] {
    motion.map(|v| v * f64::from(0.95_f32))
}

fn hit(world: World<'_>, target: Entity<'_>) {
    let (Ok(es), Ok(m), Ok(ai), Some(view)) = (
        entities::require(),
        mobs::require(),
        mob_ai::require(),
        target.view(),
    ) else {
        return;
    };
    if view.kind & (abi::ENTITY_LIVING | abi::ENTITY_PLAYER) == 0 {
        return;
    }
    target.add_effect("minecraft:nausea", 300, 0, false, true);
    if let Ok(fx) = effects::require() {
        fx.particles(
            world,
            "minecraft:spore_blossom_air",
            view.position,
            [0.5, 0.7, 0.5],
            0.,
            10 + super::random(6) as u32,
        );
    }
    let Some(body) = target.body() else { return };
    for id in es.entities_matching(
        world,
        body.min.map(|v| v - 15.),
        body.max.map(|v| v + 15.),
        target.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        es.with_entity(world, id, |nearby| {
            if nearby.flags() & entities::ENTITY_ALIVE == 0
                || nearby.view().is_none_or(|v| {
                    v.kind & abi::ENTITY_LIVING == 0 || v.kind & abi::ENTITY_PLAYER != 0
                })
                || m.allied(nearby, target)
                || m.allied(target, nearby)
            {
                return;
            }
            ai.set_target(world, nearby, Some(target.id()));
        });
    }
}
fn tick(world: World<'_>, actor: Entity<'_>, shot: &mut Fart) -> bool {
    let (Some(view), Ok(es), Ok(m)) = (actor.view(), entities::require(), mobs::require()) else {
        return false;
    };
    let owner = m.by_uuid(world, &shot.fart_owner);
    // EntityFart never calls checkLeftOwner in its tick method.
    let mut clearance = true;
    let protected_root = owner
        .filter(|_| !shot.left_owner)
        .map(|id| super::hemolymph::root_vehicle(world, id));
    let Some((target, block)) = super::hemolymph::impact_filtered(
        world,
        actor,
        view.position,
        shot.motion,
        &mut clearance,
        owner,
        None,
        |e| protected_root.is_none_or(|root| super::hemolymph::root_vehicle(world, e.id()) != root),
    ) else {
        return false;
    };
    if block {
        return false;
    }
    if let Some(id) = target {
        es.with_entity(world, id, |e| hit(world, e));
    }
    actor.set_position(std::array::from_fn(|i| view.position[i] + shot.motion[i]));
    shot.motion = advance(shot.motion);
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: shot.motion,
        ..Default::default()
    });
    if let Ok(fx) = effects::require() {
        fx.particles(
            world,
            "minecraft:spore_blossom_air",
            view.position,
            [0.12; 3],
            0.,
            3,
        );
    }
    shot.age += 1;
    shot.age <= 30
}
pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    if !matches!(event.phase, Phase::Tick | Phase::Loaded) {
        return false;
    }
    let Ok(mut shot) = serde_json::from_slice::<Fart>(data) else {
        event.actor.entity.discard();
        return false;
    };
    if event.phase == Phase::Loaded {
        // Java saves the owner and clearance, but not tickCount.
        shot.age = 0;
        if let Ok(data) = serde_json::to_vec(&shot) {
            event.actor.set_data(&data);
        }
    } else if tick(event.world, event.actor.entity, &mut shot) {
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
    fn projectile_drag_and_persistence() {
        let motion = advance([0.6, 0.2, -0.1]);
        assert!((motion[0] - 0.57).abs() < 1e-7);
        assert!((motion[1] - 0.19).abs() < 1e-7);
        let shot = Fart {
            fart_owner: [7; 16],
            motion,
            age: 29,
            left_owner: true,
        };
        let restored: Fart = serde_json::from_slice(&serde_json::to_vec(&shot).unwrap()).unwrap();
        assert_eq!(restored.fart_owner, [7; 16]);
        assert_eq!(restored.age, 29);
        assert!(restored.left_owner);
    }
}
