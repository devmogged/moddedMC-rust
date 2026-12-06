//! Projectile dispenser behavior from AMItemRegistry.initDispenser (1.22.9).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::World,
    effects::{self, ParticleOption},
    entities::{self, EntityChange},
    native_entity::{Event, Phase},
    projectile_world::{self, DispenseBehaviour},
};
use serde::{Deserialize, Serialize};

const DART: &str = "alexsmobs:ancient_dart";
const EMU_EGG: &str = "alexsmobs:emu_egg";
const OOTHECA: &str = "alexsmobs:cockroach_ootheca";
const ROCKET: &str = super::enderiophage_rocket::ITEM;

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    projectile_world::require()?.require_firework_payload()
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let projectiles =
        projectile_world::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for item in [DART, EMU_EGG, OOTHECA, ROCKET] {
        projectiles.register_dispense::<Projectile>(reg, item)?;
    }
    Ok(())
}

struct Projectile;

impl DispenseBehaviour for Projectile {
    fn dispense(world: World<'_>, pos: Pos, face: u8, stack: &[u8]) -> u8 {
        let Some((at, motion)) = launch(pos, face, || {
            super::random(1 << 24) as f64 / f64::from(1 << 24)
        }) else {
            return 0;
        };
        let spawned = match super::pack2_items::item(stack).as_deref() {
            Some(DART) => super::pack3_capuchin_combat::dispense_dart(world, at, motion),
            Some(ROCKET) => super::enderiophage_rocket::dispense(world, at, motion, stack),
            Some(EMU_EGG) => Egg::Emu.spawn(world, at, motion),
            Some(OOTHECA) => Egg::Cockroach.spawn(world, at, motion),
            _ => false,
        };
        u8::from(spawned)
    }
}

fn launch(pos: Pos, face: u8, mut random: impl FnMut() -> f64) -> Option<([f64; 3], [f64; 3])> {
    let &direction = [
        [0., -1., 0.],
        [0., 1., 0.],
        [0., 0., -1.],
        [0., 0., 1.],
        [-1., 0., 0.],
        [1., 0., 0.],
    ]
    .get(usize::from(face))?;
    let position = [pos.x, pos.y, pos.z];
    let at = std::array::from_fn(|i| f64::from(position[i]) + 0.5 + direction[i] * 0.7);
    let heading = [direction[0], direction[1] + 0.1, direction[2]];
    let length = heading[0].hypot(heading[1]).hypot(heading[2]);
    let motion = heading.map(|v| {
        (v / length + f64::from(0.0172275_f32) * 6. * (random() - random())) * f64::from(1.1_f32)
    });
    Some((at, motion))
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum Egg {
    Emu,
    Cockroach,
}

impl Egg {
    fn spawn(self, world: World<'_>, at: [f64; 3], motion: [f64; 3]) -> bool {
        let egg = EggFlight {
            dispensed_egg: self,
            motion,
        };
        serde_json::to_vec(&egg)
            .is_ok_and(|data| super::gust::spawn_sized_actor(world, at, 0.5, 0.5, false, &data))
    }

    fn hatch(self, world: World<'_>, position: [f64; 3]) {
        let (item, kind, particles) = match self {
            Self::Emu => (EMU_EGG, super::pack3_emu::KIND, 8),
            Self::Cockroach => (OOTHECA, "alexsmobs:cockroach", 16),
        };
        if let Ok(fx) = effects::require() {
            fx.particles_with_options(
                world,
                "minecraft:item",
                position,
                [0.04; 3],
                0.,
                particles,
                ParticleOption::Item(item),
                None,
            );
        }
        super::pack3_emu::hatch_eggs_at(world, kind, position);
    }
}

#[derive(Serialize, Deserialize)]
struct EggFlight {
    dispensed_egg: Egg,
    motion: [f64; 3],
}

pub(super) fn egg_event(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let actor = event.actor.entity;
    let (Ok(mut egg), Some(view)) = (serde_json::from_slice::<EggFlight>(data), actor.view())
    else {
        return false;
    };
    let mut left_owner = true;
    let Some((target, block)) = super::hemolymph::impact_sized(
        event.world,
        actor,
        view.position,
        egg.motion,
        &mut left_owner,
        None,
        0.5,
    ) else {
        return false;
    };
    if block || target.is_some() {
        if actor.discard() {
            egg.dispensed_egg.hatch(event.world, view.position);
        }
        return false;
    }
    let [x, y, z] = view.position.map(|v| v.floor() as i32);
    let wet = event
        .world
        .fluid_id(Pos { x, y, z })
        .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"));
    actor.set_position(std::array::from_fn(|i| view.position[i] + egg.motion[i]));
    egg.motion = super::pack3_capuchin_combat::flight_motion(egg.motion, wet);
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: egg.motion,
        ..Default::default()
    });
    if let Ok(data) = serde_json::to_vec(&egg) {
        event.actor.set_data(&data);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shark_tooth_arrow_is_the_native_dispenser_ammo() {
        let tag: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/moddedmc/tags/item/dispensable_arrows.json"
        ))
        .unwrap();
        assert_eq!(
            tag["values"],
            serde_json::json!(["alexsmobs:shark_tooth_arrow"])
        );
    }

    #[test]
    fn launch_uses_the_release_muzzle_and_projectile_heading() {
        let pos = Pos {
            x: 10,
            y: 20,
            z: 30,
        };
        let (at, motion) = launch(pos, 5, || 0.5).unwrap();
        assert_eq!(at, [11.2, 20.5, 30.5]);
        assert!((motion[1] / motion[0] - 0.1).abs() < 1e-12);
        assert_eq!(motion[2], 0.);
        assert!((motion[0].hypot(motion[1]) - f64::from(1.1_f32)).abs() < 1e-12);
        let (at, motion) = launch(pos, 0, || 0.5).unwrap();
        assert_eq!(at, [10.5, 19.8, 30.5]);
        assert_eq!(motion, [0., -f64::from(1.1_f32), 0.]);
        assert!(launch(pos, 6, || panic!("invalid facing draws no random values")).is_none());
    }

    #[test]
    fn egg_flight_keeps_the_species_and_motion_on_reload() {
        for egg in [Egg::Emu, Egg::Cockroach] {
            let original = EggFlight {
                dispensed_egg: egg,
                motion: [0.1, 0.2, 0.3],
            };
            let saved = serde_json::to_vec(&original).unwrap();
            let restored: EggFlight = serde_json::from_slice(&saved).unwrap();
            assert_eq!(restored.motion, original.motion);
            assert_eq!(
                std::mem::discriminant(&restored.dispensed_egg),
                std::mem::discriminant(&egg)
            );
        }
    }
}
