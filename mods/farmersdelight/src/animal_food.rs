use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    effects::{self, Effects},
    interaction::{self, Interaction, InteractionExtension, UseMob, UseResult},
    items::{Item, ItemDefaults},
    mobs::{self, Mobs, MobsExtension, TameFamily},
    tags::{self, Tags},
};
use rand::Rng;

use crate::pot::Stack;

const HORSE_FEED: &str = "farmersdelight:horse_feed";
const DOG_FOOD: &str = "farmersdelight:dog_food";
pub(super) const EFFECT_DURATION: i32 = 6000;
pub(super) const HORSE_EFFECTS: &[(&str, u8)] =
    &[("minecraft:speed", 1), ("minecraft:jump_boost", 0)];
pub(super) const DOG_EFFECTS: &[(&str, u8)] = &[
    ("minecraft:speed", 0),
    ("minecraft:strength", 0),
    ("minecraft:resistance", 0),
];

struct Host {
    interaction: Interaction,
    mobs: Mobs,
    effects: Effects,
    tags: Tags,
}
static HOST: OnceLock<Host> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::TameStatus)?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::PreLivingUse)?;
    let effects = effects::require()?;
    effects.require_effect_flags()?;
    effects.require_custom_particles()?;
    let _ = HOST.set(Host {
        mobs,
        interaction,
        effects,
        tags: tags::require()?,
    });
    Ok(())
}

pub(super) fn register(
    defaults: ItemDefaults,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let invalid = RegistrationError::InvalidDefinition;
    let data = fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String("minecraft:paper".into())),
        (
            "components",
            Value::Compound(HashMap::from([
                ("minecraft:max_stack_size".into(), Value::Int(16)),
                (
                    "minecraft:custom_data".into(),
                    crate::food_tooltips::pet("horse_feed", HORSE_EFFECTS),
                ),
            ])),
        ),
    ]))
    .map_err(|_| invalid)?;
    defaults.add_item(
        reg,
        &Item {
            id: HORSE_FEED,
            display_name: "Horse Feed",
            carrier: "minecraft:paper",
            model: "farmersdelight:item/horse_feed",
        },
        &data,
    )?;
    HOST.get()
        .ok_or(invalid)?
        .interaction
        .on_pre_use_living(reg, feed)
}

// Both feeding events sample ±one full body width. The factory adds 0.3 to
// their 0.5 lift and ignores the supplied Gaussian velocity. A StarParticle
// starts with the zero-input 1.21.1 Particle scatter, scaled by 0.01, then
// gains 0.1 vertical speed. The companion's trail profile damps it each tick.
fn feeding_star(
    origin: [f64; 3],
    size: [f64; 3],
    [x, y, z, dx, dy, dz, a, b]: [f64; 8],
) -> ([f64; 3], [f64; 3]) {
    let position = [
        origin[0] + (2.0 * x - 1.0) * size[0],
        origin[1] + y * size[1] + 0.8,
        origin[2] + (2.0 * z - 1.0) * size[2],
    ];
    let direction = [dx, dy, dz].map(|u| 2.0 * u - 1.0);
    let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
    let speed = (a + b + 1.0) * 0.15 * 0.4 * 0.01;
    let mut velocity = if length > 0.0 {
        direction.map(|v| v / length * speed)
    } else {
        [0.0; 3]
    };
    velocity[1] += 0.1 * 0.01 + 0.1;
    (position, velocity)
}

fn feed(args: &mut UseMob<'_>) -> UseResult {
    let Some(item) = args.stack.read().and_then(|bytes| Stack::read(&bytes)) else {
        return UseResult::Pass;
    };
    let (eligible, family, sound, effects): (&str, TameFamily, &str, &[(&str, u8)]) =
        match item.id.as_str() {
            HORSE_FEED => (
                "farmersdelight:horse_feed_users",
                TameFamily::AbstractHorse,
                "minecraft:entity.horse.eat",
                HORSE_EFFECTS,
            ),
            DOG_FOOD => (
                "farmersdelight:dog_food_users",
                TameFamily::TamableAnimal,
                "minecraft:entity.generic.eat",
                DOG_EFFECTS,
            ),
            _ => return UseResult::Pass,
        };
    let Some((host, mob)) = HOST.get().zip(args.mob) else {
        return UseResult::Pass;
    };
    if !host.tags.contains("entity_type", eligible, mob.type_id())
        || host.mobs.tame_status(mob, family) == Some(false)
    {
        return UseResult::Pass;
    }
    let Some((health, maximum)) = host.mobs.health(mob) else {
        return UseResult::Pass;
    };
    if health <= 0.0 || (health < maximum && !host.mobs.heal(mob, maximum - health)) {
        return UseResult::Pass;
    }
    for &(effect, amplifier) in effects {
        host.effects.add_effect_with_flags(
            mob,
            effect,
            EFFECT_DURATION,
            amplifier,
            false,
            true,
            true,
        );
    }
    if let Some(view) = mob.view() {
        host.effects.play_sound(
            args.world,
            view.position.map(|axis| axis.floor() + 0.5),
            sound,
            effects::SOUND_PLAYERS,
            0.8,
            0.8,
        );
        if let Some(body) = mob.body() {
            let mut random = rand::rng();
            let size = std::array::from_fn(|axis| body.max[axis] - body.min[axis]);
            for _ in 0..5 {
                let (position, velocity) = feeding_star(view.position, size, random.random());
                host.effects.custom_particles(
                    args.world,
                    "farmersdelight:star",
                    position,
                    velocity,
                    1.0,
                    0,
                    32.0,
                );
            }
        }
    }
    if !args.creative {
        if item.id == DOG_FOOD
            && let Some(bowl) = Stack::plain("minecraft:bowl").bytes()
        {
            args.give(&bowl);
        }
        args.stack.shrink(1);
    }
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::feeding_star;

    #[test]
    fn feeding_stars_sample_full_width_and_keep_both_vertical_offsets() {
        let (position, [x, y, z]) = feeding_star(
            [10.0, 20.0, 30.0],
            [2.0, 3.0, 2.0],
            [0.0, 0.5, 0.75, 0.25, 0.5, 0.5, 0.75, 0.25],
        );
        assert_eq!(position, [8.0, 22.3, 31.0]);
        assert!((x + 0.0012).abs() < 1e-12);
        assert!((y - 0.101).abs() < 1e-12);
        assert_eq!(z, 0.0);
        let (_, centered) = feeding_star([0.0; 3], [1.0; 3], [0.5; 8]);
        assert_eq!(centered, [0.0, 0.101, 0.0]);
    }

    #[test]
    fn feeding_stars_slow_down_instead_of_rising_at_the_average_speed() {
        let catalog: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/assets/farmersdelight/moddedmc/particles.json"
        ))
        .unwrap();
        let profile = &catalog["star"];
        assert_eq!(profile["lifetime"], 16);
        assert_eq!(profile["start_size"], 0.15);
        assert_eq!(profile["end_size"], 0.30);
        assert_eq!(profile["trail"]["growth"], 0);
        let drag = profile["trail"]["friction"].as_f64().unwrap();
        let (_, velocity) = feeding_star([0.0; 3], [1.0; 3], [0.5; 8]);
        let rise = |n| velocity[1] * (1.0 - drag.powi(n)) / (1.0 - drag);
        assert!((rise(1) - 0.101).abs() < 1e-10);
        assert!((rise(8) - 0.50556421).abs() < 1e-7);
        assert!((rise(16) - 0.65683808).abs() < 1e-7);
    }
}
