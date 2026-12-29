//! The released Milk Bottle and Melon Juice share the DrinkableItem defaults.

use std::sync::OnceLock;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, WorldExtension},
    effects::{self, EffectCategory, Effects},
    entities::{self, EntitiesExtension},
    interaction::{
        self, Interaction, InteractionExtension, ItemUse, ItemUseResult, ItemUseStagePhase,
    },
    items::{Item, ItemDefaults},
    mobs::{self, Mobs, MobsExtension},
};

const MELON_JUICE: &str = "farmersdelight:melon_juice";
const HOT_COCOA: &str = "farmersdelight:hot_cocoa";
pub(super) const MILK_BOTTLE: &str = "farmersdelight:milk_bottle";
const CARRIER: &str = "minecraft:paper";
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();

pub fn start() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::Random)?;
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
    for (id, name, model) in [
        (
            MELON_JUICE,
            "Melon Juice",
            "farmersdelight:item/melon_juice",
        ),
        (
            MILK_BOTTLE,
            "Milk Bottle",
            "farmersdelight:item/milk_bottle",
        ),
        (HOT_COCOA, "Hot Cocoa", "farmersdelight:item/hot_cocoa"),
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
) -> Result<(), RegistrationError> {
    let path = item
        .id
        .strip_prefix("farmersdelight:")
        .ok_or(RegistrationError::InvalidDefinition)?;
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
                ("minecraft:custom_data", crate::food_tooltips::drink(path)),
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
            let draw = |bound| context.world.random_int(bound);
            if let Some(active) = EFFECTS
                .get()
                .and_then(|effects| effects.active_effects(player))
                && let Some(effect) = select_effect(context.item, &active, draw)
            {
                player.remove_effect(effect);
            }
        }
        _ => {}
    }
    // Let the ordinary consumable path award item use and return the glass bottle.
    ItemUseResult::Pass
}

// The SDK exposes the host's effect category, not NeoForge's per-effect MILK
// cure list or its removal event. Preserve the current milk-bottle scope.
fn clears_category(drink: &str, category: u64) -> bool {
    drink == MILK_BOTTLE || (drink == HOT_COCOA && category == EffectCategory::Harmful as u64)
}

/// Match the release's one world-stream draw, including a single eligible effect.
/// An empty candidate list never consumes a draw; an invalid draw never clears an effect.
fn select_effect<'a>(
    drink: &str,
    active: &'a [(u64, String)],
    draw: impl FnOnce(i32) -> Option<i32>,
) -> Option<&'a str> {
    let eligible: Vec<_> = active
        .iter()
        .filter(|(category, _)| clears_category(drink, *category))
        .map(|(_, id)| id.as_str())
        .collect();
    let bound = i32::try_from(eligible.len()).ok()?;
    if bound == 0 {
        return None;
    }
    let index = usize::try_from(draw(bound)?).ok()?;
    eligible.get(index).copied()
}

#[cfg(test)]
mod tests {
    use super::{EffectCategory, HOT_COCOA, MILK_BOTTLE, clears_category, select_effect};

    #[test]
    fn cocoa_uses_the_host_category_but_milk_keeps_its_existing_scope() {
        for category in [
            EffectCategory::Beneficial,
            EffectCategory::Harmful,
            EffectCategory::Neutral,
        ] {
            let ordinal = category as u64;
            assert_eq!(
                clears_category(HOT_COCOA, ordinal),
                ordinal == EffectCategory::Harmful as u64
            );
            assert!(clears_category(MILK_BOTTLE, ordinal));
            assert!(!clears_category("farmersdelight:melon_juice", ordinal));
        }
        assert!(!clears_category(HOT_COCOA, u64::MAX));
    }

    #[test]
    fn empty_eligible_list_does_not_draw_from_the_world() {
        let beneficial = [(EffectCategory::Beneficial as u64, "minecraft:speed".into())];
        let mut calls = 0;
        assert_eq!(
            select_effect(HOT_COCOA, &beneficial, |_| {
                calls += 1;
                Some(0)
            }),
            None
        );
        assert_eq!(
            select_effect(MILK_BOTTLE, &[], |_| {
                calls += 1;
                Some(0)
            }),
            None
        );
        assert_eq!(calls, 0);
    }

    #[test]
    fn valid_selection_draws_once_with_the_filtered_bound_even_for_one_effect() {
        let active = [
            (EffectCategory::Beneficial as u64, "minecraft:speed".into()),
            (EffectCategory::Harmful as u64, "minecraft:poison".into()),
            (EffectCategory::Neutral as u64, "example:neutral".into()),
        ];
        let mut bounds = Vec::new();
        assert_eq!(
            select_effect(HOT_COCOA, &active, |bound| {
                bounds.push(bound);
                Some(0)
            }),
            Some("minecraft:poison")
        );
        assert_eq!(
            select_effect(MILK_BOTTLE, &active, |bound| {
                bounds.push(bound);
                Some(2)
            }),
            Some("example:neutral")
        );
        assert_eq!(bounds, [1, 3]);
    }

    #[test]
    fn absent_negative_or_out_of_bound_draw_does_not_select_an_effect() {
        let active = [(EffectCategory::Harmful as u64, "minecraft:poison".into())];
        let mut calls = 0;
        for invalid in [None, Some(-1), Some(1), Some(i32::MAX)] {
            assert_eq!(
                select_effect(HOT_COCOA, &active, |bound| {
                    assert_eq!(bound, 1);
                    calls += 1;
                    invalid
                }),
                None
            );
        }
        assert_eq!(calls, 4);
    }
}
