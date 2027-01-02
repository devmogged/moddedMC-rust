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
    stacks::require_item_transforms()?;
    moddedmc_api::content::require()?
        .require_extension(moddedmc_api::content::WorldExtension::SkyLight)?;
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

type ThrownDisplays = HashMap<(usize, [u8; 16]), i32>;
static DISPLAYS: LazyLock<Mutex<ThrownDisplays>> = LazyLock::new(Mutex::default);

fn thrown_pose(position: [f64; 3]) -> ItemDisplay {
    // ClientProxy registers all three with ThrownItemRenderer(0.75F, true).
    ItemDisplay {
        position,
        rotation: [0., 0., 0., 1.],
        scale: 0.75,
        context: 7, // Ground
        interpolation: 1,
    }
}

fn thrown_transform(pose: &ItemDisplay, sky: u8) -> moddedmc_api::abi::BlockDisplay {
    moddedmc_api::abi::BlockDisplay {
        position: pose.position,
        translation: [0.; 3],
        rotation: pose.rotation,
        scale: [pose.scale; 3],
        transform_interpolation: 0,
        position_interpolation: pose.interpolation,
        brightness: (15 << 4) | (i32::from(sky) << 20),
    }
}

pub(super) fn clear_thrown(event: &Event<'_>) {
    let key = (event.world.id(), event.actor.uuid);
    let id = DISPLAYS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&key);
    if let Some(id) = id
        && let Ok(displays) = stacks::require_displays()
    {
        displays.remove(event.world, id);
    }
}

pub(super) fn draw_thrown(event: &Event<'_>, position: [f64; 3], item: &str) {
    let Ok(displays) = stacks::require_displays() else {
        return;
    };
    let key = (event.world.id(), event.actor.uuid);
    let pose = thrown_pose(position);
    let mut ids = DISPLAYS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&id) = ids.get(&key) {
        if displays.update(event.world, id, &pose) {
            return;
        }
        ids.remove(&key);
        displays.remove(event.world, id);
    }
    let (Ok(transforms), Ok(billboards)) = (
        stacks::require_item_transforms(),
        stacks::require_item_billboards(),
    ) else {
        return;
    };
    let [x, y, z] = position.map(|v| v.floor() as i32);
    // shortcut: the display API sets brightness at spawn. Resample sky
    // during flight when an in-place brightness update becomes available.
    let Some(sky) = event.world.sky_light(Pos { x, y, z }) else {
        return;
    };
    let stack = fastnbt::nbt!({"id": item, "count": 1i32});
    let Ok(stack) = fastnbt::to_bytes(&stack) else {
        return;
    };
    let transform = thrown_transform(&pose, sky);
    if let Some(id) = transforms.spawn(event.world, &stack, &transform, pose.context) {
        if billboards.set(event.world, id, 3) {
            ids.insert(key, id);
        } else {
            displays.remove(event.world, id);
        }
    }
}

pub(super) fn egg_event(event: Event<'_>, data: &[u8]) -> bool {
    if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
        clear_thrown(&event);
        return false;
    }
    let actor = event.actor.entity;
    let (Ok(mut egg), Some(view)) = (serde_json::from_slice::<EggFlight>(data), actor.view())
    else {
        return false;
    };
    let cockroach = matches!(egg.dispensed_egg, Egg::Cockroach);
    let item = if cockroach { OOTHECA } else { EMU_EGG };
    if event.phase == Phase::Loaded {
        draw_thrown(&event, view.position, item);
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
    draw_thrown(&event, next, item);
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
mod thrown_display_tests {
    use super::{thrown_pose, thrown_transform};

    #[test]
    fn release_throw_uses_ground_scale_and_full_block_light() {
        let pose = thrown_pose([1.25, 150.5, -2.75]);
        assert_eq!(pose.context, 7);
        assert_eq!(pose.scale.to_bits(), 0.75_f32.to_bits());
        assert_eq!(pose.interpolation, 1);
        for sky in [0_u8, 7, 15] {
            let transform = thrown_transform(&pose, sky);
            assert_eq!(
                transform.position.map(f64::to_bits),
                pose.position.map(f64::to_bits)
            );
            assert_eq!(transform.scale.map(f32::to_bits), [0.75_f32.to_bits(); 3]);
            assert_eq!(transform.brightness, 240 | (i32::from(sky) << 20));
            assert_eq!(transform.position_interpolation, 1);
        }
    }
}
