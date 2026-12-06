//! Projectile dispenser behavior from AMItemRegistry.initDispenser (1.22.9).
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::World,
    effects::{self, ParticleOption},
    entities::{self, EntityChange},
    mobs,
    native_entity::{Event, Phase},
    projectile_world::{self, DispenseBehaviour, ProjectileFactory, Summon},
    stacks::{self, ItemDisplay},
};
use serde::{Deserialize, Serialize};

const DART: &str = "alexsmobs:ancient_dart";
const EMU_EGG: &str = "alexsmobs:emu_egg";
pub(super) const OOTHECA: &str = "alexsmobs:cockroach_ootheca";
const COCKROACH_EGG: &str = "alexsmobs:cockroach_egg";
const ROCKET: &str = super::enderiophage_rocket::ITEM;

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    stacks::require_displays()?;
    stacks::require_item_billboards()?;
    projectile_world::require_named_commands()?;
    projectile_world::require()?.require_firework_payload()
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let projectiles =
        projectile_world::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    projectile_world::require_named_commands()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<Projectile>(reg, COCKROACH_EGG, 0.5, 0.5)?;
    for item in [DART, EMU_EGG, OOTHECA, ROCKET] {
        projectiles.register_dispense::<Projectile>(reg, item)?;
    }
    Ok(())
}

struct Projectile;

impl ProjectileFactory for Projectile {
    fn default_payload(_: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        EggFlight::cockroach([0.; 3], None).encode()
    }

    fn summon_payload(_: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        let mut flight = EggFlight::cockroach(summon.motion(), summon.uuid("Owner"));
        flight.left_owner |= summon.number("LeftOwner").is_some_and(|value| value != 0.);
        flight.encode()
    }
}

pub(super) fn throw_ootheca(
    world: World<'_>,
    at: [f64; 3],
    motion: [f64; 3],
    owner: Option<[u8; 16]>,
) -> bool {
    EggFlight::cockroach(motion, owner)
        .encode()
        .is_some_and(|data| super::gust::spawn_projectile(world, COCKROACH_EGG, at, &data))
}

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
            Some(OOTHECA) => throw_ootheca(world, at, motion, None),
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
            owner: None,
            left_owner: true,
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
    #[serde(default)]
    owner: Option<[u8; 16]>,
    #[serde(default)]
    left_owner: bool,
}

impl EggFlight {
    fn cockroach(motion: [f64; 3], owner: Option<[u8; 16]>) -> Self {
        Self {
            dispensed_egg: Egg::Cockroach,
            motion,
            owner,
            left_owner: owner.is_none(),
        }
    }

    fn encode(&self) -> Option<Vec<u8>> {
        serde_json::to_vec(self).ok()
    }
}

type EggDisplays = HashMap<(usize, [u8; 16]), i32>;
static DISPLAYS: LazyLock<Mutex<EggDisplays>> = LazyLock::new(Mutex::default);

fn draw_ootheca(event: &Event<'_>, position: [f64; 3]) {
    let (Ok(displays), Ok(billboards)) = (
        stacks::require_displays(),
        stacks::require_item_billboards(),
    ) else {
        return;
    };
    let key = (event.world.id(), event.actor.uuid);
    let mut ids = DISPLAYS.lock().unwrap_or_else(PoisonError::into_inner);
    let pose = ItemDisplay {
        position,
        rotation: [0., 0., 0., 1.],
        scale: 0.5,
        context: 0,
        interpolation: 1,
    };
    if ids
        .get(&key)
        .is_some_and(|&id| displays.update(event.world, id, &pose))
    {
        return;
    }
    let stack = fastnbt::nbt!({"id": OOTHECA, "count": 1i32});
    if let Ok(stack) = fastnbt::to_bytes(&stack)
        && let Some(id) = displays.spawn_item(event.world, &stack, &pose)
    {
        billboards.set(event.world, id, 3);
        ids.insert(key, id);
    }
}

pub(super) fn egg_event(event: Event<'_>, data: &[u8]) -> bool {
    if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
        let key = (event.world.id(), event.actor.uuid);
        if let Some(id) = DISPLAYS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key)
            && let Ok(displays) = stacks::require_displays()
        {
            displays.remove(event.world, id);
        }
        return false;
    }
    let actor = event.actor.entity;
    let (Ok(mut egg), Some(view)) = (serde_json::from_slice::<EggFlight>(data), actor.view())
    else {
        return false;
    };
    let cockroach = matches!(egg.dispensed_egg, Egg::Cockroach);
    if event.phase == Phase::Loaded && cockroach {
        draw_ootheca(&event, view.position);
    }
    if event.phase != Phase::Tick {
        return false;
    }
    let owner = egg
        .owner
        .and_then(|uuid| mobs::require().ok()?.by_uuid(event.world, &uuid));
    egg.left_owner |= owner.is_none();
    let Some((target, block)) = super::hemolymph::impact_sized(
        event.world,
        actor,
        view.position,
        egg.motion,
        &mut egg.left_owner,
        owner,
        0.5,
    ) else {
        return false;
    };
    if block || target.is_some() {
        if cockroach
            && let (Some(target), Ok(entities), Ok(mobs)) =
                (target, entities::require(), mobs::require())
        {
            entities.with_entity(event.world, target, |target| {
                if let Some(owner) = owner {
                    entities.with_entity(event.world, owner, |source| {
                        mobs.hurt_from(target, actor, source, "minecraft:thrown", 0.);
                    });
                } else {
                    target.hurt("minecraft:thrown", 0.);
                }
            });
        }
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
    let next = std::array::from_fn(|i| view.position[i] + egg.motion[i]);
    actor.set_position(next);
    if cockroach {
        draw_ootheca(&event, next);
    }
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
                owner: None,
                left_owner: true,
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
