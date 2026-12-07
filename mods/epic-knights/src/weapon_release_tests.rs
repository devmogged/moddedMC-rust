//! Release defaults from WeaponsConfig, ModItemTier, ItemsSupply and ModItems.
use super::*;

#[test]
fn all_release_melee_variants_have_expected_components_and_properties() {
    let materials = [
        (
            "wood",
            0.0f32,
            0.0f32,
            59,
            15,
            "#minecraft:wooden_tool_materials",
        ),
        (
            "stone",
            1.0f32,
            1.0f32,
            131,
            5,
            "#minecraft:stone_tool_materials",
        ),
        (
            "iron",
            2.0f32,
            2.0f32,
            250,
            14,
            "#minecraft:iron_tool_materials",
        ),
        (
            "diamond",
            3.0f32,
            3.0f32,
            1561,
            10,
            "#minecraft:diamond_tool_materials",
        ),
        (
            "gold",
            4.0f32,
            0.0f32,
            32,
            22,
            "#minecraft:gold_tool_materials",
        ),
        (
            "netherite",
            5.0f32,
            4.0f32,
            2031,
            15,
            "#minecraft:netherite_tool_materials",
        ),
        ("copper", 1.0f32, 0.0f32, 150, 10, "#c:ingots/copper"),
        ("silver", 2.0f32, 1.0f32, 230, 18, "#c:ingots/gold"),
        ("steel", 2.0f32, 2.5f32, 400, 14, "#c:ingots/steel"),
        ("tin", 2.0f32, 0.0f32, 130, 20, "#c:ingots/copper"),
        ("bronze", 2.0f32, 2.0f32, 200, 15, "#c:ingots/iron"),
    ];
    // id, base damage, attack rate, reach, size, weight, piercing, two-handed,
    // block limit, laceration, dismount, fixed material (empty for tiered weapons).
    let profiles = [
        (
            "stylet", 2.0f32, 1.6f32, 0.0f32, 0.0f32, 0.6f32, 15, 0, 0.0f32, false, false, "",
        ),
        (
            "shortsword",
            2.5f32,
            1.7f32,
            0.0f32,
            0.0f32,
            0.9f32,
            0,
            0,
            0.0f32,
            false,
            false,
            "",
        ),
        (
            "katzbalger",
            3.2f32,
            1.65f32,
            0.0f32,
            0.0f32,
            1.1f32,
            0,
            0,
            0.0f32,
            false,
            false,
            "",
        ),
        (
            "pike", 3.0f32, 1.17f32, 3.0f32, 0.0f32, 3.0f32, 0, 2, 0.0f32, false, false, "",
        ),
        (
            "ranseur", 3.3f32, 1.17f32, 2.0f32, 0.0f32, 2.5f32, 0, 1, 3.0f32, false, false, "",
        ),
        (
            "ahlspiess",
            2.8f32,
            1.28f32,
            1.0f32,
            0.02f32,
            4.0f32,
            12,
            2,
            3.0f32,
            false,
            false,
            "",
        ),
        (
            "chivalrylance",
            2.5f32,
            0.84f32,
            2.0f32,
            0.0f32,
            4.5f32,
            10,
            0,
            0.0f32,
            false,
            false,
            "",
        ),
        (
            "bastardsword",
            4.25f32,
            1.4f32,
            0.0f32,
            0.02f32,
            1.8f32,
            0,
            1,
            5.0f32,
            false,
            false,
            "",
        ),
        (
            "estoc", 4.1f32, 1.4f32, 0.5f32, 0.02f32, 2.0f32, 3, 1, 5.0f32, false, false, "",
        ),
        (
            "claymore", 5.3f32, 1.22f32, 0.0f32, 0.1f32, 2.6f32, 0, 2, 6.0f32, false, false, "",
        ),
        (
            "zweihander",
            6.0f32,
            1.12f32,
            0.5f32,
            0.05f32,
            4.0f32,
            4,
            2,
            6.0f32,
            false,
            false,
            "",
        ),
        (
            "flamebladedsword",
            6.0f32,
            1.12f32,
            0.5f32,
            0.05f32,
            4.0f32,
            4,
            2,
            6.0f32,
            true,
            false,
            "",
        ),
        (
            "lochaberaxe",
            7.0f32,
            1.0f32,
            0.9f32,
            0.05f32,
            3.5f32,
            0,
            1,
            3.0f32,
            false,
            false,
            "",
        ),
        (
            "concavehalberd",
            7.3f32,
            0.9f32,
            1.0f32,
            0.05f32,
            4.1f32,
            2,
            2,
            3.0f32,
            false,
            true,
            "",
        ),
        (
            "heavymace",
            4.8f32,
            1.15f32,
            0.0f32,
            0.05f32,
            2.6f32,
            0,
            0,
            0.0f32,
            false,
            false,
            "",
        ),
        (
            "heavywarhammer",
            5.0f32,
            1.05f32,
            0.0f32,
            0.05f32,
            2.5f32,
            15,
            0,
            0.0f32,
            false,
            false,
            "",
        ),
        (
            "lucernhammer",
            4.4f32,
            1.1f32,
            0.7f32,
            0.05f32,
            2.5f32,
            20,
            1,
            0.0f32,
            false,
            false,
            "",
        ),
        (
            "morgenstern",
            4.7f32,
            1.25f32,
            0.0f32,
            0.05f32,
            2.5f32,
            0,
            0,
            0.0f32,
            false,
            false,
            "",
        ),
        (
            "chainmorgenstern",
            6.2f32,
            1.0f32,
            0.0f32,
            0.06f32,
            3.0f32,
            0,
            0,
            0.0f32,
            false,
            false,
            "",
        ),
        (
            "guisarme", 3.15f32, 1.12f32, 1.9f32, 0.0f32, 2.5f32, 0, 1, 3.3f32, false, false, "",
        ),
        (
            "blacksmith_hammer",
            5.0f32,
            1.0f32,
            0.0f32,
            0.05f32,
            1.4f32,
            4,
            0,
            0.0f32,
            false,
            false,
            "steel",
        ),
        (
            "barbedclub",
            5.2f32,
            1.0f32,
            0.0f32,
            0.0f32,
            1.0f32,
            0,
            0,
            0.0f32,
            false,
            false,
            "iron",
        ),
        (
            "pitchfork",
            2.8f32,
            1.1f32,
            2.0f32,
            0.05f32,
            1.2f32,
            0,
            0,
            0.0f32,
            false,
            false,
            "iron",
        ),
        (
            "noble_sword",
            4.25f32,
            1.51f32,
            0.0f32,
            0.02f32,
            2.7f32,
            0,
            1,
            5.0f32,
            false,
            false,
            "iron",
        ),
        (
            "rusted_bastardsword",
            2.0f32,
            1.51f32,
            0.0f32,
            0.02f32,
            2.7f32,
            0,
            1,
            5.0f32,
            false,
            false,
            "iron",
        ),
        (
            "rusted_heavymace",
            2.0f32,
            1.51f32,
            0.0f32,
            0.02f32,
            2.6f32,
            0,
            0,
            0.0f32,
            false,
            false,
            "iron",
        ),
        (
            "club", 7.0f32, 0.8f32, 0.0f32, 0.0f32, 5.0f32, 0, 1, 0.0f32, false, false, "wood",
        ),
        (
            "messer_sword",
            3.4f32,
            1.5f32,
            0.0f32,
            0.02f32,
            1.2f32,
            0,
            0,
            5.0f32,
            false,
            false,
            "iron",
        ),
    ];
    assert_eq!(catalog::TIERS.len(), materials.len());
    assert_eq!(catalog::WEAPONS.len(), 20);
    assert_eq!(catalog::SPECIAL_WEAPONS.len(), 8);
    let mut count = 0;
    for (kind, base, rate, reach, size, weight, piercing, handed, block, flame, halberd, fixed) in
        profiles
    {
        for (material, density, bonus, uses, enchant, repair) in materials {
            if !fixed.is_empty() && material != fixed {
                continue;
            }
            let path = if fixed.is_empty() {
                format!("{material}_{kind}")
            } else {
                kind.into()
            };
            let id = format!("magistuarmory:{path}");
            let (weapon, tier) = weapon_profile(&id).expect(&id);
            assert_eq!(tier.id, material, "{id}");
            assert_eq!(
                (
                    weapon.weight,
                    weapon.armor_piercing,
                    weapon.two_handed,
                    weapon.block_limit,
                    weapon.flamebladed,
                    weapon.halberd
                ),
                (weight, piercing, handed, block, flame, halberd),
                "{id}"
            );
            let components = weapon_components(&id, weapon, tier);
            // MedievalWeaponItem.java:46-48,188-191,260-267 and
            // MedievalShieldItem.java:63-69 (10.18): native blocking is full;
            // the damage event separately decides whether a parry succeeds.
            assert_eq!(
                components.get("minecraft:blocks_attacks"),
                (block > 0.0)
                    .then(|| map([
                        ("block_delay_seconds", Value::Float(0.25)),
                        ("disable_cooldown_scale", Value::Float(1.0)),
                        (
                            "damage_reductions",
                            Value::List(vec![map([
                                ("horizontal_blocking_angle", Value::Float(90.0)),
                                ("base", Value::Float(0.0)),
                                ("factor", Value::Float(1.0)),
                            ])])
                        ),
                        (
                            "item_damage",
                            map([
                                ("threshold", Value::Float(3.0)),
                                ("base", Value::Float(1.0)),
                                ("factor", Value::Float(1.0)),
                            ])
                        ),
                        ("bypassed_by", text("#minecraft:bypasses_shield")),
                        ("block_sound", text("minecraft:item.shield.block")),
                        ("disabled_sound", text("minecraft:item.shield.break")),
                    ]))
                    .as_ref(),
                "{id}"
            );
            let damage = base + 1.6 * bonus / rate;
            let speed = rate - density * size - 4.0;
            assert_eq!(
                components["minecraft:max_damage"],
                Value::Int((uses as f32 * (1.0 + size * 5.0)) as i32),
                "{id}"
            );
            assert_eq!(
                components["minecraft:max_stack_size"],
                Value::Int(1),
                "{id}"
            );
            assert_eq!(
                components["minecraft:enchantable"],
                map([("value", Value::Int(enchant))]),
                "{id}"
            );
            assert_eq!(
                components["minecraft:repairable"],
                map([("items", text(repair))]),
                "{id}"
            );
            assert_eq!(
                components.get("minecraft:damage_resistant"),
                (material == "netherite")
                    .then(|| map([("types", text("#minecraft:is_fire"))]))
                    .as_ref(),
                "{id}"
            );
            let Value::List(attrs) = &components["minecraft:attribute_modifiers"] else {
                panic!("{id}: attributes")
            };
            for (attribute, amount) in [
                ("attack_damage", damage),
                ("attack_speed", speed),
                ("entity_interaction_range", reach),
            ] {
                let expected = modifier(&id, attribute, amount, "mainhand");
                assert!(attrs.contains(&expected), "{id}: {attribute}");
            }
            assert_eq!(attrs.len(), 3, "{id}");
            let silver_bonus = if material == "silver" {
                (6.0 / (rate - density * size) * 100.0).round() / 100.0
            } else {
                0.0
            };
            assert_eq!(weapon.silver_damage(tier), silver_bonus, "{id}");
            count += 1;
        }
    }
    assert_eq!(count, 228);
}

#[test]
fn weapon_lore_preserves_release_traits_through_two_handed_transition() {
    let id = "magistuarmory:silver_flamebladedsword";
    let (weapon, tier) = weapon_profile(id).unwrap();
    let mut components = weapon_components(id, weapon, tier);
    let expected = Value::List(vec![
        map([
            ("text", text("+5.88 damage against undead")),
            ("color", text("green")),
            ("italic", Value::Byte(0)),
        ]),
        map([
            ("text", text("Reduces enemy's maximum health")),
            ("color", text("blue")),
            ("italic", Value::Byte(0)),
        ]),
        map([
            ("text", text("4% armor piercing")),
            ("color", text("blue")),
            ("italic", Value::Byte(0)),
        ]),
        map([
            ("text", text("+0.5 reach distance")),
            ("color", text("blue")),
            ("italic", Value::Byte(0)),
        ]),
        map([
            ("text", text("Two-Handed II")),
            ("color", text("blue")),
            ("italic", Value::Byte(0)),
        ]),
        map([
            ("text", text("6 max damage block")),
            ("color", text("blue")),
            ("italic", Value::Byte(0)),
        ]),
        map([
            ("text", text("4kg weight")),
            ("color", text("blue")),
            ("italic", Value::Byte(0)),
        ]),
    ]);
    assert_eq!(components["minecraft:lore"], expected);
    sync_penalty_lore(&mut components, true);
    let Value::List(mut active) = expected.clone() else {
        panic!("expected weapon lore list");
    };
    active.extend(PENALTY_LORE.map(penalty_lore_line));
    assert_eq!(components["minecraft:lore"], Value::List(active));
    sync_penalty_lore(&mut components, false);
    assert_eq!(components["minecraft:lore"], expected);
}

#[test]
fn lance_lore_precedes_melee_traits() {
    let (weapon, tier) = weapon_profile("magistuarmory:iron_chivalrylance").unwrap();
    let Value::List(lines) = weapon_lore(weapon, tier) else {
        panic!("expected lance lore list");
    };
    let expected = [
        "Used only when riding",
        "Left-click before hitting to dismount target",
        "Damage is based on mass and speed",
    ]
    .map(|value| {
        map([
            ("text", text(value)),
            ("color", text("blue")),
            ("italic", Value::Byte(0)),
        ])
    });
    assert_eq!(lines.get(..3), Some(expected.as_slice()));
    assert!(lines.len() > expected.len());
}

#[test]
fn ranged_release_defaults() {
    assert_eq!(
        RANGED_WEAPONS,
        &[
            ("longbow", "bow", 420, 36, 4.3),
            ("heavy_crossbow", "crossbow", 500, 50, 4.3)
        ]
    );
    for &(_, _, durability, pull, _) in RANGED_WEAPONS {
        let components = ranged_components(durability, pull);
        assert_eq!(components["minecraft:max_damage"], Value::Int(durability));
        assert_eq!(
            components["minecraft:enchantable"],
            map([("value", Value::Int(1))])
        );
        assert!(!components.contains_key("minecraft:repairable"));
        assert!(!components.contains_key("minecraft:lore"));
    }
}

#[test]
fn ranged_weapons_remove_inherited_furnace_fuel() {
    for &(id, _, durability, pull, _) in RANGED_WEAPONS {
        let components = ranged_components(durability, pull);
        assert_eq!(components["!minecraft:cooking_fuel"], map([]), "{id}");
        assert!(!components.contains_key("minecraft:cooking_fuel"));
    }
}
