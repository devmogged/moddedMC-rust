use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::Entity,
    items::{Item, ItemDefaults},
};

use crate::worldroot::compound;

#[derive(Clone, Copy)]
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

fn configured_number(root: Option<&toml::Value>, key: &str, default: f64, max: f64) -> f64 {
    root.and_then(|value| value.get(key))
        .and_then(|value| {
            value
                .as_float()
                .or_else(|| value.as_integer().map(|n| n as f64))
        })
        .filter(|value| (0.0..=max).contains(value))
        .unwrap_or(default)
}

// Startup item modifiers follow the released bounded double fields.
// Do not reuse this policy for the separate worn-damage route.
fn registered_number(root: Option<&toml::Value>, key: &str, default: f64, max: f64) -> f64 {
    root.and_then(|value| value.get(key))
        .and_then(|value| {
            value
                .as_float()
                .or_else(|| value.as_integer().map(|n| n as f64))
        })
        .filter(|value| value.is_finite())
        .map(|value| if value <= 0.0 { 0.0 } else { value.min(max) })
        .unwrap_or(default)
}

fn configured_set(mut set: Set, root: Option<&toml::Value>) -> Set {
    let prefix = match set.repair {
        "dragonheart_chunk" => "bloodTempest",
        "dragonheart_alloy" => "dragonlord",
        _ => return set,
    };
    set.toughness = registered_number(
        root,
        &format!("{prefix}ArmorToughness"),
        set.toughness,
        100000.0,
    );
    for (index, piece) in ["Helmet", "Chestplate", "Leggings", "Boots"]
        .into_iter()
        .enumerate()
    {
        set.defense[index] = registered_number(
            root,
            &format!("{prefix}{piece}Armor"),
            set.defense[index],
            100000.0,
        );
        let resistance_key = if prefix == "dragonlord" {
            format!("{prefix}{piece}KnockbackResistance")
        } else {
            format!("{prefix}KnockbackResistance")
        };
        set.resistance[index] =
            registered_number(root, &resistance_key, set.resistance[index], 1.0);
        if prefix == "dragonlord" {
            set.health[index] = registered_number(
                root,
                &format!("{prefix}{piece}MaxHealthBonusPercent"),
                set.health[index] * 100.0,
                10000.0,
            ) / 100.0;
        }
    }
    set
}

fn armor_components(
    set: &Set,
    index: usize,
    slot: &str,
    wear: i32,
) -> HashMap<&'static str, Value> {
    let mut components = HashMap::from([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:max_damage", Value::Int(wear * set.durability)),
        ("minecraft:damage", Value::Int(0)),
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
        (
            "minecraft:equippable",
            compound([
                ("slot", Value::String(slot.into())),
                (
                    "equip_sound",
                    Value::String(format!("minecraft:item.armor.equip_{}", set.carrier)),
                ),
                (
                    "asset_id",
                    Value::String(format!("minecraft:{}", set.carrier)),
                ),
            ]),
        ),
    ]);
    if set.epic {
        components.insert("minecraft:rarity", Value::String("epic".to_owned()));
    }
    components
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

// The exact native item-default envelope produced at registration.
fn armor_registration_nbt(
    set: &Set,
    index: usize,
    slot: &str,
    wear: i32,
    carrier: &str,
) -> Result<Vec<u8>, RegistrationError> {
    let components = armor_components(set, index, slot, wear);
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(carrier.to_owned())),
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
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for set in SETS {
        let section = match set.repair {
            "dragonheart_chunk" => "blood_tempest",
            "dragonheart_alloy" => "dragonlord",
            _ => "",
        };
        let set =
            crate::config::with_armor_settings(section, |settings| configured_set(*set, settings));
        for (index, (kind, slot, wear)) in SLOTS.into_iter().enumerate() {
            let path = set.ids[index];
            // Neither epic armor family is fireproof as a dropped item in Java.
            // An iron carrier avoids inheriting netherite's fire immunity.
            let material = if set.epic { "iron" } else { set.carrier };
            let carrier = format!("minecraft:{material}_{kind}");
            let model = if cfg!(feature = "original-assets") {
                format!("saintsdragons:item/{path}")
            } else {
                format!("minecraft:item/{}_{kind}", set.carrier)
            };
            let nbt = armor_registration_nbt(&set, index, slot, wear, &carrier)?;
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
fn blocked_damage(
    fall_distance: f32,
    fire_resistance: f64,
    blast_resistance: f64,
    in_tag: impl Fn(&str) -> bool,
) -> Option<BlockedDamage> {
    if in_tag("minecraft:is_fall") && fall_distance <= FALL_BLOCK_DISTANCE {
        Some(BlockedDamage::Fall)
    } else if in_tag("minecraft:is_fire") && fire_resistance >= 100.0 {
        Some(BlockedDamage::Fire)
    } else if in_tag("minecraft:is_explosion") && blast_resistance >= 100.0 {
        // Either resistance can veto a source bearing both tags; the release
        // clears fire on a blocked fire-tagged source independently.
        Some(if in_tag("minecraft:is_fire") {
            BlockedDamage::Fire
        } else {
            BlockedDamage::Explosion
        })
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
    let (fire, blast) = crate::config::with_armor_settings("dragonlord", |settings| {
        (
            configured_number(settings, "dragonlordFireResistancePerPiece", 25.0, 100000.0) * 4.0,
            configured_number(
                settings,
                "dragonlordBlastResistancePerPiece",
                25.0,
                100000.0,
            ) * 4.0,
        )
    });
    let blocked = blocked_damage(fall_distance, fire, blast, |tag| {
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
mod resistance_tests {
    use super::*;
    fn blocked(tags: &[&str], fall: f32, fire: f64, blast: f64) -> Option<BlockedDamage> {
        blocked_damage(fall, fire, blast, |tag| tags.contains(&tag))
    }

    #[test]
    fn explosion_immunity_also_extinguishes_a_dual_tagged_fire_source() {
        let tags = &["minecraft:is_fire", "minecraft:is_explosion"];
        assert_eq!(blocked(tags, 20.0, 99.0, 100.0), Some(BlockedDamage::Fire));
        assert_eq!(blocked(tags, 20.0, 100.0, 0.0), Some(BlockedDamage::Fire));
        assert_eq!(blocked(tags, 20.0, 99.0, 99.0), None);
    }

    #[test]
    fn short_fall_precedes_extinguishing_and_nonfire_does_not_extinguish() {
        let tags = &[
            "minecraft:is_fall",
            "minecraft:is_fire",
            "minecraft:is_explosion",
        ];
        assert_eq!(blocked(tags, 16.0, 99.0, 100.0), Some(BlockedDamage::Fall));
        assert_eq!(blocked(tags, 16.01, 99.0, 100.0), Some(BlockedDamage::Fire));
        assert_eq!(
            blocked(&["minecraft:is_explosion"], 20.0, 0.0, 100.0),
            Some(BlockedDamage::Explosion)
        );
        assert_eq!(blocked(&["minecraft:is_fire"], 20.0, 99.0, 100.0), None);
    }
}

#[cfg(test)]
mod registration_settings_tests {
    use super::*;

    fn decoded_amounts(set: Set, root: Option<&toml::Value>, index: usize) -> [Option<f64>; 4] {
        let set = configured_set(set, root);
        let (kind, slot, wear) = SLOTS[index];
        let material = if set.epic { "iron" } else { set.carrier };
        let carrier = format!("minecraft:{material}_{kind}");
        let bytes = armor_registration_nbt(&set, index, slot, wear, &carrier)
            .expect("armor registration envelope");
        let stack: HashMap<String, Value> =
            fastnbt::from_bytes(&bytes).expect("decode actual registered stack");
        assert_eq!(stack["id"], Value::String(carrier));
        let Value::Compound(components) = &stack["components"] else {
            panic!("expected registered components");
        };
        let Value::List(modifiers) = &components["minecraft:attribute_modifiers"] else {
            panic!("expected registered attribute list");
        };
        let names = [
            "armor",
            "armor_toughness",
            "knockback_resistance",
            "max_health",
        ];
        let amounts = std::array::from_fn(|i| {
            let name = names[i];
            let mut matching = modifiers.iter().filter_map(|modifier| {
                let Value::Compound(modifier) = modifier else {
                    panic!("expected attribute modifier");
                };
                (modifier.get("type") == Some(&Value::String(format!("minecraft:{name}"))))
                    .then_some(modifier)
            });
            let modifier = matching.next()?;
            assert!(matching.next().is_none());
            assert_eq!(
                modifier["id"],
                Value::String(format!("saintsdragons:armor/{slot}/{name}"))
            );
            assert_eq!(modifier["slot"], Value::String(slot.into()));
            assert_eq!(
                modifier["operation"],
                Value::String(
                    if i == 3 {
                        "add_multiplied_base"
                    } else {
                        "add_value"
                    }
                    .into()
                )
            );
            match modifier.get("amount") {
                Some(Value::Double(amount)) => Some(*amount),
                _ => panic!("expected double attribute amount"),
            }
        });
        assert_eq!(modifiers.len(), amounts.iter().flatten().count());
        amounts
    }

    #[test]
    fn registration_projects_released_bounded_armor_modifiers() {
        let blood = toml::from_str::<toml::Value>(
            "bloodTempestHelmetArmor = -1
bloodTempestChestplateArmor = 100001
bloodTempestLeggingsArmor = 3.5
bloodTempestBootsArmor = -0.0
bloodTempestArmorToughness = 100001.0
bloodTempestKnockbackResistance = 1.1",
        )
        .expect("blood tempest config");
        for (index, armor) in [None, Some(100000.0), Some(3.5), None]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                decoded_amounts(SETS[1], Some(&blood), index),
                [armor, Some(100000.0), Some(1.0), None]
            );
        }

        let lord = toml::from_str::<toml::Value>(
            "dragonlordHelmetArmor = 0
dragonlordChestplateArmor = 100000
dragonlordLeggingsArmor = inf
dragonlordBootsArmor = 'invalid'
dragonlordArmorToughness = -1
dragonlordHelmetKnockbackResistance = -0.1
dragonlordChestplateKnockbackResistance = 1.1
dragonlordLeggingsKnockbackResistance = 0.4
dragonlordBootsKnockbackResistance = 0.0
dragonlordHelmetMaxHealthBonusPercent = -10
dragonlordChestplateMaxHealthBonusPercent = 10001
dragonlordLeggingsMaxHealthBonusPercent = 17.5
dragonlordBootsMaxHealthBonusPercent = nan",
        )
        .expect("dragonlord config");
        for (index, expected) in [
            [None, None, None, None],
            [Some(100000.0), None, Some(1.0), Some(100.0)],
            [Some(8.0), None, Some(0.4), Some(0.175)],
            [Some(5.0), None, None, Some(0.1)],
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(decoded_amounts(SETS[2], Some(&lord), index), expected);
        }
    }

    #[test]
    fn registration_preserves_default_and_invalid_attribute_projection() {
        let unrelated = toml::from_str::<toml::Value>(
            "dragonlordHelmetArmor = false
dragonlordArmorToughness = 'invalid'
dragonlordHelmetKnockbackResistance = nan
bloodTempestKnockbackResistance = -inf",
        )
        .expect("wrong-type or nonfinite config");
        for set in SETS {
            for index in 0..SLOTS.len() {
                let expected = [
                    set.defense[index],
                    set.toughness,
                    set.resistance[index],
                    set.health[index],
                ]
                .map(|amount| (amount != 0.0).then_some(amount));
                assert_eq!(decoded_amounts(*set, None, index), expected);
                assert_eq!(decoded_amounts(*set, Some(&unrelated), index), expected);
            }
        }
    }

    #[test]
    fn registration_canonicalizes_signed_zero_without_changing_damage_setting_policy() {
        let root = toml::from_str::<toml::Value>(
            "bloodTempestBootsArmor = -0.0
dragonlordFireResistancePerPiece = -1
dragonlordBlastResistancePerPiece = 100001",
        )
        .expect("boundary config");
        assert_eq!(
            configured_set(SETS[1], Some(&root)).defense[3].to_bits(),
            0.0_f64.to_bits()
        );
        assert_eq!(
            configured_number(
                Some(&root),
                "dragonlordFireResistancePerPiece",
                25.0,
                100000.0
            ),
            25.0
        );
        assert_eq!(
            configured_number(
                Some(&root),
                "dragonlordBlastResistancePerPiece",
                25.0,
                100000.0
            ),
            25.0
        );
    }
}
