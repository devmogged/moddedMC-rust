//! Vanilla-class Enderitium equipment from ModItems and ModToolTiers 2.2.4.
//! These five tools use vanilla item classes in the exact release JAR.
//! The host preserves their carrier block-transformer components.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::{ContentEvent, World},
    items::{Item, ItemDefaults},
};
use std::collections::HashMap;

const DURABILITY: i32 = 2450;
const ENCHANTABILITY: i32 = 15;
const MINING_SPEED: f32 = 9.0;
const TIER_DAMAGE: f64 = 3.5;
// Item IDs are not allocated until registration is committed. Resolve the
// single repair ingredient through a datapack tag once the registry is live.
const INGOT: &str = "#legendary_monsters:enderitium_repair";
const VOID_REPAIR: &str = "#legendary_monsters:void_sword_repair";

/// AnnihilatorArmorItem.inventoryTick: only a worn pair removes effects,
/// with weakness taking priority over slowness if both are present.
pub(crate) fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    let (Some(entities), Some(effects)) = (super::ENTITIES.get(), super::EFFECTS.get()) else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            if player.player_inventory_item(36).as_deref()
                != Some("legendary_monsters:annihilator_boots")
            {
                return;
            }
            if effects.has_effect(player, "minecraft:weakness") == Some(true) {
                player.remove_effect("minecraft:weakness");
            } else if effects.has_effect(player, "minecraft:slowness") == Some(true) {
                player.remove_effect("minecraft:slowness");
            }
        });
    }
}

fn compound(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}
fn string(s: &str) -> Value {
    Value::String(s.to_owned())
}
fn modifier(attribute: &str, amount: f64) -> Value {
    modifier_with_id(attribute, attribute, amount)
}
fn modifier_with_id(attribute: &str, id: &str, amount: f64) -> Value {
    compound([
        ("type", string(&format!("minecraft:{attribute}"))),
        ("id", string(&format!("minecraft:base_{id}"))),
        ("amount", Value::Double(amount)),
        ("operation", string("add_value")),
        ("slot", string("mainhand")),
    ])
}

#[derive(Debug, PartialEq)]
struct WeaponMultipliers {
    damage_multiplier: f64,
    speed_multiplier: f64,
}

impl Default for WeaponMultipliers {
    fn default() -> Self {
        Self {
            damage_multiplier: 1.0,
            speed_multiplier: 1.0,
        }
    }
}

impl WeaponMultipliers {
    fn parse(input: &str) -> Option<Self> {
        let mut config = Self::default();
        let mut seen = [false; 2];
        for line in input.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once('=')?;
            let (index, slot) = match key.trim() {
                "damage_multiplier" => (0, &mut config.damage_multiplier),
                "speed_multiplier" => (1, &mut config.speed_multiplier),
                _ => return None,
            };
            let value: f64 = value.trim().parse().ok()?;
            if seen[index] || !(0.0..=1000.0).contains(&value) {
                return None;
            }
            seen[index] = true;
            *slot = value;
        }
        Some(config)
    }

    fn load(file: &str) -> Result<Self, RegistrationError> {
        match std::fs::read_to_string(moddedmc_api::data_dir().join(file)) {
            Ok(value) => Self::parse(&value).ok_or(RegistrationError::InvalidDefinition),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err(RegistrationError::InvalidDefinition),
        }
    }
}

fn knight_sword_components(config: &WeaponMultipliers) -> Value {
    // The released override adds BOTH modifiers to ATTACK_DAMAGE, with
    // separate vanilla modifier IDs. Do not silently fix the source typo.
    compound([
        ("minecraft:max_damage", Value::Int(250)),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![
                modifier("attack_damage", 5.0 * config.damage_multiplier),
                modifier_with_id(
                    "attack_damage",
                    "attack_speed",
                    -2.3 * config.speed_multiplier,
                ),
            ]),
        ),
    ])
}

fn somber_key_components(config: &WeaponMultipliers) -> Value {
    // Released bytecode uses GOLDEN_HALBERD, not the vanilla GOLD tier in
    // the older public source. Both mainhand modifiers target attack damage.
    let Value::Compound(mut components) = tool_components("sword", 0.0, 0.0) else {
        unreachable!("sword component builder always produces a compound");
    };
    components.insert("minecraft:max_damage".into(), Value::Int(350));
    components.insert("minecraft:rarity".into(), string("epic"));
    components.insert(
        "minecraft:repairable".into(),
        compound([("items", string("minecraft:gold_block"))]),
    );
    components.insert(
        "minecraft:attribute_modifiers".into(),
        Value::List(vec![
            modifier("attack_damage", 6.5 * config.damage_multiplier),
            modifier_with_id(
                "attack_damage",
                "attack_speed",
                -2.5 * config.speed_multiplier,
            ),
        ]),
    );
    Value::Compound(components)
}

fn anchor_handle_components(config: &WeaponMultipliers) -> Value {
    // The released SwordItem uses the iron tier and two mainhand attack
    // damage modifiers. Preserve the carrier's iron sword tool defaults.
    compound([(
        "minecraft:attribute_modifiers",
        Value::List(vec![
            modifier("attack_damage", 5.0 * config.damage_multiplier),
            modifier_with_id(
                "attack_damage",
                "attack_speed",
                -3.0 * config.speed_multiplier,
            ),
        ]),
    )])
}
fn tool_components(kind: &str, damage: f64, speed: f64) -> Value {
    let rules = if kind == "sword" {
        vec![
            compound([
                ("blocks", string("minecraft:cobweb")),
                ("speed", Value::Float(15.0)),
                ("correct_for_drops", Value::Byte(1)),
            ]),
            compound([
                ("blocks", string("#minecraft:sword_efficient")),
                ("speed", Value::Float(1.5)),
            ]),
        ]
    } else {
        // The source tier's needs_dinosaur_bone_tool tag is absent in the release.
        // Its incorrect-block set is therefore empty.
        vec![compound([
            ("blocks", string(&format!("#minecraft:mineable/{kind}"))),
            ("speed", Value::Float(MINING_SPEED)),
            ("correct_for_drops", Value::Byte(1)),
        ])]
    };
    compound([
        ("minecraft:max_damage", Value::Int(DURABILITY)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(ENCHANTABILITY))]),
        ),
        ("minecraft:repairable", compound([("items", string(INGOT))])),
        (
            "minecraft:tool",
            compound([
                ("rules", Value::List(rules)),
                (
                    "damage_per_block",
                    Value::Int(if kind == "sword" { 2 } else { 1 }),
                ),
                (
                    "can_destroy_blocks_in_creative",
                    Value::Byte(i8::from(kind != "sword")),
                ),
            ]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![
                modifier("attack_damage", TIER_DAMAGE + damage),
                modifier("attack_speed", speed),
            ]),
        ),
    ])
}

fn annihilator_armor_components(slot: &str, defense: f64) -> Value {
    // The release's setDamage override always writes zero.
    let attributes = [
        ("armor", defense),
        ("armor_toughness", 4.0),
        ("knockback_resistance", 0.2),
    ]
    .into_iter()
    .map(|(attribute, amount)| {
        compound([
            ("type", string(&format!("minecraft:{attribute}"))),
            (
                "id",
                string(&format!(
                    "legendary_monsters:annihilator/{slot}/{attribute}"
                )),
            ),
            ("amount", Value::Double(amount)),
            ("operation", string("add_value")),
            ("slot", string(slot)),
        ])
    })
    .collect();
    compound([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:rarity", string("epic")),
        ("minecraft:unbreakable", compound([])),
        (
            "minecraft:damage_resistant",
            compound([("types", string("#minecraft:is_fire"))]),
        ),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(35))]),
        ),
        ("minecraft:repairable", compound([("items", string(INGOT))])),
        ("minecraft:attribute_modifiers", Value::List(attributes)),
        (
            "minecraft:equippable",
            compound([
                ("slot", string(slot)),
                (
                    "equip_sound",
                    string("minecraft:item.armor.equip_netherite"),
                ),
                // shortcut: original custom wearable geometry needs client asset support.
                ("asset_id", string("minecraft:netherite")),
            ]),
        ),
    ])
}

/// VoidSwordItem itself only extends SwordItem. Its source VOID tier has
/// durability 1100, +2 base tier damage, enchantability 25 and repairs with
/// Dinosaur Bone. The original `needs_dinosaur_bone_tool` block tag is absent,
/// so there is no effective incorrect-block restriction to stage here.
pub(crate) fn void_sword_components() -> Value {
    let Value::Compound(mut components) = tool_components("sword", 3.0, -2.4) else {
        unreachable!("sword component builder always produces a compound");
    };
    components.insert("minecraft:rarity".into(), string("epic"));
    components.insert("minecraft:max_damage".into(), Value::Int(1100));
    components.insert(
        "minecraft:enchantable".into(),
        compound([("value", Value::Int(25))]),
    );
    components.insert(
        "minecraft:repairable".into(),
        compound([("items", string(VOID_REPAIR))]),
    );
    components.insert(
        "minecraft:attribute_modifiers".into(),
        Value::List(vec![
            modifier("attack_damage", 5.0),
            modifier("attack_speed", -2.4),
        ]),
    );
    Value::Compound(components)
}

fn register_item(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
    path: &str,
    name: &str,
    carrier: &str,
    components: Value,
) -> Result<(), RegistrationError> {
    let bytes = fastnbt::to_bytes(&HashMap::from([
        ("id", string(carrier)),
        ("components", components),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id: &format!("legendary_monsters:{path}"),
            display_name: name,
            carrier,
            model: &format!("legendary_monsters:item/{path}"),
        },
        &bytes,
    )
}

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let knight_config = WeaponMultipliers::load("knights_sword.txt")?;
    let somber_config = WeaponMultipliers::load("somber_key.txt")?;
    let anchor_config = WeaponMultipliers::load("anchor_handle.txt")?;
    register_item(
        defaults,
        registry,
        "knights_sword",
        "Knight's Sword",
        "minecraft:iron_sword",
        knight_sword_components(&knight_config),
    )?;
    register_item(
        defaults,
        registry,
        "somber_key",
        "Somber Key",
        "minecraft:golden_sword",
        somber_key_components(&somber_config),
    )?;
    register_item(
        defaults,
        registry,
        "anchor_handle",
        "Anchor Handle",
        "minecraft:iron_sword",
        anchor_handle_components(&anchor_config),
    )?;
    register_item(
        defaults,
        registry,
        "void_sword",
        "Void Sword",
        "minecraft:diamond_sword",
        void_sword_components(),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_sword",
        "Enderitium Sword",
        "minecraft:diamond_sword",
        tool_components("sword", 3.0, -2.4),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_pickaxe",
        "Enderitium Pickaxe",
        "minecraft:diamond_pickaxe",
        tool_components("pickaxe", 1.0, -2.8),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_axe",
        "Enderitium Axe",
        "minecraft:diamond_axe",
        tool_components("axe", 5.0, -3.0),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_shovel",
        "Enderitium Shovel",
        "minecraft:diamond_shovel",
        tool_components("shovel", 1.5, -3.0),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_hoe",
        "Enderitium Hoe",
        "minecraft:diamond_hoe",
        tool_components("hoe", -3.0, 0.0),
    )?;
    register_item(
        defaults,
        registry,
        "annihilator_helmet",
        "Annihilator's Helmet",
        "minecraft:netherite_helmet",
        annihilator_armor_components("head", 6.0),
    )?;
    register_item(
        defaults,
        registry,
        "annihilator_chestplate",
        "Annihilator's Chestplate",
        "minecraft:netherite_chestplate",
        annihilator_armor_components("chest", 12.0),
    )?;
    register_item(
        defaults,
        registry,
        "annihilator_leggings",
        "Annihilator's Leggings",
        "minecraft:netherite_leggings",
        annihilator_armor_components("legs", 8.0),
    )?;
    register_item(
        defaults,
        registry,
        "annihilator_boots",
        "Annihilator's Boots",
        "minecraft:netherite_boots",
        annihilator_armor_components("feet", 5.0),
    )?;
    register_item(
        defaults,
        registry,
        "annihilator_upgrade_smithing_template",
        "Smithing Template",
        "minecraft:netherite_upgrade_smithing_template",
        annihilator_template_components(),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_upgrade_smithing_template",
        "Smithing Template",
        "minecraft:netherite_upgrade_smithing_template",
        compound([
            ("minecraft:rarity", string("uncommon")),
            (
                "minecraft:lore",
                Value::List(
                    [
                        "Enderitium Upgrade",
                        " ",
                        "Applies to:",
                        " Diamond Equipment",
                        "Ingredients:",
                        " Enderitium Ingot",
                    ]
                    .into_iter()
                    .map(string)
                    .collect(),
                ),
            ),
        ]),
    )
}

fn annihilator_template_components() -> Value {
    compound([
        ("minecraft:max_stack_size", Value::Int(64)),
        ("minecraft:rarity", string("uncommon")),
        (
            "minecraft:lore",
            Value::List(
                [
                    "Annihilator's Upgrade",
                    " ",
                    "Applies to:",
                    " Netherite Equipment",
                    "Ingredients:",
                    " Portal Shard",
                ]
                .into_iter()
                .map(string)
                .collect(),
            ),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn annihilator_armor_uses_released_slot_defenses_and_never_wears() {
        let mut ids = std::collections::HashSet::new();
        for (slot, defense) in [("head", 6.0), ("chest", 12.0), ("legs", 8.0), ("feet", 5.0)] {
            let Value::Compound(components) = annihilator_armor_components(slot, defense) else {
                panic!("armor components");
            };
            assert_eq!(components["minecraft:unbreakable"], compound([]));
            assert_eq!(components["minecraft:rarity"], string("epic"));
            assert_eq!(
                components["minecraft:enchantable"],
                compound([("value", Value::Int(35))])
            );
            let Value::List(modifiers) = &components["minecraft:attribute_modifiers"] else {
                panic!("armor modifiers");
            };
            assert_eq!(modifiers.len(), 3);
            for (modifier, amount) in modifiers.iter().zip([defense, 4.0, 0.2]) {
                let Value::Compound(fields) = modifier else {
                    panic!("modifier");
                };
                assert_eq!(fields["slot"], string(slot));
                assert_eq!(fields["amount"], Value::Double(amount));
                let Value::String(id) = &fields["id"] else {
                    panic!("id");
                };
                assert!(ids.insert(id.clone()));
            }
        }
    }
    #[test]
    fn annihilator_template_uses_release_stack_and_lore() {
        let Value::Compound(components) = annihilator_template_components() else {
            panic!("components")
        };
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(64));
        assert_eq!(components["minecraft:rarity"], string("uncommon"));
        let Value::List(lore) = &components["minecraft:lore"] else {
            panic!("lore")
        };
        assert_eq!(lore.len(), 6);
        assert_eq!(lore[0], string("Annihilator's Upgrade"));
        assert_eq!(lore[3], string(" Netherite Equipment"));
        assert_eq!(lore[5], string(" Portal Shard"));
    }
    #[test]
    fn knight_sword_preserves_release_modifier_targets_and_config_bounds() {
        let config = WeaponMultipliers::parse("damage_multiplier=2\nspeed_multiplier=0.5").unwrap();
        assert_eq!(
            knight_sword_components(&config),
            compound([
                ("minecraft:max_damage", Value::Int(250)),
                (
                    "minecraft:attribute_modifiers",
                    Value::List(vec![
                        modifier("attack_damage", 10.0),
                        modifier_with_id("attack_damage", "attack_speed", -1.15)
                    ])
                ),
            ])
        );
        assert_eq!(
            WeaponMultipliers::parse(""),
            Some(WeaponMultipliers::default())
        );
        for invalid in [
            "speed_multiplier=NaN",
            "damage_multiplier=-1",
            "damage_multiplier=1001",
            "speed_multiplier=inf",
            "damage_multiplier=1\ndamage_multiplier=2",
            "unknown=1",
        ] {
            assert!(WeaponMultipliers::parse(invalid).is_none(), "{invalid}");
        }
    }
    #[test]
    fn somber_key_preserves_release_tier_repair_and_modifier_targets() {
        let config = WeaponMultipliers::parse("damage_multiplier=2\nspeed_multiplier=0.5").unwrap();
        let Value::Compound(components) = somber_key_components(&config) else {
            panic!("components");
        };
        assert_eq!(components["minecraft:max_damage"], Value::Int(350));
        assert_eq!(components["minecraft:rarity"], string("epic"));
        assert_eq!(
            components["minecraft:enchantable"],
            compound([("value", Value::Int(15))])
        );
        assert_eq!(
            components["minecraft:repairable"],
            compound([("items", string("minecraft:gold_block"))])
        );
        assert_eq!(
            components["minecraft:attribute_modifiers"],
            Value::List(vec![
                modifier("attack_damage", 13.0),
                modifier_with_id("attack_damage", "attack_speed", -1.25),
            ])
        );
    }
    #[test]
    fn anchor_handle_preserves_both_released_damage_modifiers() {
        let config = WeaponMultipliers::parse("damage_multiplier=2\nspeed_multiplier=0.5").unwrap();
        assert_eq!(
            anchor_handle_components(&config),
            compound([(
                "minecraft:attribute_modifiers",
                Value::List(vec![
                    modifier("attack_damage", 10.0),
                    modifier_with_id("attack_damage", "attack_speed", -1.5)
                ])
            )])
        );
    }
    #[test]
    fn tier_and_tool_properties_are_encoded() {
        let Value::Compound(sword) = tool_components("sword", 3.0, -2.4) else {
            panic!("components")
        };
        let Value::Compound(pick) = tool_components("pickaxe", 1.0, -2.8) else {
            panic!("components")
        };
        assert_eq!(sword["minecraft:max_damage"], Value::Int(2450));
        assert_eq!(
            pick["minecraft:repairable"],
            compound([("items", string(INGOT))])
        );
        let Value::List(attrs) = &sword["minecraft:attribute_modifiers"] else {
            panic!("attributes")
        };
        assert_eq!(attrs[0], modifier("attack_damage", 6.5));
        let Value::Compound(tool) = &pick["minecraft:tool"] else {
            panic!("tool")
        };
        let Value::List(rules) = &tool["rules"] else {
            panic!("rules")
        };
        assert_eq!(
            rules[0],
            compound([
                ("blocks", string("#minecraft:mineable/pickaxe")),
                ("speed", Value::Float(9.0)),
                ("correct_for_drops", Value::Byte(1))
            ])
        );
    }

    #[test]
    fn void_sword_follows_plain_java_sword_and_void_tier() {
        let Value::Compound(components) = void_sword_components() else {
            panic!("sword components")
        };
        assert_eq!(components["minecraft:rarity"], string("epic"));
        assert_eq!(components["minecraft:max_damage"], Value::Int(1100));
        assert_eq!(
            components["minecraft:enchantable"],
            compound([("value", Value::Int(25))])
        );
        assert_eq!(
            components["minecraft:repairable"],
            compound([("items", string(VOID_REPAIR))])
        );
        assert_eq!(
            components["minecraft:attribute_modifiers"],
            Value::List(vec![
                modifier("attack_damage", 5.0),
                modifier("attack_speed", -2.4)
            ])
        );
        let Value::Compound(tool) = &components["minecraft:tool"] else {
            panic!("tool")
        };
        let Value::List(rules) = &tool["rules"] else {
            panic!("tool rules")
        };
        assert_eq!(rules.len(), 2);
    }

    #[test]
    fn remaining_tools_keep_their_own_mining_tags_and_attack_attributes() {
        for (kind, damage, speed, expected_damage) in [
            ("axe", 5.0, -3.0, 8.5),
            ("shovel", 1.5, -3.0, 5.0),
            ("hoe", -3.0, 0.0, 0.5),
        ] {
            let Value::Compound(components) = tool_components(kind, damage, speed) else {
                panic!("components")
            };
            let Value::List(attrs) = &components["minecraft:attribute_modifiers"] else {
                panic!("attributes")
            };
            assert_eq!(attrs[0], modifier("attack_damage", expected_damage));
            assert_eq!(attrs[1], modifier("attack_speed", speed));
            let Value::Compound(tool) = &components["minecraft:tool"] else {
                panic!("tool")
            };
            let Value::List(rules) = &tool["rules"] else {
                panic!("rules")
            };
            assert_eq!(
                rules[0],
                compound([
                    ("blocks", string(&format!("#minecraft:mineable/{kind}"))),
                    ("speed", Value::Float(9.0)),
                    ("correct_for_drops", Value::Byte(1))
                ])
            );
        }
    }
}
