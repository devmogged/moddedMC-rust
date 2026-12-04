use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::Entity,
    items::{Item, ItemDefaults},
};

use crate::worldroot::compound;

struct Set {
    ids: [&'static str; 4],
    names: [&'static str; 4],
    carrier: &'static str,
    repair: &'static str,
    durability: i32,
    defense: [f64; 4],
    toughness: f64,
    resistance: [f64; 4],
    health: [f64; 4],
    enchantment: i32,
    epic: bool,
}

// Slot order follows ArmorItem.Type in the 0.9.88 stats below.
const SLOTS: [(&str, &str, i32); 4] = [
    ("helmet", "head", 11),
    ("chestplate", "chest", 16),
    ("leggings", "legs", 15),
    ("boots", "feet", 13),
];

const SETS: &[Set] = &[
    Set {
        ids: [
            "draconian_helmet",
            "draconian_chestplate",
            "draconian_leggings",
            "draconian_boots",
        ],
        names: [
            "Draconian Helmet",
            "Draconian Chestplate",
            "Draconian Leggings",
            "Draconian Boots",
        ],
        carrier: "leather",
        repair: "draconian_flesh",
        durability: 25,
        defense: [3.0, 7.0, 5.0, 3.0],
        toughness: 1.0,
        resistance: [0.0; 4],
        health: [0.0; 4],
        enchantment: 18,
        epic: false,
    },
    Set {
        ids: [
            "blood_tempest_helmet",
            "blood_tempest_chestplate",
            "blood_tempest_leggings",
            "blood_tempest_boots",
        ],
        names: [
            "Blood Tempest Helmet",
            "Blood Tempest Chestplate",
            "Blood Tempest Leggings",
            "Blood Tempest Boots",
        ],
        carrier: "netherite",
        repair: "dragonheart_chunk",
        durability: 45,
        defense: [4.0, 9.0, 7.0, 4.0],
        toughness: 4.0,
        resistance: [0.15; 4],
        health: [0.0; 4],
        enchantment: 18,
        epic: true,
    },
    Set {
        ids: [
            "dragonlord_helmet",
            "dragonlord_chestplate",
            "dragonlord_leggings",
            "dragonlord_boots",
        ],
        names: [
            "Dragonlord Helmet",
            "Dragonlord Chestplate",
            "Dragonlord Leggings",
            "Dragonlord Boots",
        ],
        carrier: "netherite",
        repair: "dragonheart_alloy",
        durability: 55,
        defense: [5.0, 10.0, 8.0, 5.0],
        toughness: 5.0,
        resistance: [0.15, 0.5, 0.25, 0.1],
        health: [0.1, 0.15, 0.15, 0.1],
        enchantment: 20,
        epic: true,
    },
];

pub fn names() -> impl Iterator<Item = (&'static str, &'static str)> {
    SETS.iter()
        .flat_map(|set| set.ids.into_iter().zip(set.names))
}

fn attributes(set: &Set, index: usize, slot: &str) -> Value {
    Value::List(
        [
            ("armor", set.defense[index], "add_value"),
            ("armor_toughness", set.toughness, "add_value"),
            ("knockback_resistance", set.resistance[index], "add_value"),
            ("max_health", set.health[index], "add_multiplied_base"),
        ]
        .into_iter()
        .filter(|(_, amount, _)| *amount != 0.0)
        .map(|(name, amount, operation)| {
            compound([
                ("type", Value::String(format!("minecraft:{name}"))),
                (
                    "id",
                    Value::String(format!("saintsdragons:armor/{slot}/{name}")),
                ),
                ("amount", Value::Double(amount)),
                ("operation", Value::String(operation.to_owned())),
                ("slot", Value::String(slot.to_owned())),
            ])
        })
        .collect(),
    )
}

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for set in SETS {
        for (index, (kind, slot, wear)) in SLOTS.into_iter().enumerate() {
            let path = set.ids[index];
            let carrier = format!("minecraft:{}_{kind}", set.carrier);
            let model = if cfg!(feature = "original-assets") {
                format!("saintsdragons:item/{path}")
            } else {
                format!("minecraft:item/{}_{kind}", set.carrier)
            };
            let mut components = HashMap::from([
                ("minecraft:max_damage", Value::Int(wear * set.durability)),
                (
                    "minecraft:enchantable",
                    compound([("value", Value::Int(set.enchantment))]),
                ),
                (
                    "minecraft:repairable",
                    compound([(
                        "items",
                        Value::String(format!("#saintsdragons:{}_repair", set.repair)),
                    )]),
                ),
                (
                    "minecraft:attribute_modifiers",
                    attributes(set, index, slot),
                ),
            ]);
            if set.epic {
                components.insert("minecraft:rarity", Value::String("epic".to_owned()));
            }
            let nbt = fastnbt::to_bytes(&HashMap::from([
                ("id", Value::String(carrier.clone())),
                (
                    "components",
                    Value::Compound(
                        components
                            .into_iter()
                            .map(|(id, value)| (id.to_owned(), value))
                            .collect(),
                    ),
                ),
            ]))
            .map_err(|_| RegistrationError::InvalidDefinition)?;
            defaults.add_item(
                registry,
                &Item {
                    id: &format!("saintsdragons:{path}"),
                    display_name: set.names[index],
                    carrier: &carrier,
                    model: &model,
                },
                &nbt,
            )?;
        }
    }
    Ok(())
}

/// The full Dragonlord set, head to feet.
pub const DRAGONLORD: [&str; 4] = [
    "saintsdragons:dragonlord_helmet",
    "saintsdragons:dragonlord_chestplate",
    "saintsdragons:dragonlord_leggings",
    "saintsdragons:dragonlord_boots",
];
pub const BLOOD_TEMPEST: [&str; 4] = [
    "saintsdragons:blood_tempest_helmet",
    "saintsdragons:blood_tempest_chestplate",
    "saintsdragons:blood_tempest_leggings",
    "saintsdragons:blood_tempest_boots",
];

// Both Java set bonuses check the armor item's class in each occupied slot.
pub fn full_set(armor: [&str; 4], set: &[&str; 4]) -> bool {
    armor.iter().all(|piece| set.contains(piece))
}

/// `DragonlordArmorSetBonus.FALL_DAMAGE_BLOCK_THRESHOLD`.
const FALL_BLOCK_DISTANCE: f32 = 16.0;
#[derive(Debug, PartialEq, Eq)]
enum BlockedDamage {
    Fall,
    Fire,
    Explosion,
}

/// The released set consults the active damage tags, including datapack additions.
fn blocked_damage(fall_distance: f32, in_tag: impl Fn(&str) -> bool) -> Option<BlockedDamage> {
    if in_tag("minecraft:is_fall") && fall_distance <= FALL_BLOCK_DISTANCE {
        Some(BlockedDamage::Fall)
    } else if in_tag("minecraft:is_fire") {
        Some(BlockedDamage::Fire)
    } else if in_tag("minecraft:is_explosion") {
        Some(BlockedDamage::Explosion)
    } else {
        None
    }
}

/// `DragonlordArmorSetBonus.blocksDamage`: the full set ignores short falls, fire and blasts.
pub fn worn_hurt(
    _world: World<'_>,
    _item: &str,
    wearer: Entity<'_>,
    armor: [&str; 4],
    damage_type: &str,
    amount: f32,
    fall_distance: f32,
) -> f32 {
    if full_set(armor, &BLOOD_TEMPEST) && crate::player_moves::dodge_blocks(wearer, damage_type) {
        return -1.0;
    }
    if !full_set(armor, &DRAGONLORD) {
        return amount;
    }
    let blocked = blocked_damage(fall_distance, |tag| {
        crate::TAGS
            .get()
            .is_some_and(|tags| tags.contains("damage_type", tag, damage_type))
    });
    match blocked {
        Some(BlockedDamage::Fall) => wearer.reset_fall_distance(),
        Some(BlockedDamage::Fire) => {
            if let Some(mobs) = crate::MOBS.get() {
                mobs.set_on_fire(wearer, 0);
            }
        }
        Some(BlockedDamage::Explosion) => {}
        None => return amount,
    }
    -1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_bonus_checks_item_family_in_every_slot() {
        for set in [&DRAGONLORD, &BLOOD_TEMPEST] {
            assert!(full_set(*set, set));
            assert!(full_set([set[0]; 4], set));
            assert!(full_set([set[3], set[1], set[2], set[0]], set));
            assert!(!full_set([set[0], set[1], set[2], "minecraft:air"], set));
        }
        assert!(!full_set(
            [
                DRAGONLORD[0],
                DRAGONLORD[1],
                DRAGONLORD[2],
                BLOOD_TEMPEST[3]
            ],
            &DRAGONLORD
        ));
    }

    #[test]
    fn dragonlord_immunity_follows_active_tags_and_fall_threshold() {
        let fall = |tag: &str| tag == "minecraft:is_fall";
        assert_eq!(blocked_damage(16.0, fall), Some(BlockedDamage::Fall));
        assert_eq!(blocked_damage(16.01, fall), None);
        assert_eq!(
            blocked_damage(40.0, |tag| tag == "minecraft:is_fire"),
            Some(BlockedDamage::Fire)
        );
        assert_eq!(
            blocked_damage(40.0, |tag| tag == "minecraft:is_explosion"),
            Some(BlockedDamage::Explosion)
        );
        assert_eq!(blocked_damage(0.0, |_| false), None);
        assert_eq!(blocked_damage(16.0, |_| true), Some(BlockedDamage::Fall));
        assert_eq!(blocked_damage(17.0, |_| true), Some(BlockedDamage::Fire));
    }
}
