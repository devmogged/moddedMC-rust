//! Source attributes and standalone items for the third species pack.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, UseMob, UseResult},
    items::{self, Item},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use std::collections::HashMap;

const TAME_STATE: &str = "alexsmobs:pack3_taming";

#[derive(Default)]
struct Taming {
    owner: Option<[u8; 16]>,
    feedings: u8,
}

impl Taming {
    fn load(mob: Entity<'_>) -> Self {
        let Some(data) = mob
            .data(TAME_STATE)
            .and_then(|data| fastnbt::from_bytes::<HashMap<String, Value>>(&data).ok())
        else {
            return Self::default();
        };
        let owner = match data.get("Owner") {
            Some(Value::ByteArray(uuid)) => uuid
                .iter()
                .map(|&b| b as u8)
                .collect::<Vec<_>>()
                .try_into()
                .ok(),
            _ => None,
        };
        let feedings = match data.get("Feedings") {
            Some(Value::Int(count)) => u8::try_from(*count).unwrap_or_default(),
            _ => 0,
        };
        Self { owner, feedings }
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        let mut data = HashMap::from([("Feedings", Value::Int(i32::from(self.feedings)))]);
        if let Some(uuid) = self.owner {
            data.insert(
                "Owner",
                Value::ByteArray(fastnbt::ByteArray::new(uuid.map(|b| b as i8).to_vec())),
            );
        }
        fastnbt::to_bytes(&data).is_ok_and(|bytes| mob.set_data(TAME_STATE, &bytes))
    }
}

fn kangaroo_tame(feedings: u8, coin: bool) -> bool {
    feedings > 15 || (feedings > 10 && coin)
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::MobUse)?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    entities::require()?.require_extension(EntitiesExtension::Data)?;
    mobs::require()?.require_extension(mobs::MobsExtension::AgeAndBreeding)?;
    mobs::require()?.require_extension(mobs::MobsExtension::LogicalBreeding)?;
    mobs::require()?.require_extension(mobs::MobsExtension::EggLaying)?;
    Ok(())
}

fn use_mob(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs), Ok(tags)) =
        (click.mob, click.player, mobs::require(), tags::require())
    else {
        return UseResult::Pass;
    };
    let Some(kind) = mobs.kind(mob) else {
        return UseResult::Pass;
    };
    let Some(item) = click
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
        .and_then(|mut stack| match stack.remove("id") {
            Some(Value::String(id)) => Some(id),
            _ => None,
        })
    else {
        return UseResult::Pass;
    };
    let tag = match kind {
        "alexsmobs:kangaroo" => Some("alexsmobs:kangaroo_tameables"),
        "alexsmobs:capuchin_monkey" => Some("alexsmobs:capuchin_monkey_tameables"),
        _ => None,
    };
    let mut state = Taming::load(mob);
    let tamed = state.owner.is_some();
    if tamed || !tag.is_some_and(|tag| tags.contains("item", tag, &item)) {
        if breeding_tag(kind, tamed).is_some_and(|tag| tags.contains("item", tag, &item)) {
            return if mobs.feed_breeding(mob, player, &mut click.stack) {
                UseResult::Success
            } else {
                UseResult::Fail
            };
        }
        // Don't let the vanilla carrier accept its own unrelated breeding foods.
        if mobs.is_breeding_food(mob, &item)
            || (kind == "alexsmobs:capuchin_monkey" && item == "minecraft:bone")
        {
            return UseResult::Fail;
        }
        return UseResult::Pass;
    }
    let Some(uuid) = mobs.uuid(player) else {
        return UseResult::Fail;
    };
    if click.stack.count() == 0 {
        return UseResult::Fail;
    }
    let success = if kind == "alexsmobs:kangaroo" {
        state.feedings = state.feedings.saturating_add(1);
        kangaroo_tame(state.feedings, super::random(2) == 0)
    } else {
        super::random(5) == 0
    };
    if success {
        state.owner = Some(uuid);
    }
    if !state.save(mob) {
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    if success {
        mobs.make_persistent(mob);
    }
    mobs.tame_effect(click.world, mob, success);
    UseResult::Success
}

/// Released isFood predicates. The elephant, gorilla and capuchin
/// only accept breeding food once tamed; emus and kangaroos do not.
pub fn breeding_tag(kind: &str, tamed: bool) -> Option<&'static str> {
    match kind {
        "alexsmobs:elephant" if tamed => Some("alexsmobs:elephant_breedables"),
        "alexsmobs:gorilla" if tamed => Some("alexsmobs:gorilla_breedables"),
        "alexsmobs:capuchin_monkey" if tamed => Some("alexsmobs:capuchin_monkey_breedables"),
        "alexsmobs:kangaroo" => Some("alexsmobs:kangaroo_breedables"),
        "alexsmobs:emu" => Some("alexsmobs:emu_breedables"),
        _ => None,
    }
}

type Species = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(&'static str, f64)],
);
pub const SPECIES: &[Species] = &[
    (
        "alexsmobs:elephant",
        "Elephant",
        "minecraft:cow",
        &[
            ("minecraft:max_health", 85.),
            ("minecraft:follow_range", 32.),
            ("minecraft:knockback_resistance", 0.9_f32 as f64),
            ("minecraft:attack_damage", 10.),
            ("minecraft:movement_speed", 0.35_f32 as f64),
        ],
    ),
    (
        "alexsmobs:gorilla",
        "Gorilla",
        "minecraft:polar_bear",
        &[
            ("minecraft:max_health", 30.),
            ("minecraft:follow_range", 32.),
            ("minecraft:armor", 0.),
            ("minecraft:attack_damage", 7.),
            ("minecraft:knockback_resistance", 0.5),
            ("minecraft:movement_speed", 0.25),
        ],
    ),
    (
        "alexsmobs:kangaroo",
        "Kangaroo",
        "minecraft:horse",
        &[
            ("minecraft:max_health", 22.),
            ("minecraft:follow_range", 32.),
            ("minecraft:movement_speed", 0.5),
            ("minecraft:attack_damage", 4.),
        ],
    ),
    (
        "alexsmobs:emu",
        "Emu",
        "minecraft:chicken",
        &[
            ("minecraft:max_health", 20.),
            ("minecraft:movement_speed", 0.35_f32 as f64),
            ("minecraft:attack_damage", 3.),
        ],
    ),
    (
        "alexsmobs:capuchin_monkey",
        "Capuchin Monkey",
        "minecraft:wolf",
        &[
            ("minecraft:max_health", 10.),
            ("minecraft:attack_damage", 2.),
            ("minecraft:movement_speed", 0.4_f32 as f64),
        ],
    ),
];

fn compound(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
    )
}

fn string(s: &str) -> Value {
    Value::String(s.to_owned())
}

const SAVANNA: &[&str] = &[
    "#minecraft:is_savanna",
    "terralith:arid_highlands",
    "terralith:brushland",
    "terralith:fractured_savanna",
    "terralith:savanna_badlands",
    "terralith:savanna_slopes",
    "terralith:red_oasis",
];
const JUNGLE: &[&str] = &[
    "minecraft:jungle",
    "minecraft:sparse_jungle",
    "terralith:amethyst_canyon",
    "terralith:amethyst_rainforest",
    "terralith:jungle_mountains",
    "terralith:rocky_jungle",
    "terralith:tropical_jungle",
    "terralith:skylands_summer",
];

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let (tag, air) = match check.kind {
        "alexsmobs:elephant" => return true,
        "alexsmobs:gorilla" => ("alexsmobs:gorilla_spawns", true),
        "alexsmobs:kangaroo" => ("alexsmobs:kangaroo_spawns", false),
        "alexsmobs:emu" => ("alexsmobs:emu_spawns", false),
        "alexsmobs:capuchin_monkey" => ("alexsmobs:capuchin_monkey_spawns", true),
        _ => return false,
    };
    let (Ok(content), Ok(tags)) = (content::require(), tags::require()) else {
        return false;
    };
    let floor = Pos {
        y: check.position.y - 1,
        ..check.position
    };
    let mut states = [0];
    if !world.read(&[floor], &mut states) {
        return false;
    }
    let Some(state) = content.describe_state(states[0]) else {
        return false;
    };
    let block = state.split('[').next().unwrap_or(&state);
    (tags.contains("block", tag, block) || (air && block == "minecraft:air"))
        && world
            .raw_brightness(check.position, 0)
            .is_some_and(|light| light > 8)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    // shortcut: carrier models and native goals are temporary; exact geometry,
    // movement, and selective native goal replacement need the shared host work.
    for &(id, _, carrier, attributes) in SPECIES {
        mobs.add_mob(
            reg,
            &Mob {
                id,
                carrier,
                attributes,
            },
        )?;
    }
    let interaction = interaction::require().map_err(missing)?;
    for (kind, priority) in [
        ("alexsmobs:elephant", 3),
        ("alexsmobs:gorilla", 5),
        ("alexsmobs:kangaroo", 3),
        ("alexsmobs:emu", 3),
        ("alexsmobs:capuchin_monkey", 7),
    ] {
        interaction.on_use_mob(reg, kind, use_mob)?;
        mobs.add_breeding_goal(reg, kind, priority, 1.0)?;
    }
    mobs.set_egg_lay_table(reg, "alexsmobs:emu", "alexsmobs:gameplay/emu_lay")?;
    for (kind, weight, min_count, max_count, base, extra, carrier_rules) in [
        (
            "alexsmobs:elephant",
            30,
            3,
            5,
            SAVANNA,
            &["terralith:shrubland"][..],
            true,
        ),
        ("alexsmobs:gorilla", 25, 7, 7, JUNGLE, &[][..], false),
        (
            "alexsmobs:kangaroo",
            25,
            3,
            5,
            SAVANNA,
            &[
                "#minecraft:is_badlands",
                "terralith:warped_mesa",
                "terralith:white_mesa",
                "biomesoplenty:lush_desert",
            ][..],
            false,
        ),
        (
            "alexsmobs:emu",
            20,
            2,
            5,
            SAVANNA,
            &[
                "#minecraft:is_badlands",
                "terralith:warped_mesa",
                "terralith:white_mesa",
                "biomesoplenty:lush_desert",
            ][..],
            false,
        ),
        (
            "alexsmobs:capuchin_monkey",
            28,
            9,
            16,
            JUNGLE,
            &["minecraft:mangrove_swamp"][..],
            false,
        ),
    ] {
        for biome in base.iter().chain(extra) {
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind,
                    biomes: biome,
                    category: SpawnCategory::Creature,
                    weight,
                    min_count,
                    max_count,
                    location: SpawnLocation::OnGround,
                    carrier_rules,
                },
                super::spawn_rule,
            )?;
        }
    }
    let defaults = items::require_defaults().map_err(missing)?;
    for (id, name, model, nutrition, modifier, max_stack, bowl) in [
        ("banana", "Banana", "apple", 4, 0.3_f32, 64, false),
        (
            "sopa_de_macaco",
            "Sopa de Macaco",
            "mushroom_stew",
            5,
            0.4,
            1,
            true,
        ),
        ("boiled_emu_egg", "Boiled Emu Egg", "egg", 4, 1., 64, false),
        (
            "kangaroo_meat",
            "Raw Kangaroo Meat",
            "beef",
            4,
            0.6,
            64,
            false,
        ),
        (
            "cooked_kangaroo_meat",
            "Cooked Kangaroo Meat",
            "cooked_beef",
            8,
            0.85,
            64,
            false,
        ),
        (
            "kangaroo_burger",
            "Kangaroo Burger",
            "cooked_beef",
            12,
            1.,
            64,
            false,
        ),
    ] {
        let carrier = if bowl {
            "minecraft:mushroom_stew"
        } else {
            "minecraft:paper"
        };
        let mut components = HashMap::from([
            ("minecraft:max_stack_size".to_owned(), Value::Int(max_stack)),
            (
                "minecraft:food".to_owned(),
                compound([
                    ("nutrition", Value::Int(nutrition)),
                    ("saturation", Value::Float(nutrition as f32 * modifier * 2.)),
                ]),
            ),
            (
                "minecraft:consumable".to_owned(),
                compound([
                    ("consume_seconds", Value::Float(1.6)),
                    ("animation", string("eat")),
                    ("has_consume_particles", Value::Byte(1)),
                ]),
            ),
        ]);
        if bowl {
            components.insert(
                "minecraft:use_remainder".to_owned(),
                compound([("id", string("minecraft:bowl")), ("count", Value::Int(1))]),
            );
        }
        let bytes = fastnbt::to_bytes(&HashMap::from([
            ("id", string(carrier)),
            ("components", Value::Compound(components)),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id: &format!("alexsmobs:{id}"),
                display_name: name,
                carrier,
                model: &format!("minecraft:item/{model}"),
            },
            &bytes,
        )?;
    }
    for (id, name, model, count) in [
        ("ancient_dart", "Ancient Dart", "arrow", 1),
        ("emu_egg", "Emu Egg", "egg", 8),
        ("emu_feather", "Emu Feather", "feather", 64),
        ("kangaroo_hide", "Kangaroo Hide", "leather", 64),
    ] {
        let mut components =
            HashMap::from([("minecraft:max_stack_size".to_owned(), Value::Int(count))]);
        if id == "ancient_dart" {
            components.insert("minecraft:rarity".to_owned(), string("uncommon"));
        }
        let bytes = fastnbt::to_bytes(&HashMap::from([
            ("id", string("minecraft:paper")),
            ("components", Value::Compound(components)),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id: &format!("alexsmobs:{id}"),
                display_name: name,
                carrier: "minecraft:paper",
                model: &format!("minecraft:item/{model}"),
            },
            &bytes,
        )?;
    }
    let carrier = "minecraft:leather_leggings";
    let armor = |attribute: &str, amount: f64| {
        compound([
            ("type", string(attribute)),
            (
                "id",
                string(&format!(
                    "alexsmobs:emu_leggings/{}",
                    attribute.split(':').next_back().unwrap_or(attribute)
                )),
            ),
            ("amount", Value::Double(amount)),
            ("operation", string("add_value")),
            ("slot", string("legs")),
        ])
    };
    let components = compound([
        ("minecraft:max_damage", Value::Int(15 * 9)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(20))]),
        ),
        (
            "minecraft:repairable",
            compound([("items", string("alexsmobs:emu_feather"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![
                armor("minecraft:armor", 4.),
                armor("minecraft:armor_toughness", 0.5),
            ]),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", string("legs")),
                ("equip_sound", string("minecraft:item.armor.equip_leather")),
                ("asset_id", string("minecraft:leather")),
            ]),
        ),
    ]);
    let bytes = fastnbt::to_bytes(&HashMap::from([
        ("id", string(carrier)),
        ("components", components),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        reg,
        &Item {
            id: "alexsmobs:emu_leggings",
            display_name: "Emu Leggings",
            carrier,
            model: "minecraft:item/leather_leggings",
        },
        &bytes,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kangaroo_taming_requires_eleven_feedings_and_is_guaranteed_at_sixteen() {
        assert!(!kangaroo_tame(10, true));
        assert!(kangaroo_tame(11, true));
        assert!(!kangaroo_tame(15, false));
        assert!(kangaroo_tame(16, false));
    }

    #[test]
    fn released_breeding_food_requires_taming_for_three_species() {
        for kind in [
            "alexsmobs:elephant",
            "alexsmobs:gorilla",
            "alexsmobs:capuchin_monkey",
        ] {
            assert!(breeding_tag(kind, false).is_none());
            assert!(breeding_tag(kind, true).is_some());
        }
        for kind in ["alexsmobs:emu", "alexsmobs:kangaroo"] {
            assert_eq!(breeding_tag(kind, false), breeding_tag(kind, true));
            assert!(breeding_tag(kind, false).is_some());
        }
    }
}
