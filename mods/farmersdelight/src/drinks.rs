//! The 1.21.1-1.3.4 MelonJuiceItem and its DrinkableItem defaults.

use std::sync::OnceLock;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    interaction::{self, Interaction, InteractionExtension, ItemUse, ItemUsePhase, ItemUseResult},
    items::{Item, ItemDefaults},
    mobs::{self, Mobs, MobsExtension},
};

const MELON_JUICE: &str = "farmersdelight:melon_juice";
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();

pub fn start() -> Result<(), InterfaceUnavailable> {
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::ItemUse)?;
    moddedmc_api::entities::require()?;
    let mobs = mobs::require()?;
    // The Taming table prefix includes LivingEntity.heal.
    mobs.require_extension(MobsExtension::Taming)?;
    let _ = INTERACTION.set(interaction);
    let _ = MOBS.set(mobs);
    Ok(())
}

fn compound(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        fields
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let carrier = "minecraft:paper";
    let stack = compound([
        ("id", Value::String(carrier.into())),
        (
            "components",
            compound([
                ("minecraft:max_stack_size", Value::Int(16)),
                (
                    "minecraft:consumable",
                    compound([
                        ("consume_seconds", Value::Float(1.6)),
                        ("animation", Value::String("drink".into())),
                        (
                            "sound",
                            Value::String("minecraft:entity.generic.drink".into()),
                        ),
                        ("has_consume_particles", Value::Byte(0)),
                    ]),
                ),
                (
                    "minecraft:use_remainder",
                    compound([
                        ("id", Value::String("minecraft:glass_bottle".into())),
                        ("count", Value::Int(1)),
                    ]),
                ),
                (
                    "minecraft:lore",
                    Value::List(vec![compound([
                        ("text", Value::String("Minor Instant Health".into())),
                        ("color", Value::String("blue".into())),
                        ("italic", Value::Byte(0)),
                    ])]),
                ),
            ]),
        ),
    ]);
    let nbt = fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id: MELON_JUICE,
            display_name: "Melon Juice",
            carrier,
            model: "farmersdelight:item/melon_juice",
        },
        &nbt,
    )?;
    INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .on_item_use(registry, use_item)
}

fn use_item(context: &mut ItemUse<'_>) -> ItemUseResult {
    if context.item == MELON_JUICE
        && context.phase == ItemUsePhase::Finish
        && let (Some(mobs), Some(player)) = (MOBS.get(), context.player)
    {
        mobs.heal(player, 2.0);
    }
    // Let the ordinary consumable path award item use and return the glass bottle.
    ItemUseResult::Pass
}
