use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::Entity,
    items::{Item, ItemDefaults},
};

struct Tool {
    kind: &'static str,
    path: &'static str,
    name: &'static str,
    damage: f64,
    speed: f64,
    settings_keys: Option<(&'static str, &'static str)>,
    weapon: Option<DragonheartWeapon>,
}

struct DragonheartWeapon {
    durability: i32,
    enchantability: i32,
    repair: &'static str,
    reach: f64,
    rarity: &'static str,
    fire_resistant: bool,
    settings: WeaponAttributeKeys,
}

struct WeaponAttributeKeys {
    section: &'static str,
    damage: &'static str,
    speed: &'static str,
    reach: &'static str,
}

// Defaults from 0.9.88 ToolsArmorConfig.
const TOOLS: &[Tool] = &[
    Tool {
        kind: "sword",
        path: "worldroot_sword",
        name: "Worldroot Sword",
        damage: 7.8,
        speed: 1.6,
        settings_keys: Some(("worldrootSwordAttackDamage", "worldrootSwordAttackSpeed")),
        weapon: None,
    },
    Tool {
        kind: "pickaxe",
        path: "worldroot_pickaxe",
        name: "Worldroot Pickaxe",
        damage: 5.8,
        speed: 1.2,
        settings_keys: Some((
            "worldrootPickaxeAttackDamage",
            "worldrootPickaxeAttackSpeed",
        )),
        weapon: None,
    },
    Tool {
        kind: "axe",
        path: "worldroot_axe",
        name: "Worldroot Axe",
        damage: 9.8,
        speed: 1.0,
        settings_keys: Some(("worldrootAxeAttackDamage", "worldrootAxeAttackSpeed")),
        weapon: None,
    },
    Tool {
        kind: "shovel",
        path: "worldroot_shovel",
        name: "Worldroot Shovel",
        damage: 6.3,
        speed: 1.0,
        settings_keys: Some(("worldrootShovelAttackDamage", "worldrootShovelAttackSpeed")),
        weapon: None,
    },
    Tool {
        kind: "hoe",
        path: "worldroot_hoe",
        name: "Worldroot Hoe",
        damage: 0.8,
        speed: 4.0,
        settings_keys: Some(("worldrootHoeAttackDamage", "worldrootHoeAttackSpeed")),
        weapon: None,
    },
    Tool {
        kind: "sword",
        path: "blood_tempest_katana",
        name: "Blood Tempest Katana",
        damage: 9.0,
        speed: 3.0,
        settings_keys: None,
        weapon: Some(DragonheartWeapon {
            durability: 2600,
            enchantability: 18,
            repair: "#saintsdragons:dragonheart_chunk_repair",
            reach: 5.0,
            rarity: "rare",
            fire_resistant: false,
            settings: WeaponAttributeKeys {
                section: "blood_tempest",
                damage: "bloodTempestKatanaAttackDamage",
                speed: "bloodTempestKatanaAttackSpeed",
                reach: "bloodTempestKatanaEntityReach",
            },
        }),
    },
    Tool {
        kind: "sword",
        path: "dragonlord_sword",
        name: "Dragonlord Sword",
        damage: 13.0,
        speed: 1.4,
        settings_keys: None,
        weapon: Some(DragonheartWeapon {
            durability: 3400,
            enchantability: 20,
            repair: "#saintsdragons:dragonheart_alloy_repair",
            reach: 7.0,
            rarity: "epic",
            fire_resistant: true,
            settings: WeaponAttributeKeys {
                section: "dragonlord",
                damage: "dragonlordSwordAttackDamage",
                speed: "dragonlordSwordAttackSpeed",
                reach: "dragonlordSwordEntityReach",
            },
        }),
    },
];

fn bounded_setting(root: Option<&toml::Value>, key: &str, default: f64, max: f64) -> f64 {
    root.and_then(|root| root.get(key))
        .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
        .filter(|v| (0.0..=max).contains(v))
        .unwrap_or(default)
}

fn tool_attributes_from(tool: &Tool, root: Option<&toml::Value>) -> (f64, f64) {
    match tool.settings_keys {
        Some((damage, speed)) => (
            bounded_setting(root, damage, tool.damage, 100_000.0),
            bounded_setting(root, speed, tool.speed, 100.0),
        ),
        None => (tool.damage, tool.speed),
    }
}

// Both released Dragonheart weapons use their own armor settings group.
// These effective components are fixed during package registration.
fn dragonheart_attributes_from(
    tool: &Tool,
    weapon: &DragonheartWeapon,
    root: Option<&toml::Value>,
) -> (f64, f64, f64) {
    let clamped = |key: &str, default: f64, max: f64| {
        root.and_then(|root| root.get(key))
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, max))
            .unwrap_or(default)
    };
    (
        clamped(weapon.settings.damage, tool.damage, 100_000.0),
        clamped(weapon.settings.speed, tool.speed, 100.0),
        clamped(weapon.settings.reach, weapon.reach, 100.0),
    )
}

pub fn melee_damage(item: &str, target: &str, damage: f32) -> f32 {
    runtime_melee_damage(item, target, damage, Some("saintsdragons:"))
}

fn runtime_melee_damage(item: &str, target: &str, damage: f32, namespace: Option<&str>) -> f32 {
    scoped_melee_damage_with(
        item,
        target,
        damage,
        namespace,
        |item| {
            crate::TAGS
                .get()
                .is_some_and(|tags| tags.contains("item", "saintsdragons:worldroot_tools", item))
        },
        |section, key, default| {
            crate::config::with_armor_settings(section, |root| multiplier_from(root, key, default))
        },
    )
}

struct TaggedWorldroot;

impl moddedmc_api::target_primary_melee::Modifier for TaggedWorldroot {
    fn damage(item: &str, target_kind: &str, damage: f32) -> f32 {
        // The target-owner route sees the effective tag for any registered
        // or vanilla item; the host deduplicates our own item-owner callback.
        runtime_melee_damage(item, target_kind, damage, None)
    }
}

impl moddedmc_api::vanilla_target_melee::Modifier for TaggedWorldroot {
    fn damage(item: &str, target_kind: &str, damage: f32) -> f32 {
        runtime_melee_damage(item, target_kind, damage, Some("minecraft:"))
    }
}

/// Prefer the broader named capability while keeping the earlier vanilla
/// target-owner path usable on hosts that do not provide it.
pub fn register_target_hits(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let kinds = [
        crate::CINDERVANE,
        "saintsdragons:raevyx",
        "saintsdragons:stegonaut",
        "saintsdragons:varasuchus",
        "saintsdragons:ignivorus",
        "saintsdragons:volitans",
        "saintsdragons:nulljaw",
        "saintsdragons:atroxiia",
    ];
    if let Ok(api) = moddedmc_api::target_primary_melee::require() {
        for kind in kinds {
            api.on_hit::<TaggedWorldroot>(registry, kind)?;
        }
    } else if let Ok(api) = moddedmc_api::vanilla_target_melee::require() {
        for kind in kinds {
            api.on_hit::<TaggedWorldroot>(registry, kind)?;
        }
    }
    Ok(())
}

fn multiplier_from(root: Option<&toml::Value>, key: &str, default: f64) -> f64 {
    bounded_setting(root, key, default, 1000.0)
}

// Keep existing tests on the exact Saints-owned path.
#[cfg(test)]
fn melee_damage_with(
    item: &str,
    target: &str,
    damage: f32,
    worldroot_tagged: impl FnOnce(&str) -> bool,
    read_multiplier: impl FnOnce(&str, &str, f64) -> f64,
) -> f32 {
    scoped_melee_damage_with(
        item,
        target,
        damage,
        Some("saintsdragons:"),
        worldroot_tagged,
        read_multiplier,
    )
}

// The earlier routes keep their exclusive namespace; only the new target
// subscription admits foreign items, and non-members still remain unchanged.
fn scoped_melee_damage_with(
    item: &str,
    target: &str,
    damage: f32,
    namespace: Option<&str>,
    worldroot_tagged: impl FnOnce(&str) -> bool,
    read_multiplier: impl FnOnce(&str, &str, f64) -> f64,
) -> f32 {
    if damage <= 0.0 || namespace.is_some_and(|ns| !item.starts_with(ns)) {
        return damage;
    }
    let Some(kind) = target.strip_prefix("saintsdragons:") else {
        return damage;
    };
    let (section, key, default) = match (item, kind) {
        ("saintsdragons:dragonlord_sword", "ignivorus") => {
            ("dragonlord", "dragonlordIgnivorusDamageMultiplier", 5.0)
        }
        ("saintsdragons:blood_tempest_katana", "raevyx") => {
            ("blood_tempest", "bloodTempestRaevyxDamageMultiplier", 3.0)
        }
        (
            tool,
            "cindervane" | "raevyx" | "stegonaut" | "varasuchus" | "ignivorus" | "volitans"
            | "nulljaw" | "atroxiia",
        ) => {
            if !worldroot_tagged(tool) {
                return damage;
            }
            ("worldroot_tools", "worldrootDragonDamageMultiplier", 1.5)
        }
        _ => return damage,
    };
    // DragonWeaponDamage multiplies by its double-valued setting before the
    // final float cast. Rounding the setting to f32 first can change damage.
    (f64::from(damage) * read_multiplier(section, key, default)) as f32
}

pub fn names() -> impl Iterator<Item = (&'static str, &'static str)> {
    TOOLS.iter().map(|tool| (tool.path, tool.name))
}

pub(crate) fn compound<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Compound(HashMap::from_iter(
        fields.map(|(key, value)| (key.to_owned(), value)),
    ))
}

fn modifier(attribute: &str, amount: f64) -> Value {
    compound([
        ("type", Value::String(format!("minecraft:{attribute}"))),
        ("id", Value::String(format!("minecraft:base_{attribute}"))),
        ("amount", Value::Double(amount)),
        ("operation", Value::String("add_value".to_owned())),
        ("slot", Value::String("mainhand".to_owned())),
    ])
}

fn mining_rules(kind: &str) -> Value {
    let rules = if kind == "sword" {
        vec![
            compound([
                ("blocks", Value::String("minecraft:cobweb".to_owned())),
                ("speed", Value::Float(15.0)),
                ("correct_for_drops", Value::Byte(1)),
            ]),
            compound([
                (
                    "blocks",
                    Value::String("#minecraft:sword_efficient".to_owned()),
                ),
                ("speed", Value::Float(1.5)),
            ]),
        ]
    } else {
        vec![
            compound([
                (
                    "blocks",
                    Value::String("#minecraft:incorrect_for_diamond_tool".to_owned()),
                ),
                ("correct_for_drops", Value::Byte(0)),
            ]),
            compound([
                (
                    "blocks",
                    Value::String(format!("#minecraft:mineable/{kind}")),
                ),
                ("speed", Value::Float(8.8)),
                ("correct_for_drops", Value::Byte(1)),
            ]),
        ]
    };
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
    ])
}

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for tool in TOOLS {
        let carrier = format!("minecraft:diamond_{}", tool.kind);
        let model = if cfg!(feature = "original-assets") {
            format!("saintsdragons:item/{}", tool.path)
        } else {
            format!("minecraft:item/diamond_{}", tool.kind)
        };
        let durability = tool
            .weapon
            .as_ref()
            .map_or(1950, |weapon| weapon.durability);
        let enchantability = tool
            .weapon
            .as_ref()
            .map_or(14, |weapon| weapon.enchantability);
        let repair = tool
            .weapon
            .as_ref()
            .map_or("#saintsdragons:worldroot_repair", |weapon| weapon.repair);
        // Item components are registered once at startup, unlike the live melee multiplier.
        let (damage, speed, reach) = if let Some(weapon) = &tool.weapon {
            crate::config::with_armor_settings(weapon.settings.section, |root| {
                let (damage, speed, reach) = dragonheart_attributes_from(tool, weapon, root);
                (damage, speed, Some(reach))
            })
        } else {
            crate::config::with_armor_settings("worldroot_tools", |root| {
                let (damage, speed) = tool_attributes_from(tool, root);
                (damage, speed, None)
            })
        };
        let mut attributes = vec![
            modifier("attack_damage", damage - 1.0),
            modifier("attack_speed", speed - 4.0),
        ];
        let mut components = HashMap::from([
            ("minecraft:max_damage".to_owned(), Value::Int(durability)),
            (
                "minecraft:enchantable".to_owned(),
                compound([("value", Value::Int(enchantability))]),
            ),
            (
                "minecraft:repairable".to_owned(),
                compound([("items", Value::String(repair.to_owned()))]),
            ),
            ("minecraft:tool".to_owned(), mining_rules(tool.kind)),
        ]);
        if let (Some(weapon), Some(reach)) = (&tool.weapon, reach) {
            attributes.push(modifier("entity_interaction_range", reach - 3.0));
            let lore: &[&str] = if tool.path == "blood_tempest_katana" {
                &[
                    "",
                    "Raevyxian Wrath",
                    "On hit, chain lightning to up to 5 additional targets.",
                    "",
                    "Heaven's Divide",
                    "Press R to dash through enemies while chaining lightning.",
                ]
            } else {
                &[
                    "",
                    "Worldscar",
                    "Press R to conjure 3 forward-facing magma pillars.",
                ]
            };
            components.insert(
                "minecraft:lore".into(),
                Value::List(
                    lore.iter()
                        .map(|line| Value::String((*line).into()))
                        .collect(),
                ),
            );
            components.insert(
                "minecraft:rarity".into(),
                Value::String(weapon.rarity.into()),
            );
            if weapon.fire_resistant {
                components.insert(
                    "minecraft:damage_resistant".into(),
                    compound([("types", Value::String("#minecraft:is_fire".into()))]),
                );
            }
        }
        components.insert(
            "minecraft:attribute_modifiers".into(),
            Value::List(attributes),
        );
        let nbt = fastnbt::to_bytes(&compound([
            ("id", Value::String(carrier.clone())),
            ("components", Value::Compound(components)),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            registry,
            &Item {
                id: &format!("saintsdragons:{}", tool.path),
                display_name: tool.name,
                carrier: &carrier,
                model: &model,
            },
            &nbt,
        )?;
    }
    Ok(())
}

pub const DRAGONLORD_SWORD: &str = "saintsdragons:dragonlord_sword";
pub const BLOOD_TEMPEST_KATANA: &str = "saintsdragons:blood_tempest_katana";
/// `DragonheartSwordItem.DRAGONLORD_FIRE_ASPECT_SECONDS`.
const FIRE_TICKS: u32 = 8 * 20;

/// Both weapons share the successful-hit hook. Rejected damage must not ignite
/// a target or trigger the katana's chain.
pub fn successful_weapon_hit(
    world: World<'_>,
    item: &str,
    attacker: Entity<'_>,
    target: Entity<'_>,
    amount: f32,
) {
    dispatch_successful_hit(
        item,
        |ticks| {
            if let Some(mobs) = crate::MOBS.get() {
                mobs.set_on_fire(target, ticks);
            }
        },
        || crate::player_moves::successful_katana_hit(world, item, attacker, target, amount),
    );
}

fn dispatch_successful_hit(item: &str, fire: impl FnOnce(u32), chain: impl FnOnce()) {
    match item {
        DRAGONLORD_SWORD => fire(FIRE_TICKS),
        BLOOD_TEMPEST_KATANA => chain(),
        _ => {}
    }
}

#[cfg(test)]
mod tool_settings_tests {
    use super::*;

    #[test]
    fn reads_the_five_exact_tool_keys_and_preserves_unrelated_weapons() {
        let settings: toml::Value = toml::from_str(
            r#"
            worldrootSwordAttackDamage = 22.5
            worldrootSwordAttackSpeed = 2.75
            worldrootPickaxeAttackDamage = 11
            worldrootPickaxeAttackSpeed = 1.25
            worldrootAxeAttackDamage = 12
            worldrootAxeAttackSpeed = 1.5
            worldrootShovelAttackDamage = 13
            worldrootShovelAttackSpeed = 1.75
            worldrootHoeAttackDamage = 14
            worldrootHoeAttackSpeed = 2
            bloodTempestKatanaAttackDamage = 100000
            dragonlordSwordAttackSpeed = 100
        "#,
        )
        .unwrap();
        let observed = TOOLS
            .iter()
            .map(|tool| (tool.path, tool_attributes_from(tool, Some(&settings))))
            .collect::<Vec<_>>();
        assert_eq!(
            observed,
            [
                ("worldroot_sword", (22.5, 2.75)),
                ("worldroot_pickaxe", (11.0, 1.25)),
                ("worldroot_axe", (12.0, 1.5)),
                ("worldroot_shovel", (13.0, 1.75)),
                ("worldroot_hoe", (14.0, 2.0)),
                ("blood_tempest_katana", (9.0, 3.0)),
                ("dragonlord_sword", (13.0, 1.4)),
            ]
        );
        for tool in TOOLS {
            assert_eq!(tool_attributes_from(tool, None), (tool.damage, tool.speed));
        }
    }

    #[test]
    fn valid_endpoints_and_invalid_values_do_not_leak_across_attributes() {
        let settings: toml::Value = toml::from_str(
            r#"
            worldrootSwordAttackDamage = 100000
            worldrootSwordAttackSpeed = 100
            worldrootPickaxeAttackDamage = 0
            worldrootPickaxeAttackSpeed = 0.0
            worldrootAxeAttackDamage = 100000.01
            worldrootAxeAttackSpeed = inf
            worldrootShovelAttackDamage = true
            worldrootShovelAttackSpeed = 100.01
            worldrootHoeAttackDamage = "123"
            worldrootHoeAttackSpeed = -0.01
        "#,
        )
        .unwrap();
        for (tool, expected) in TOOLS.iter().zip([
            (100000.0, 100.0),
            (0.0, 0.0),
            (9.8, 1.0),
            (6.3, 1.0),
            (0.8, 4.0),
        ]) {
            assert_eq!(tool_attributes_from(tool, Some(&settings)), expected);
        }
    }
}

#[cfg(test)]
mod melee_config_tests {
    use super::*;

    #[test]
    fn configured_melee_bonuses_use_their_own_section_and_matching_target() {
        let settings: toml::Value = toml::from_str(
            r#"
            [dragonlord]
            dragonlordIgnivorusDamageMultiplier = 0.0
            [blood_tempest]
            bloodTempestRaevyxDamageMultiplier = 1000
            [worldroot_tools]
            worldrootDragonDamageMultiplier = 2.25
        "#,
        )
        .unwrap();
        let melee = |item, target, damage| {
            melee_damage_with(
                item,
                target,
                damage,
                |item| item == "saintsdragons:worldroot_axe",
                |section, key, default| multiplier_from(settings.get(section), key, default),
            )
        };
        assert_eq!(
            melee(
                "saintsdragons:dragonlord_sword",
                "saintsdragons:ignivorus",
                8.0
            ),
            0.0
        );
        assert_eq!(
            melee(
                "saintsdragons:blood_tempest_katana",
                "saintsdragons:raevyx",
                8.0
            ),
            8000.0
        );
        assert_eq!(
            melee("saintsdragons:worldroot_axe", "saintsdragons:atroxiia", 8.0),
            18.0
        );
        assert_eq!(
            melee("saintsdragons:dragonlord_sword", "minecraft:ravager", 8.0),
            8.0
        );
        assert_eq!(
            melee(
                "saintsdragons:dragonlord_sword",
                "saintsdragons:raevyx",
                8.0
            ),
            8.0
        );
        assert_eq!(
            melee(
                "saintsdragons:dragonlord_sword",
                "saintsdragons:ignivorus",
                -1.0
            ),
            -1.0
        );
    }

    #[test]
    fn owned_worldroot_tools_respect_the_tag_and_other_mods_stay_isolated() {
        let multiplier = |section: &str, key: &str, default: f64| {
            assert_eq!(section, "worldroot_tools");
            assert_eq!(key, "worldrootDragonDamageMultiplier");
            assert_eq!(default, 1.5);
            0.0
        };
        let member = |item: &str| item == "saintsdragons:worldroot_pickaxe";
        let target = "saintsdragons:ignivorus";
        assert_eq!(
            melee_damage_with(
                "saintsdragons:worldroot_pickaxe",
                target,
                8.0,
                member,
                multiplier
            ),
            0.0
        );
        assert_eq!(
            melee_damage_with(
                "saintsdragons:worldroot_sword",
                target,
                8.0,
                member,
                |_, _, _| panic!("excluded tool reached multiplier")
            ),
            8.0
        );
        assert_eq!(
            melee_damage_with(
                "othermod:diamond_sword",
                target,
                8.0,
                |_| panic!("unrelated mod reached tag lookup"),
                |_, _, _| panic!("unowned tool reached multiplier")
            ),
            8.0
        );
        assert_eq!(
            melee_damage_with(
                "saintsdragons:dragonlord_sword",
                target,
                8.0,
                |_| panic!("exact weapon reached tag lookup"),
                |_, _, default| default
            ),
            40.0
        );
    }

    #[test]
    fn pack_added_owned_items_use_the_worldroot_rule_after_exact_weapon_matches() {
        let hit = |item, target| {
            melee_damage_with(
                item,
                target,
                6.0,
                |_| true,
                |section, _, _| match section {
                    "worldroot_tools" => 2.0,
                    "dragonlord" => 3.0,
                    "blood_tempest" => 4.0,
                    _ => unreachable!(),
                },
            )
        };
        assert_eq!(
            hit("saintsdragons:raevyx_scale", "saintsdragons:ignivorus"),
            12.0
        );
        assert_eq!(hit(DRAGONLORD_SWORD, "saintsdragons:raevyx"), 12.0);
        assert_eq!(hit(DRAGONLORD_SWORD, "saintsdragons:ignivorus"), 18.0);
        assert_eq!(hit(BLOOD_TEMPEST_KATANA, "saintsdragons:raevyx"), 24.0);
        assert_eq!(hit("saintsdragons:raevyx_scale", "minecraft:ravager"), 6.0);
    }

    #[test]
    fn fractional_setting_rounds_once_like_the_released_damage_calculation() {
        // 6.0f * (float) 1.001 would instead produce 0x40c03128.
        let adjusted = melee_damage_with(
            "saintsdragons:worldroot_sword",
            "saintsdragons:ignivorus",
            6.0,
            |_| true,
            |_, _, _| 1.001,
        );
        assert_eq!(adjusted.to_bits(), 0x40c0_3127);
    }

    #[test]
    fn vanilla_target_path_has_its_own_namespace_and_uses_only_the_active_tag() {
        let hit = |item, target, tagged: bool| {
            scoped_melee_damage_with(
                item,
                target,
                6.0,
                Some("minecraft:"),
                |_| tagged,
                |_, _, _| 2.0,
            )
        };
        assert_eq!(
            hit("minecraft:iron_sword", "saintsdragons:ignivorus", true),
            12.0
        );
        assert_eq!(
            hit("minecraft:iron_sword", "saintsdragons:ignivorus", false),
            6.0
        );
        assert_eq!(hit("minecraft:iron_sword", "minecraft:ravager", true), 6.0);
        assert_eq!(
            hit("othermod:iron_sword", "saintsdragons:ignivorus", true),
            6.0
        );
        assert_eq!(hit(DRAGONLORD_SWORD, "saintsdragons:ignivorus", true), 6.0);
        assert_eq!(
            melee_damage_with(
                "minecraft:iron_sword",
                "saintsdragons:ignivorus",
                6.0,
                |_| true,
                |_, _, _| 2.0
            ),
            6.0
        );
    }

    #[test]
    fn broad_target_path_applies_foreign_membership_without_expanding_targets() {
        let hit = |item, target, tagged| {
            scoped_melee_damage_with(item, target, 6.0, None, |_| tagged, |_, _, _| 2.0)
        };
        assert_eq!(
            hit("othermod:marked", "saintsdragons:ignivorus", true),
            12.0
        );
        assert_eq!(
            hit("othermod:marked", "saintsdragons:ignivorus", false),
            6.0
        );
        assert_eq!(hit("othermod:marked", "minecraft:ravager", true), 6.0);
        assert_eq!(hit("othermod:marked", "saintsdragons:ivy", true), 6.0);
        assert_eq!(
            hit("minecraft:iron_sword", "saintsdragons:ignivorus", true),
            12.0
        );
    }

    #[test]
    fn malformed_and_missing_melee_multipliers_keep_existing_defaults() {
        for value in ["-0.1", "1000.1", "nan", "inf", "\"2.0\"", "true"] {
            let settings: toml::Value = toml::from_str(&format!("value = {value}")).unwrap();
            assert_eq!(multiplier_from(Some(&settings), "value", 5.0), 5.0);
        }
        assert_eq!(multiplier_from(None, "value", 3.0), 3.0);
        assert_eq!(multiplier_from(None, "value", 1.5), 1.5);
    }
}

#[cfg(test)]
mod dragonheart_weapon_settings_tests {
    use super::*;

    #[test]
    fn weapons_read_only_their_release_section_and_clamp_finite_values()
    -> Result<(), Box<dyn std::error::Error>> {
        let root: toml::Value = toml::from_str(
            r#"
            [blood_tempest]
            bloodTempestKatanaAttackDamage = 6.5
            bloodTempestKatanaAttackSpeed = 2
            bloodTempestKatanaEntityReach = 2.5
            dragonlordSwordAttackDamage = 999
            [dragonlord]
            dragonlordSwordAttackDamage = 11.25
            dragonlordSwordAttackSpeed = 2.25
            dragonlordSwordEntityReach = 10.5
            bloodTempestKatanaAttackDamage = 999
        "#,
        )?;
        let mut checked = 0;
        for tool in TOOLS {
            let Some(weapon) = &tool.weapon else {
                continue;
            };
            let expected = match tool.path {
                "blood_tempest_katana" => (6.5, 2.0, 2.5),
                "dragonlord_sword" => (11.25, 2.25, 10.5),
                _ => return Err("unexpected Dragonheart weapon".into()),
            };
            assert_eq!(
                dragonheart_attributes_from(tool, weapon, root.get(weapon.settings.section)),
                expected
            );
            assert_eq!(
                dragonheart_attributes_from(tool, weapon, None),
                (tool.damage, tool.speed, weapon.reach)
            );
            checked += 1;
        }
        assert_eq!(checked, 2);
        let sword = TOOLS
            .iter()
            .find(|tool| tool.path == "dragonlord_sword")
            .ok_or("missing sword")?;
        let weapon = sword.weapon.as_ref().ok_or("missing weapon")?;
        let invalid: toml::Value = toml::from_str(
            "dragonlordSwordAttackDamage = -2\ndragonlordSwordAttackSpeed = 101.0\ndragonlordSwordEntityReach = nan",
        )?;
        assert_eq!(
            dragonheart_attributes_from(sword, weapon, Some(&invalid)),
            (0.0, 100.0, 7.0)
        );
        Ok(())
    }
}
