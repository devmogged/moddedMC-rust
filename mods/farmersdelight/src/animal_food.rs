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
            for _ in 0..5 {
                let position = std::array::from_fn(|axis| {
                    body.min[axis]
                        + random.random::<f64>() * (body.max[axis] - body.min[axis])
                        + if axis == 1 { 0.8 } else { 0.0 }
                });
                host.effects.custom_particles(
                    args.world,
                    "farmersdelight:star",
                    position,
                    [0.0, 0.043, 0.0],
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
