//! AMEffectRegistry and ProperBrewingRecipe from Alex's Mobs 1.22.9.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, brewing,
    content::World,
    effects::{self, EffectCategory, EffectInstance, EffectModifier, EffectModifierOperation},
    entities::{self, Entity, EntityChange},
    mob_ai, mobs,
};

const KNOCKBACK: &str = "alexsmobs:knockback_resistance";
const LAVA_VISION: &str = "alexsmobs:lava_vision";
const POISON_RESISTANCE: &str = "alexsmobs:poison_resistance";
pub(super) const BUG_PHEROMONES: &str = "alexsmobs:bug_pheromones";
const SOULSTEAL: &str = "alexsmobs:soulsteal";
const CLINGING: &str = "alexsmobs:clinging";

const POTION: &str = "minecraft:potion";
const SPLASH: &str = "minecraft:splash_potion";
const LINGERING: &str = "minecraft:lingering_potion";
const REDSTONE: &str = "minecraft:redstone";
const GLOWSTONE: &str = "minecraft:glowstone_dust";
const POISON_BOTTLE: &str = "alexsmobs:poison_bottle";

struct Potion {
    name: &'static str,
    effect: &'static str,
    ticks: i32,
    level: u8,
    color: i32,
}

const POTIONS: [Potion; 15] = [
    Potion::new("knockback_resistance", KNOCKBACK, 3600, 0, 0x865337),
    Potion::new("long_knockback_resistance", KNOCKBACK, 9600, 0, 0x865337),
    Potion::new("strong_knockback_resistance", KNOCKBACK, 1800, 1, 0x865337),
    Potion::new("lava_vision", LAVA_VISION, 3600, 0, 0xff6a00),
    Potion::new("long_lava_vision", LAVA_VISION, 9600, 0, 0xff6a00),
    Potion::new("speed_iii", "minecraft:speed", 2200, 2, 0x33ebff),
    Potion::new("poison_resistance", POISON_RESISTANCE, 3600, 0, 0x51ffaf),
    Potion::new(
        "long_poison_resistance",
        POISON_RESISTANCE,
        9600,
        0,
        0x51ffaf,
    ),
    Potion::new("bug_pheromones", BUG_PHEROMONES, 3600, 0, 0x78464b),
    Potion::new("long_bug_pheromones", BUG_PHEROMONES, 9600, 0, 0x78464b),
    Potion::new("soulsteal", SOULSTEAL, 3600, 0, 0x93fdff),
    Potion::new("long_soulsteal", SOULSTEAL, 9600, 0, 0x93fdff),
    Potion::new("strong_soulsteal", SOULSTEAL, 1800, 1, 0x93fdff),
    Potion::new("clinging", CLINGING, 3600, 0, 0xbd4b4b),
    Potion::new("long_clinging", CLINGING, 9600, 0, 0xbd4b4b),
];

const RECIPES: [(&str, &str, &str); 17] = [
    (
        "minecraft:strength",
        "alexsmobs:bear_fur",
        "knockback_resistance",
    ),
    (
        "knockback_resistance",
        REDSTONE,
        "long_knockback_resistance",
    ),
    (
        "knockback_resistance",
        GLOWSTONE,
        "strong_knockback_resistance",
    ),
    (
        "alexsmobs:lava_bottle",
        "alexsmobs:bone_serpent_tooth",
        "lava_vision",
    ),
    ("lava_vision", REDSTONE, "long_lava_vision"),
    (
        "minecraft:poison",
        "alexsmobs:rattlesnake_rattle",
        POISON_BOTTLE,
    ),
    (
        POISON_BOTTLE,
        "alexsmobs:centipede_leg",
        "poison_resistance",
    ),
    (
        "alexsmobs:komodo_spit_bottle",
        "alexsmobs:centipede_leg",
        "poison_resistance",
    ),
    (
        "poison_resistance",
        "alexsmobs:komodo_spit",
        "long_poison_resistance",
    ),
    (
        "minecraft:strong_swiftness",
        "alexsmobs:gazelle_horn",
        "speed_iii",
    ),
    (
        "minecraft:awkward",
        "alexsmobs:cockroach_wing",
        "bug_pheromones",
    ),
    ("bug_pheromones", REDSTONE, "long_bug_pheromones"),
    ("minecraft:awkward", "alexsmobs:soul_heart", "soulsteal"),
    ("soulsteal", REDSTONE, "long_soulsteal"),
    ("soulsteal", GLOWSTONE, "strong_soulsteal"),
    ("minecraft:awkward", "alexsmobs:dropbear_claw", "clinging"),
    ("clinging", REDSTONE, "long_clinging"),
];

impl Potion {
    const fn new(
        name: &'static str,
        effect: &'static str,
        ticks: i32,
        level: u8,
        color: i32,
    ) -> Self {
        Self {
            name,
            effect,
            ticks,
            level,
            color,
        }
    }

    fn custom_name(&self) -> String {
        format!("alexs-mobs.{}", self.name)
    }

    fn stack(&self, form: &str) -> Result<Vec<u8>, RegistrationError> {
        potion_stack(
            form,
            HashMap::from([
                ("custom_name".into(), Value::String(self.custom_name())),
                ("custom_color".into(), Value::Int(self.color)),
            ]),
        )
    }
}

fn potion_stack(
    form: &str,
    contents: HashMap<String, Value>,
) -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(form.into())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:potion_contents".into(),
                Value::Compound(contents),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

fn recipe_stack(name: &str) -> Result<Vec<u8>, RegistrationError> {
    if let Some(potion) = POTIONS.iter().find(|potion| potion.name == name) {
        return potion.stack(POTION);
    }
    if name.starts_with("minecraft:") {
        return potion_stack(
            POTION,
            HashMap::from([("potion".into(), Value::String(name.into()))]),
        );
    }
    super::skunk_spray::stack(name).ok_or(RegistrationError::InvalidDefinition)
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    brewing::require()?;
    effects::require()?.require_custom_effects()?;
    entities::require()?.require_extension(entities::EntitiesExtension::Arthropod)?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let fx = effects::require().map_err(missing)?;
    let knockback = [EffectModifier {
        attribute: "minecraft:knockback_resistance",
        id: "alexsmobs:knockback_resistance",
        amount: 0.5,
        operation: EffectModifierOperation::AddValue,
    }];
    fx.register_custom_effect(
        reg,
        KNOCKBACK,
        EffectCategory::Beneficial,
        0x865337,
        &knockback,
        passive,
    )?;
    for (id, color, tick) in [
        (LAVA_VISION, 0xff6a00, passive as effects::CustomEffectTick),
        (POISON_RESISTANCE, 0x51ffaf, clear_poison),
        (BUG_PHEROMONES, 0x78464b, passive),
        (SOULSTEAL, 0x93fdff, passive),
        (CLINGING, 0xbd4b4b, cling),
    ] {
        fx.register_custom_effect(reg, id, EffectCategory::Beneficial, color, &[], tick)?;
    }

    let brewing = brewing::require().map_err(missing)?;
    for potion in &POTIONS {
        brewing.add_named_effect(
            reg,
            &potion.custom_name(),
            potion.effect,
            potion.ticks,
            potion.level,
        )?;
        let regular = potion.stack(POTION)?;
        let splash = potion.stack(SPLASH)?;
        brewing.add_recipe(reg, &regular, "minecraft:gunpowder", &splash)?;
        brewing.add_recipe(
            reg,
            &splash,
            "minecraft:dragon_breath",
            &potion.stack(LINGERING)?,
        )?;
    }
    for (input, ingredient, output) in RECIPES {
        brewing.add_recipe(
            reg,
            &recipe_stack(input)?,
            ingredient,
            &recipe_stack(output)?,
        )?;
    }
    entities::require()
        .map_err(missing)?
        .on_any_damage_accepted(reg, soulsteal)
}

fn passive(_: World<'_>, _: Entity<'_>, _: EffectInstance) -> bool {
    true
}

fn clear_poison(_: World<'_>, entity: Entity<'_>, _: EffectInstance) -> bool {
    entity.remove_effect("minecraft:poison");
    true
}

fn cling(world: World<'_>, entity: Entity<'_>, _: EffectInstance) -> bool {
    if let Ok(mobs) = mobs::require() {
        mobs.set_no_gravity(entity, false);
    }
    let (Some(view), Some(body)) = (entity.view(), entity.body()) else {
        return true;
    };
    let ceiling = Pos {
        x: view.position[0].floor() as i32,
        y: (body.max[1] + f64::from(1.51_f32)).floor() as i32,
        z: view.position[2].floor() as i32,
    };
    if !view.on_ground
        && (entity.vertical_collision() == Some(true) || world.face_sturdy(ceiling, 0))
    {
        entity.reset_fall_distance();
        if entity.flags() & entities::ENTITY_SNEAKING == 0 {
            let [x, y, z] = view.motion;
            let lift = if entity.horizontal_collision() == Some(true) {
                0.
            } else {
                f64::from(0.3_f32)
            };
            entity.change(&EntityChange {
                mask: entities::SET_MOTION,
                motion: [x * f64::from(0.998_f32), y + lift, z * f64::from(0.998_f32)],
                ..Default::default()
            });
        }
    }
    true
}

fn soulsteal(world: World<'_>, victim: Entity<'_>, kind: &str, _: f32, damage: f32, _: f32) {
    if damage <= 0. {
        return;
    }
    let (Ok(ai), Ok(es), Ok(fx), Ok(m)) = (
        mob_ai::require(),
        entities::require(),
        effects::require(),
        mobs::require(),
    ) else {
        return;
    };
    let Some((attacker, _)) = ai.damage_source() else {
        return;
    };
    es.with_entity(world, attacker, |attacker| {
        if kind == "minecraft:mob_attack"
            && m.kind(attacker) == Some(super::pack5::KOMODO)
            && m.passengers(attacker).is_empty()
        {
            super::pack5::komodo_poison(world, victim);
        }
        if let Some(instance) = fx.effect_instance(attacker, SOULSTEAL)
            && m.health(attacker)
                .is_some_and(|(health, max)| health > 0. && health < max)
        {
            let level = f32::from(instance.amplifier) + 1.;
            if (super::random(4) as f32) < 1. + level {
                m.heal(attacker, (damage / 2. * level).min(2. + 2. * level));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_release_routes_encode_and_use_distinct_named_variants() {
        for (input, _, output) in RECIPES {
            assert_ne!(recipe_stack(input).unwrap(), recipe_stack(output).unwrap());
        }
        let potion = POTIONS
            .iter()
            .find(|potion| potion.name == "strong_soulsteal")
            .unwrap();
        assert_eq!(
            (potion.effect, potion.ticks, potion.level),
            (SOULSTEAL, 1800, 1)
        );
        let stack: HashMap<String, Value> =
            fastnbt::from_bytes(&potion.stack(SPLASH).unwrap()).unwrap();
        assert_eq!(stack["id"], Value::String(SPLASH.into()));
        let Value::Compound(components) = &stack["components"] else {
            panic!("missing components")
        };
        let Value::Compound(contents) = &components["minecraft:potion_contents"] else {
            panic!("missing potion contents")
        };
        assert_eq!(
            contents["custom_name"],
            Value::String("alexs-mobs.strong_soulsteal".into())
        );
    }
}
