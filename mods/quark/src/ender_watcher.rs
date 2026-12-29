//! Ender Watcher gaze detection, ray hit strength, and redstone output.
use std::{f64::consts::FRAC_1_SQRT_2, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    effects::{self, Effects, ParticleOption},
    entities::{self, Entities, EntitiesExtension},
    mobs::{self, Mobs, MobsExtension},
};
use rand::Rng;

use crate::{CONTENT, module_enabled};

pub(crate) const ID: &str = "quark:ender_watcher";
const CRITERION: &str = "quark:watcher_center";
const HEAD: u32 = 39;
const PLAYER_RANGE: f64 = 80.0;
const RAY_RANGE: f64 = 64.0;

static HOST: OnceLock<(Entities, Effects, Mobs)> = OnceLock::new();
static STATES: OnceLock<[[Option<u32>; 2]; 16]> = OnceLock::new();

fn states(content: Content) -> &'static [[Option<u32>; 2]; 16] {
    STATES.get_or_init(|| {
        std::array::from_fn(|power| {
            [false, true]
                .map(|watched| content.state(&format!("{ID}[power={power},watched={watched}]")))
        })
    })
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if !module_enabled("ender-watcher.json") {
        return Ok(());
    }
    content.require_active_entity_tick_end()?;
    content.require_extension(WorldExtension::Outline)?;
    content.require_extension(WorldExtension::CompareState)?;
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Players,
        EntitiesExtension::Movement,
        EntitiesExtension::Player,
        EntitiesExtension::PlayerInventory,
        EntitiesExtension::MobGeometry,
    ] {
        entities.require_extension(extension)?;
    }
    let effects = effects::require()?;
    effects.require_particle_options()?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::CriterionTriggers)?;
    let _ = HOST.set((entities, effects, mobs));
    Ok(())
}

pub(crate) fn active() -> bool {
    HOST.get().is_some()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if let Some((_, _, mobs)) = HOST.get().copied() {
        mobs.register_criterion_trigger(reg, CRITERION)?;
    }
    Ok(())
}

pub(crate) fn output(state: u32) -> Option<u8> {
    let content = *CONTENT.get()?;
    states(content)
        .iter()
        .enumerate()
        .find_map(|(power, variants)| variants.contains(&Some(state)).then_some(power as u8))
}

pub(crate) fn tick(world: World<'_>, pos: Pos, state: u32) {
    let (Some(content), Some((entities, effects, mobs))) = (CONTENT.get(), HOST.get().copied())
    else {
        return;
    };
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    let power = entities
        .players(world)
        .into_iter()
        .filter_map(|player| {
            entities
                .with_entity(world, player, |entity| {
                    let view = entity.as_player()?.position();
                    let feet = [view.x, view.y, view.z];
                    if center
                        .iter()
                        .zip(feet)
                        .any(|(a, b)| (a - b).abs() > PLAYER_RANGE)
                        || entity.player_inventory_item(HEAD).as_deref()
                            == Some("minecraft:carved_pumpkin")
                    {
                        return None;
                    }
                    let eyes = [view.x, view.y + entity.eye_height()?, view.z];
                    let (yaw_sin, yaw_cos) = f64::from(view.yaw).to_radians().sin_cos();
                    let (pitch_sin, pitch_cos) = f64::from(view.pitch).to_radians().sin_cos();
                    let target = [
                        eyes[0] - yaw_sin * pitch_cos * RAY_RANGE,
                        eyes[1] - pitch_sin * RAY_RANGE,
                        eyes[2] + yaw_cos * pitch_cos * RAY_RANGE,
                    ];
                    let hit = world
                        .outline(eyes, target)
                        .filter(|hit| hit.hit && hit.block == pos)?;
                    let axis = match hit.face {
                        0 | 1 => 1,
                        2 | 3 => 2,
                        4 | 5 => 0,
                        _ => return None,
                    };
                    let mut offset =
                        std::array::from_fn::<_, 3, _>(|i| hit.location.0[i] - center[i]);
                    offset[axis] = 0.0;
                    let radius = offset
                        .into_iter()
                        .map(|delta| delta * delta)
                        .sum::<f64>()
                        .sqrt();
                    let strength = ((1.0 - radius / FRAC_1_SQRT_2) * 15.0)
                        .ceil()
                        .clamp(0.0, 15.0) as u8;
                    if strength == 15 {
                        mobs.fire_criterion_trigger(entity, CRITERION, "{}");
                    }
                    Some(strength)
                })
                .flatten()
        })
        .max();
    let watched = power.is_some();
    if let Some(next) =
        states(*content)[usize::from(power.unwrap_or_default())][usize::from(watched)]
        && next != state
    {
        world.compare_state(pos, state, next);
    }
    if watched {
        let mut random = rand::rng();
        let point = center.map(|component| component + random.random_range(-0.6..0.6));
        effects.particles_with_options(
            world,
            "minecraft:dust",
            point,
            [0.0; 3],
            0.0,
            0,
            ParticleOption::Dust {
                rgb: [255, 0, 0],
                scale: 1.0,
            },
            None,
        );
    }
}
