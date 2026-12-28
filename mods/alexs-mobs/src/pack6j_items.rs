//! The fedora, sombrero and pupfish locator, Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    interaction::{UseItem, UseResult},
    items::{self, Item},
};

pub const LOCATOR: &str = "alexsmobs:pupfish_locator";
const SOMBRERO: &str = "alexsmobs:sombrero";

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn compound(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn hat_components(item: &str, multiplier: i32, repair: &str) -> Value {
    let attributes = [
        ("minecraft:armor", "armor", 2.),
        ("minecraft:armor_toughness", "toughness", 0.5),
    ]
    .map(|(kind, id, amount)| {
        compound([
            ("type", text(kind)),
            ("id", text(&format!("{item}/{id}"))),
            ("amount", Value::Double(amount)),
            ("operation", text("add_value")),
            ("slot", text("head")),
        ])
    });
    compound([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:max_damage", Value::Int(multiplier * 13)),
        ("minecraft:damage", Value::Int(0)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(30))]),
        ),
        ("minecraft:repairable", compound([("items", text(repair))])),
        (
            "minecraft:attribute_modifiers",
            Value::List(attributes.into()),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", text("head")),
                ("equip_sound", text("minecraft:item.armor.equip_leather")),
                (
                    "asset_id",
                    text(if cfg!(feature = "release-armor") {
                        item
                    } else {
                        "minecraft:leather"
                    }),
                ),
            ]),
        ),
    ])
}

pub(super) fn register_hat(
    reg: &mut Registry<'_>,
    id: &str,
    display_name: &str,
    multiplier: i32,
    repair: &str,
) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let defaults = fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), text("minecraft:leather_helmet")),
        ("components".into(), hat_components(id, multiplier, repair)),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id,
            display_name,
            carrier: "minecraft:leather_helmet",
            model: "minecraft:item/leather_helmet",
        },
        &defaults,
    )
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    register_hat(reg, SOMBRERO, "Sombrero", 14, "minecraft:hay_block")?;
    let items = items::require().map_err(missing)?;
    items.add_item(
        reg,
        &Item {
            id: LOCATOR,
            display_name: "Pupfish Locator",
            carrier: "minecraft:paper",
            model: "minecraft:item/compass",
        },
    )?;
    items.item_durability(reg, LOCATOR, 200)
}

pub fn use_locator(ctx: &mut UseItem<'_>) -> UseResult {
    ctx.cooldown(5);
    let Some(view) = ctx.player.and_then(|player| player.view()) else {
        return UseResult::Fail;
    };
    let [x, y, z] = view.position.map(|axis| axis.floor() as i32);
    let Some(target) = super::pupfish_colony::locator_target(ctx.world, Pos { x, y, z }) else {
        return UseResult::Success;
    };
    let Some(before) = ctx.stack.read() else {
        return UseResult::Fail;
    };
    super::cachalot_echo::launch_locator_echo(ctx, target, &before)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hat_material_controls_durability_repair_and_worn_model() {
        for (item, multiplier, repair, durability) in [
            ("alexsmobs:fedora", 10, "minecraft:leather", 130),
            (SOMBRERO, 14, "minecraft:hay_block", 182),
        ] {
            let Value::Compound(fields) = hat_components(item, multiplier, repair) else {
                panic!()
            };
            assert_eq!(fields["minecraft:max_damage"], Value::Int(durability));
            assert_eq!(
                fields["minecraft:repairable"],
                compound([("items", text(repair))])
            );
            let Value::Compound(eq) = &fields["minecraft:equippable"] else {
                panic!()
            };
            assert_eq!(eq["slot"], text("head"));
            let expected = if cfg!(feature = "release-armor") {
                item
            } else {
                "minecraft:leather"
            };
            assert_eq!(eq["asset_id"], text(expected));
            let Value::List(modifiers) = &fields["minecraft:attribute_modifiers"] else {
                panic!()
            };
            for (kind, amount) in [("armor", 2.), ("toughness", 0.5)] {
                assert!(modifiers.iter().any(|m| matches!(m, Value::Compound(fields)
                    if fields["id"] == text(&format!("{item}/{kind}")) && fields["amount"] == Value::Double(amount))));
            }
        }
    }
}
