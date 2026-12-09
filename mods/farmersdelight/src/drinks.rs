//! The released Milk Bottle and Melon Juice share the DrinkableItem defaults.

use std::sync::OnceLock;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    effects::{self, Effects},
    entities::{self, EntitiesExtension},
    interaction::{
        self, Interaction, InteractionExtension, ItemUse, ItemUseResult, ItemUseStagePhase,
    },
    items::{Item, ItemDefaults},
    mobs::{self, Mobs, MobsExtension},
};
use rand::seq::IndexedRandom;

const MELON_JUICE: &str = "farmersdelight:melon_juice";
const HOT_COCOA: &str = "farmersdelight:hot_cocoa";
pub(super) const MILK_BOTTLE: &str = "farmersdelight:milk_bottle";
const CARRIER: &str = "minecraft:paper";
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();

pub fn start() -> Result<(), InterfaceUnavailable> {
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::ItemUseStages)?;
    entities::require()?.require_extension(EntitiesExtension::CombatEffects)?;
    let effects = effects::require()?;
    effects.require_active_effects()?;
    let mobs = mobs::require()?;
    // The Taming table prefix includes LivingEntity.heal.
    mobs.require_extension(MobsExtension::Taming)?;
    let _ = INTERACTION.set(interaction);
    let _ = MOBS.set(mobs);
    let _ = EFFECTS.set(effects);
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
    for (id, name, model, lore) in [
        (
            MELON_JUICE,
            "Melon Juice",
            "farmersdelight:item/melon_juice",
            "Minor Instant Health",
        ),
        (
            MILK_BOTTLE,
            "Milk Bottle",
            "farmersdelight:item/milk_bottle",
            "Clears 1 Effect",
        ),
        (
            HOT_COCOA,
            "Hot Cocoa",
            "farmersdelight:item/hot_cocoa",
            "Clears 1 Harmful Effect",
        ),
    ] {
        register_drink(
            defaults,
            registry,
            &Item {
                id,
                display_name: name,
                carrier: CARRIER,
                model,
            },
            lore,
        )?;
        crate::ITEMS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .crafting_remainder(registry, id, "minecraft:glass_bottle")?;
    }
    INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .on_item_use_stages(registry, use_item)
}

fn register_drink(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
    item: &Item<'_>,
    lore: &str,
) -> Result<(), RegistrationError> {
    let stack = compound([
        ("id", Value::String(item.carrier.into())),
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
                        ("text", Value::String(lore.into())),
                        ("color", Value::String("blue".into())),
                        ("italic", Value::Byte(0)),
                    ])]),
                ),
            ]),
        ),
    ]);
    let nbt = fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(registry, item, &nbt)
}

fn use_item(context: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u16) -> ItemUseResult {
    if let Some(result) = crate::skillet::item_use(context, elapsed) {
        return result;
    }
    if let Some(result) = crate::rotten_tomato::use_item(context) {
        return result;
    }
    let (ItemUseStagePhase::Finish, Some(player)) = (context.phase, context.player) else {
        return ItemUseResult::Pass;
    };
    match context.item {
        MELON_JUICE => {
            if let Some(mobs) = MOBS.get() {
                mobs.heal(player, 2.0);
            }
        }
        "farmersdelight:melon_popsicle" => {
            if let Some(mobs) = MOBS.get() {
                mobs.set_on_fire(player, 0);
            }
        }
        MILK_BOTTLE | HOT_COCOA => {
            // Effects supported by the host are curable by its vanilla milk bucket.
            if let Some(active) = EFFECTS
                .get()
                .and_then(|effects| effects.active_effects(player))
                && let Some((_, effect)) = active
                    .into_iter()
                    .filter(|(_, effect)| context.item == MILK_BOTTLE || harmful(effect))
                    .collect::<Vec<_>>()
                    .choose(&mut rand::rng())
            {
                player.remove_effect(effect);
            }
        }
        _ => {}
    }
    // Let the ordinary consumable path award item use and return the glass bottle.
    ItemUseResult::Pass
}

fn harmful(effect: &str) -> bool {
    matches!(
        effect,
        "minecraft:slowness"
            | "minecraft:mining_fatigue"
            | "minecraft:instant_damage"
            | "minecraft:nausea"
            | "minecraft:blindness"
            | "minecraft:hunger"
            | "minecraft:weakness"
            | "minecraft:poison"
            | "minecraft:wither"
            | "minecraft:levitation"
            | "minecraft:unluck"
            | "minecraft:bad_omen"
            | "minecraft:darkness"
            | "minecraft:trial_omen"
            | "minecraft:raid_omen"
            | "minecraft:wind_charged"
            | "minecraft:weaving"
            | "minecraft:oozing"
            | "minecraft:infested"
    )
}
