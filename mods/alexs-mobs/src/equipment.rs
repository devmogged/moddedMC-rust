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

pub fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::equipment::require()?.require_living_worn_hurt()?;
    interaction::require()?.require_extension(InteractionExtension::ImmediateItemUse)?;
    effects::require()?;
    Ok(())
}

const FLOAT_ROLLS: u64 = 1 << 24;

fn emu_dodge(projectile: bool, roll: u64, chance: f64) -> bool {
    projectile && (roll as f64 / FLOAT_ROLLS as f64) < chance
}

pub fn worn_hurt(
    _: moddedmc_api::content::World<'_>,
    item: &str,
    _: moddedmc_api::entities::Entity<'_>,
    armor: [&str; 4],
    damage: &str,
    amount: f32,
    _: f32,
) -> f32 {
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

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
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
    let interaction = interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    interaction.on_use_item(reg, use_maraca)?;
    interaction.on_vanilla_use_item(reg, super::pack3_elephant::use_wheat)
}

fn use_maraca(context: &mut UseItem<'_>) -> UseResult {
    if context.item == super::pack3_egg::ITEM {
        return super::pack3_egg::use_egg(context);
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
