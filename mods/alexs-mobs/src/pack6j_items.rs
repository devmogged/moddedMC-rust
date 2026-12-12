//! The sombrero and pupfish locator, Alex's Mobs 1.22.9.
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

fn sombrero_components() -> Value {
    let attributes = [
        ("minecraft:armor", "alexsmobs:sombrero/armor", 2.),
        (
            "minecraft:armor_toughness",
            "alexsmobs:sombrero/toughness",
            0.5,
        ),
    ]
    .map(|(kind, id, amount)| {
        compound([
            ("type", text(kind)),
            ("id", text(id)),
            ("amount", Value::Double(amount)),
            ("operation", text("add_value")),
            ("slot", text("head")),
        ])
    });
    compound([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:max_damage", Value::Int(14 * 11)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(30))]),
        ),
        (
            "minecraft:repairable",
            compound([("items", text("minecraft:hay_block"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(attributes.into()),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", text("head")),
                ("equip_sound", text("minecraft:item.armor.equip_leather")),
                // shortcut: original wearable model requires the release's client assets.
                ("asset_id", text("minecraft:leather")),
            ]),
        ),
    ])
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let defaults = fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), text("minecraft:leather_helmet")),
        ("components".into(), sombrero_components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: SOMBRERO,
            display_name: "Sombrero",
            carrier: "minecraft:leather_helmet",
            model: "minecraft:item/leather_helmet",
        },
        &defaults,
    )?;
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
