//! Knife item defaults from Farmer's Delight 1.21.1-1.3.4.

mod backstabbing;
mod use_block;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::Entity,
    equipment::{self, Equipment},
    items::{Item, ItemDefaults},
    living_knockback::{self, LivingKnockback},
};
use std::{collections::HashMap, sync::OnceLock};

static KNOCKBACK: OnceLock<(LivingKnockback, Equipment)> = OnceLock::new();

struct Knife {
    path: &'static str,
    name: &'static str,
    tier: &'static str,
    durability: i32,
    mining_speed: f32,
    attack_bonus: f64,
    enchantability: i32,
    repair_item: &'static str,
}

const KNIVES: [Knife; 5] = [
    Knife {
        path: "flint_knife",
        name: "Flint Knife",
        tier: "wooden",
        durability: 131,
        mining_speed: 4.0,
        attack_bonus: 1.0,
        enchantability: 5,
        repair_item: "minecraft:flint",
    },
    Knife {
        path: "iron_knife",
        name: "Iron Knife",
        tier: "iron",
        durability: 250,
        mining_speed: 6.0,
        attack_bonus: 2.0,
        enchantability: 14,
        repair_item: "minecraft:iron_ingot",
    },
    Knife {
        path: "diamond_knife",
        name: "Diamond Knife",
        tier: "diamond",
        durability: 1561,
        mining_speed: 8.0,
        attack_bonus: 3.0,
        enchantability: 10,
        repair_item: "minecraft:diamond",
    },
    Knife {
        path: "golden_knife",
        name: "Golden Knife",
        tier: "gold",
        durability: 32,
        mining_speed: 12.0,
        attack_bonus: 0.0,
        enchantability: 22,
        repair_item: "minecraft:gold_ingot",
    },
    Knife {
        path: "netherite_knife",
        name: "Netherite Knife",
        tier: "netherite",
        durability: 2031,
        mining_speed: 9.0,
        attack_bonus: 4.0,
        enchantability: 15,
        repair_item: "minecraft:netherite_ingot",
    },
];

fn compound(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        fields
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}

fn string(value: impl Into<String>) -> Value {
    Value::String(value.into())
}

fn modifier(attribute: &str, amount: f64) -> Value {
    compound([
        ("type", string(format!("minecraft:{attribute}"))),
        ("id", string(format!("minecraft:base_{attribute}"))),
        ("amount", Value::Double(amount)),
        ("operation", string("add_value")),
        ("slot", string("mainhand")),
    ])
}

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    backstabbing::start()?;
    let policy = living_knockback::require()?;
    let equipment = equipment::require()?;
    equipment.require_living_hands()?;
    let _ = KNOCKBACK.set((policy, equipment));
    use_block::start()
}

fn knockback_strength(
    _: World<'_>,
    _: Entity<'_>,
    credit: Option<Entity<'_>>,
    original: f64,
    current: f64,
) -> f64 {
    let held = credit.and_then(|credit| KNOCKBACK.get()?.1.living_held_item(credit, true));
    if held
        .as_deref()
        .and_then(|id| id.strip_prefix("farmersdelight:"))
        .is_some_and(|path| KNIVES.iter().any(|knife| knife.path == path))
    {
        // KnifeEvents subtracts 0.1f from LivingKnockBackEvent.getOriginalStrength().
        f64::from(original as f32 - 0.1)
    } else {
        current
    }
}

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    use_block::register(registry)?;
    KNOCKBACK
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .0
        .on_strength(registry, knockback_strength)?;
    const CARRIER: &str = "minecraft:paper";

    for knife in KNIVES {
        let id = format!("farmersdelight:{}", knife.path);
        let mut components = vec![
            ("minecraft:max_stack_size", Value::Int(1)),
            ("minecraft:max_damage", Value::Int(knife.durability)),
            (
                "minecraft:enchantable",
                compound([("value", Value::Int(knife.enchantability))]),
            ),
            (
                "minecraft:repairable",
                compound([("items", string(knife.repair_item))]),
            ),
            (
                "minecraft:weapon",
                compound([("item_damage_per_attack", Value::Int(1))]),
            ),
            (
                "minecraft:attribute_modifiers",
                Value::List(vec![
                    modifier("attack_damage", knife.attack_bonus + 0.5),
                    modifier("attack_speed", -2.0),
                ]),
            ),
            (
                "minecraft:tool",
                compound([
                    ("can_destroy_blocks_in_creative", Value::Byte(0)),
                    (
                        "rules",
                        Value::List(vec![
                            compound([
                                (
                                    "blocks",
                                    string(format!("#minecraft:incorrect_for_{}_tool", knife.tier)),
                                ),
                                ("correct_for_drops", Value::Byte(0)),
                            ]),
                            compound([
                                ("blocks", string("#farmersdelight:mineable/knife")),
                                ("speed", Value::Float(knife.mining_speed)),
                                ("correct_for_drops", Value::Byte(1)),
                            ]),
                        ]),
                    ),
                ]),
            ),
        ];
        if knife.tier == "netherite" {
            components.push((
                "minecraft:damage_resistant",
                compound([("types", string("#minecraft:is_fire"))]),
            ));
        }
        let bytes = fastnbt::to_bytes(&HashMap::from([
            ("id", string(CARRIER)),
            ("components", compound(components)),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            registry,
            &Item {
                id: &id,
                display_name: knife.name,
                carrier: CARRIER,
                model: &format!("farmersdelight:item/{}", knife.path),
            },
            &bytes,
        )?;
        backstabbing::register(registry, &id)?;
    }
    Ok(())
}
