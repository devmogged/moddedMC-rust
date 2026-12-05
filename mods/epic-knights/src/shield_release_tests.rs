//! Release defaults from ShieldsConfig, ModItemTier, ItemsSupply and MedievalShieldItem.
use super::*;

#[test]
fn shield_repair_flag_selects_planks_instead_of_material() {
    let (profile, tier) = shield_profile("magistuarmory:diamond_pavese").unwrap();
    let components = shield_components_with_repair(profile, tier, false);
    assert_eq!(
        components["minecraft:repairable"],
        map([("items", text("#minecraft:planks"))])
    );
}

#[test]
fn all_release_shields_have_native_blocking_and_material_properties() {
    let materials = [
        ("wood", 59, 0.0, "#minecraft:wooden_tool_materials"),
        ("stone", 131, 1.0, "#minecraft:stone_tool_materials"),
        ("iron", 250, 2.0, "#minecraft:iron_tool_materials"),
        ("diamond", 1561, 3.0, "#minecraft:diamond_tool_materials"),
        ("gold", 32, 0.0, "#minecraft:gold_tool_materials"),
        (
            "netherite",
            2031,
            4.0,
            "#minecraft:netherite_tool_materials",
        ),
        ("copper", 150, 0.0, "#c:ingots/copper"),
        ("silver", 230, 1.0, "#c:ingots/gold"),
        ("steel", 400, 2.5, "#c:ingots/steel"),
        ("tin", 130, 0.0, "#c:ingots/copper"),
        ("bronze", 200, 2.0, "#c:ingots/iron"),
    ];
    // id, base durability, material factor, base weight, base block limit
    let profiles = [
        ("heatershield", 350, 0.8, 4.0, 10.0),
        ("target", 350, 0.8, 1.0, 6.0),
        ("buckler", 350, 0.8, 1.0, 6.0),
        ("rondache", 420, 1.2, 6.0, 13.0),
        ("tartsche", 350, 0.8, 4.0, 10.0),
        ("ellipticalshield", 370, 0.8, 5.0, 10.0),
        ("roundshield", 350, 0.8, 3.0, 7.0),
        ("pavese", 450, 0.7, 10.0, 17.0),
        ("kiteshield", 370, 0.8, 5.0, 10.0),
        ("corruptedroundshield", 100, 0.8, 2.0, 4.0),
    ];
    let mut count = 0;
    for (kind, base, factor, weight, limit) in profiles {
        for (material, uses, bonus, repair) in materials {
            let id = if kind == "corruptedroundshield" {
                if material != "wood" {
                    continue;
                }
                format!("magistuarmory:{kind}")
            } else {
                format!("magistuarmory:{material}_{kind}")
            };
            let (profile, tier) = shield_profile(&id).unwrap();
            let components = shield_components(profile, tier);
            assert!(
                !components.contains_key("minecraft:enchantable"),
                "{id} must retain the shield carrier's lack of table enchantability"
            );
            assert_eq!(
                components["minecraft:max_damage"],
                Value::Int((base as f32 + factor * uses as f32) as i32),
                "{id}"
            );
            assert_eq!(
                components["minecraft:max_stack_size"],
                Value::Int(1),
                "{id}"
            );
            assert_eq!(
                components["minecraft:repairable"],
                map([("items", text(repair))]),
                "{id}"
            );
            assert_eq!(profile.weight(tier), weight + bonus, "{id}");
            assert_eq!(profile.max_block_damage(tier), limit + bonus, "{id}");
            assert_eq!(heavy_shield(&id), weight + bonus >= 10.0, "{id}");
            assert_eq!(
                components["minecraft:blocks_attacks"],
                map([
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
                ]),
                "{id}"
            );
            assert_eq!(
                components["minecraft:break_sound"],
                text("minecraft:item.shield.break"),
                "{id}"
            );
            assert_eq!(
                components.get("minecraft:damage_resistant"),
                (material == "netherite")
                    .then(|| map([("types", text("#minecraft:is_fire"))]))
                    .as_ref(),
                "{id}"
            );
            count += 1;
        }
    }
    assert_eq!(count, 100);
}
