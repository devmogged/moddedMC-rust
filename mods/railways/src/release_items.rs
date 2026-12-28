//! Non-block tools and containers from Steam 'n' Rails 1.7.3.
use moddedmc_api::{
    RegistrationError, Registry,
    entities::{self, EntitiesExtension},
    interaction::{self, Interaction, InteractionExtension, ItemUse, ItemUsePhase, ItemUseResult},
    items::{Item, ItemDefaults, Items},
    tags,
};
use serde::Deserialize;

use crate::release_drink_timing::PAINT_PITCHER;

#[path = "release_item_definitions.rs"]
mod definitions;

const EMPTY_PITCHER: &str = "railways:empty_paint_pitcher";
const SANDY_PITCHER: &str = "railways:sandy_paint_pitcher";
pub(super) const MAX_LEVELS: i32 = 32;

#[derive(Deserialize)]
struct ItemId {
    id: String,
}

pub(super) fn start() -> Result<(), moddedmc_api::InterfaceUnavailable> {
    interaction::require()?.require_extension(InteractionExtension::ItemUse)?;
    entities::require()?.require_extension(EntitiesExtension::CombatEffects)?;
    interaction::require_consumable_finish()?;
    tags::require()?;
    Ok(())
}

pub(super) fn register(
    registry: &mut Registry<'_>,
    items: Items,
    defaults: ItemDefaults,
    interaction: Interaction,
) -> Result<(), RegistrationError> {
    let brush = encode(fastnbt::nbt!({
        "minecraft:max_stack_size": 1i32,
        "minecraft:max_damage": 250i32,
        "minecraft:damage": 0i32,
        "minecraft:repairable": { "items": "#railways:paint_brush_repair_items" },
    }))?;
    let filled_pitcher = encode(fastnbt::nbt!({
        "minecraft:max_stack_size": 1i32,
        "minecraft:consumable": {
            "consume_seconds": f32::from(PAINT_PITCHER.0) / 20.0,
            "animation": PAINT_PITCHER.1,
            "sound": "minecraft:entity.generic.drink",
            "has_consume_particles": 0i8,
        },
    }))?;
    for &(id, display_name) in definitions::RELEASE_ITEMS {
        let key = id
            .strip_prefix("railways:")
            .ok_or(RegistrationError::InvalidDefinition)?;
        let item = Item {
            id,
            display_name,
            carrier: "minecraft:paper",
            model: &format!("railways:item/{key}"),
        };
        if key == "paint_brush" {
            defaults.add_item(registry, &item, &brush)?;
        } else if is_filled_pitcher(id) {
            defaults.add_item(registry, &item, &filled_pitcher)?;
        } else {
            items.add_item(registry, &item)?;
        }
    }
    interaction.on_item_use(registry, use_item)
}

fn is_filled_pitcher(id: &str) -> bool {
    id.starts_with("railways:") && id.ends_with("_paint_pitcher") && id != EMPTY_PITCHER
}

fn use_item(context: &mut ItemUse<'_>) -> ItemUseResult {
    if context.item == super::conductor::LENS && context.phase == ItemUsePhase::Start {
        if let Some(player) = context.player
            && player.flags() & entities::ENTITY_SNEAKING != 0
        {
            super::conductor::clear_lens(context.world, player, &mut context.stack);
        }
        return ItemUseResult::Handled;
    }
    if context.item == super::handcar::ID {
        return super::handcar::use_item(context);
    }
    if !is_filled_pitcher(context.item) {
        return ItemUseResult::Pass;
    }
    match context.phase {
        ItemUsePhase::Start => {
            let blocked = context
                .other_hand
                .read()
                .and_then(|stack| fastnbt::from_bytes::<ItemId>(&stack).ok())
                .is_some_and(|item| {
                    tags::require().is_ok_and(|tags| {
                        tags.contains("item", "railways:paint_drink_blockers", &item.id)
                    })
                });
            if blocked {
                ItemUseResult::Handled
            } else {
                ItemUseResult::Start(PAINT_PITCHER.0)
            }
        }
        ItemUsePhase::Finish => {
            if let (Some(player), Some(original), Ok(finish)) = (
                context.player,
                context.stack.read(),
                interaction::require_consumable_finish(),
            ) && let Some((levels, empty_pitcher)) = drain_pitcher(&original)
                && finish.finish(player, &original).is_some()
                && (context.creative || context.stack.write(&empty_pitcher))
                && context.item != SANDY_PITCHER
            {
                player.add_effect("minecraft:poison", levels * 20, 0, false, true);
            }
            ItemUseResult::Handled
        }
        ItemUsePhase::Release => ItemUseResult::Pass,
    }
}

fn drain_pitcher(stack: &[u8]) -> Option<(i32, Vec<u8>)> {
    use fastnbt::Value;

    let mut stack: std::collections::HashMap<String, Value> = fastnbt::from_bytes(stack).ok()?;
    stack.insert("id".to_owned(), Value::String(EMPTY_PITCHER.to_owned()));
    let mut levels = MAX_LEVELS;
    if let Some(Value::Compound(components)) = stack.get_mut("components") {
        components.remove("minecraft:max_stack_size");
        components.remove("minecraft:consumable");
        if let Some(Value::Compound(data)) = components.get_mut("minecraft:custom_data")
            && let Some(Value::Int(value)) = data.remove("FillLevel")
        {
            levels = value.clamp(1, MAX_LEVELS);
        }
    }
    Some((levels, fastnbt::to_bytes(&stack).ok()?))
}

fn encode(components: fastnbt::Value) -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": components,
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)
}
