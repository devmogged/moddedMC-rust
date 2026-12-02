//! Released roadrunner boots item defaults; terrain modifier needs a host hook.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, effects,
    interaction::{self, InteractionExtension, UseItem, UseResult},
    items::{self, Item},
};
use std::collections::HashMap;

const BOOTS: &str = "alexsmobs:roadrunner_boots";
const CARRIER: &str = "minecraft:iron_boots";
const MARACA: &str = "alexsmobs:maraca";
const SHELL: &str = "alexsmobs:spiked_turtle_shell";
const SHELL_CARRIER: &str = "minecraft:turtle_helmet";
const FROST_HELMET: &str = "alexsmobs:froststalker_helmet";

pub fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::equipment::require()?;
    interaction::require()?.require_extension(InteractionExtension::ImmediateItemUse)?;
    effects::require()?.require_effect_flags()?;
    let entities = moddedmc_api::entities::require()?;
    for extension in [
        moddedmc_api::entities::EntitiesExtension::Players,
        moddedmc_api::entities::EntitiesExtension::CombatEffects,
        moddedmc_api::entities::EntitiesExtension::WaterContact,
    ] {
        entities.require_extension(extension)?;
    }
    moddedmc_api::equipment::require()?.require_living_armor()?;
    Ok(())
}

const FLOAT_ROLLS: u64 = 1 << 24;

fn emu_dodge(projectile: bool, roll: u64, chance: f64) -> bool {
    projectile && (roll as f64 / FLOAT_ROLLS as f64) < chance
}

pub fn worn_hurt(
    world: moddedmc_api::content::World<'_>,
    item: &str,
    wearer: moddedmc_api::entities::Entity<'_>,
    armor: [&str; 4],
    damage: &str,
    amount: f32,
    _: f32,
) -> f32 {
    // shortcut: the host exposes player worn damage before final mitigation;
    // move this to a player accepted-damage hook when available.
    if item == SHELL && armor[0] == item && damage != "minecraft:thorns" && amount > 0. {
        retaliate(world, wearer);
    }
    if item == "alexsmobs:emu_leggings"
        && armor[2] == item
        && emu_dodge(
            moddedmc_api::tags::require()
                .is_ok_and(|tags| tags.contains("damage_type", "minecraft:is_projectile", damage)),
            super::random(FLOAT_ROLLS),
            super::config::emu_pants_dodge_chance(),
        )
    {
        -1.
    } else {
        amount
    }
}

fn in_reach(a: [f64; 3], b: [f64; 3], widths: f64) -> bool {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        < (widths + 0.5).powi(2)
}

fn retaliate(world: moddedmc_api::content::World<'_>, wearer: moddedmc_api::entities::Entity<'_>) {
    use moddedmc_api::{abi, entities, mob_ai};
    let (Ok(entities), Some((attacker, _)), Some(player), Some(body)) = (
        entities::require(),
        mob_ai::require().ok().and_then(|ai| ai.damage_source()),
        wearer.view(),
        wearer.body(),
    ) else {
        return;
    };
    if attacker == wearer.id() || attacker < 0 {
        return;
    }
    entities.with_entity(world, attacker, |target| {
        let (Some(view), Some(target_body)) = (target.view(), target.body()) else {
            return;
        };
        if view.kind & (abi::ENTITY_LIVING | abi::ENTITY_PLAYER) == 0
            || !in_reach(
                player.position,
                view.position,
                body.max[0] - body.min[0] + target_body.max[0] - target_body.min[0],
            )
        {
            return;
        }
        target.hurt_by(wearer.id(), "minecraft:thorns", 1.);
        if let Some(view) = target.view() {
            target.change(&abi::EntityChange {
                mask: abi::SET_MOTION,
                motion: super::pack3::kangaroo_knockback(
                    view.motion,
                    view.yaw + 180.,
                    0.5,
                    target
                        .attribute_value("minecraft:knockback_resistance")
                        .unwrap_or(0.),
                    view.on_ground,
                ),
                ..Default::default()
            });
        }
    });
}

pub fn tick_shells(world: moddedmc_api::content::World<'_>) {
    let (Ok(entities), Ok(equipment), Ok(effects)) = (
        moddedmc_api::entities::require(),
        moddedmc_api::equipment::require(),
        effects::require(),
    ) else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            if equipment
                .living_armor(player)
                .is_some_and(|armor| armor[0] == SHELL)
                && player
                    .water_contact()
                    .is_some_and(|(_, underwater, _)| !underwater)
            {
                effects.add_effect_with_flags(
                    player,
                    "minecraft:water_breathing",
                    310,
                    0,
                    false,
                    false,
                    true,
                );
            }
        });
    }
}

#[test]
fn emu_leggings_dodge_only_projectiles_at_release_default() {
    let first_miss = (0.45 * FLOAT_ROLLS as f64).ceil() as u64;
    assert!(emu_dodge(true, first_miss - 1, 0.45));
    assert!(!emu_dodge(true, first_miss, 0.45));
    assert!(!emu_dodge(false, 0, 1.));
    assert!(!emu_dodge(true, 0, 0.));
    assert!(emu_dodge(true, FLOAT_ROLLS - 1, 1.));
    assert!(emu_dodge(true, FLOAT_ROLLS / 8 - 1, 0.125));
    assert!(!emu_dodge(true, FLOAT_ROLLS / 8, 0.125));
}

fn compound(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

fn string(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn components() -> Value {
    // AMItemRegistry: durability factor 18, defense 3, enchantability 20,
    // turtle equip sound, zero toughness/knockback, feather repair ingredient.
    // AMArmorMaterial: boots have a durability multiplier of 13.
    compound([
        ("minecraft:max_damage", Value::Int(13 * 18)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(20))]),
        ),
        (
            "minecraft:repairable",
            compound([("items", string("alexsmobs:roadrunner_feather"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![compound([
                ("type", string("minecraft:armor")),
                ("id", string("alexsmobs:roadrunner_boots/armor")),
                ("amount", Value::Double(3.)),
                ("operation", string("add_value")),
                ("slot", string("feet")),
            ])]),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", string("feet")),
                ("equip_sound", string("minecraft:item.armor.equip_turtle")),
                // shortcut: original wearable model requires licensed assets and client support.
                ("asset_id", string("minecraft:iron")),
            ]),
        ),
    ])
}

fn shell_components() -> Value {
    let attributes = [
        ("minecraft:armor", "alexsmobs:spiked_turtle_shell/armor", 3.),
        (
            "minecraft:armor_toughness",
            "alexsmobs:spiked_turtle_shell/toughness",
            1.,
        ),
        (
            "minecraft:knockback_resistance",
            "alexsmobs:spiked_turtle_shell/knockback",
            f64::from(0.2_f32),
        ),
    ]
    .map(|(kind, id, amount)| {
        compound([
            ("type", string(kind)),
            ("id", string(id)),
            ("amount", Value::Double(amount)),
            ("operation", string("add_value")),
            ("slot", string("head")),
        ])
    });
    compound([
        ("minecraft:max_damage", Value::Int(11 * 35)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(30))]),
        ),
        (
            "minecraft:repairable",
            compound([("items", string("alexsmobs:spiked_scute"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(attributes.into()),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", string("head")),
                ("equip_sound", string("minecraft:item.armor.equip_turtle")),
                ("asset_id", string("minecraft:turtle_scute")),
            ]),
        ),
    ])
}

fn frost_helmet_components() -> Value {
    let attributes = [
        ("minecraft:armor", "alexsmobs:froststalker_helmet/armor", 3.),
        (
            "minecraft:armor_toughness",
            "alexsmobs:froststalker_helmet/toughness",
            0.5,
        ),
    ]
    .map(|(kind, id, amount)| {
        compound([
            ("type", string(kind)),
            ("id", string(id)),
            ("amount", Value::Double(amount)),
            ("operation", string("add_value")),
            ("slot", string("head")),
        ])
    });
    compound([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:max_damage", Value::Int(99)),
        ("minecraft:damage", Value::Int(0)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(15))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(attributes.into()),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", string("head")),
                ("equip_sound", string("minecraft:item.armor.equip_leather")),
                // shortcut: use a vanilla wearable model until licensed assets are available.
                ("asset_id", string("minecraft:iron")),
            ]),
        ),
    ])
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let frost = fastnbt::to_bytes(&HashMap::from([
        ("id", string("minecraft:paper")),
        ("components", frost_helmet_components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: FROST_HELMET,
                display_name: "Froststalker Helmet",
                carrier: "minecraft:paper",
                model: "minecraft:item/iron_helmet",
            },
            &frost,
        )?;
    let shell = fastnbt::to_bytes(&HashMap::from([
        ("id", string(SHELL_CARRIER)),
        ("components", shell_components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: SHELL,
                display_name: "Spiked Turtle Shell",
                carrier: SHELL_CARRIER,
                model: "minecraft:item/turtle_helmet",
            },
            &shell,
        )?;
    moddedmc_api::equipment::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_worn_hurt(reg, SHELL, worn_hurt)?;
    let bytes = fastnbt::to_bytes(&HashMap::from([
        ("id", string(CARRIER)),
        ("components", components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: BOOTS,
                display_name: "Roadrunner Boots",
                carrier: CARRIER,
                model: "minecraft:item/iron_boots",
            },
            &bytes,
        )?;
    items::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: MARACA,
                display_name: "Maraca",
                carrier: "minecraft:paper",
                model: "minecraft:item/stick",
            },
        )?;
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_use_item(reg, use_maraca)
}

#[test]
fn frost_helmet_uses_release_material_and_recipe() {
    let Value::Compound(c) = frost_helmet_components() else {
        panic!("missing components")
    };
    assert_eq!(c["minecraft:max_damage"], Value::Int(99));
    assert_eq!(
        c["minecraft:enchantable"],
        compound([("value", Value::Int(15))])
    );
    let Value::List(attrs) = &c["minecraft:attribute_modifiers"] else {
        panic!("missing attributes")
    };
    assert_eq!(attrs.len(), 2);
    let Value::Compound(toughness) = &attrs[1] else {
        panic!("missing toughness")
    };
    assert_eq!(toughness["amount"], Value::Double(0.5));
    let recipe: serde_json::Value = serde_json::from_str(include_str!(
        "../resources/data/alexsmobs/recipe/froststalker_helmet.json"
    ))
    .unwrap();
    assert_eq!(recipe["result"]["id"], FROST_HELMET);
    assert_eq!(recipe["key"]["H"]["item"], "alexsmobs:froststalker_horn");
    assert_eq!(recipe["key"]["I"]["item"], "minecraft:packed_ice");
}

fn use_maraca(context: &mut UseItem<'_>) -> UseResult {
    if context.item == super::pack6j_items::LOCATOR {
        return super::pack6j_items::use_locator(context);
    }
    if context.item == super::enderiophage_rocket::ITEM {
        return super::enderiophage_rocket::use_item(context);
    }
    if context.item == super::pack6f_extras::ENDOLOCATOR {
        return super::pack6f_extras::use_endolocator(context);
    }
    if context.item != MARACA {
        return super::pack2::use_item(context);
    }
    let (Some(view), Ok(effects)) = (
        context.player.and_then(|player| player.view()),
        effects::require(),
    ) else {
        return UseResult::Fail;
    };
    // ItemMaraca.use: non-consuming, 0.5 volume, pitch [0.8, 1.2),
    // players sound category and a three-tick item cooldown.
    effects.play_sound(
        context.world,
        view.position,
        "alexsmobs:maraca",
        effects::SOUND_PLAYERS,
        0.5,
        0.8 + super::random(10000) as f32 * 0.00004,
    );
    context.cooldown(3);
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_uses_release_armor_values_and_strict_contact_range() {
        let Value::Compound(data) = shell_components() else {
            panic!("components");
        };
        assert_eq!(data["minecraft:max_damage"], Value::Int(385));
        assert_eq!(
            data["minecraft:enchantable"],
            compound([("value", Value::Int(30))])
        );
        assert_eq!(
            data["minecraft:repairable"],
            compound([("items", string("alexsmobs:spiked_scute"))])
        );
        let Value::List(attributes) = &data["minecraft:attribute_modifiers"] else {
            panic!("attributes");
        };
        for (attribute, expected) in attributes.iter().zip([3., 1., f64::from(0.2_f32)]) {
            let Value::Compound(attribute) = attribute else {
                panic!("attribute");
            };
            assert_eq!(attribute["amount"], Value::Double(expected));
            assert_eq!(attribute["slot"], string("head"));
        }
        assert!(in_reach([0.; 3], [1.69, 0., 0.], 1.2));
        assert!(!in_reach([0.; 3], [1.7, 0., 0.], 1.2));
        assert!(!in_reach([0.; 3], [0., 2., 0.], 1.2));
    }

    #[test]
    fn shell_recipe_and_vulture_loot_reference_registered_items() {
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/spiked_turtle_shell.json"
        ))
        .unwrap();
        assert_eq!(recipe["result"]["id"], SHELL);
        assert_eq!(recipe["key"]["H"]["item"], "alexsmobs:spiked_scute");
        assert_eq!(recipe["key"]["C"]["item"], "minecraft:turtle_helmet");
        assert_eq!(recipe["pattern"], serde_json::json!(["HHH", "HCH"]));
        let loot: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/loot_table/entities/soul_vulture_heart.json"
        ))
        .unwrap();
        assert_eq!(
            loot["pools"][2]["entries"][0]["name"],
            "alexsmobs:soul_heart"
        );
        assert_eq!(
            loot["pools"][2]["entries"][0]["functions"][0]["count"]["max"],
            1
        );
    }

    #[test]
    fn released_boots_have_slot_specific_defense_and_repair() {
        let Value::Compound(data) = components() else {
            panic!("expected components")
        };
        assert_eq!(data["minecraft:max_damage"], Value::Int(234));
        assert_eq!(
            data["minecraft:enchantable"],
            compound([("value", Value::Int(20))])
        );
        assert_eq!(
            data["minecraft:repairable"],
            compound([("items", string("alexsmobs:roadrunner_feather"))])
        );
        let Value::List(attributes) = &data["minecraft:attribute_modifiers"] else {
            panic!("expected modifiers")
        };
        let Value::Compound(armor) = &attributes[0] else {
            panic!("expected armor modifier")
        };
        assert_eq!(attributes.len(), 1);
        assert_eq!(armor["amount"], Value::Double(3.));
        assert_eq!(armor["slot"], string("feet"));
    }
}
