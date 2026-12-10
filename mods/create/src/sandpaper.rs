//! SandPaperItem's timed use with a held material or an item at the ray hit.
use crate::{
    ENTITIES, INTERACTION, ITEMS, STACKS,
    belt_inventory::{count, with_count},
    processing_recipes::{self, Process},
};
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    interaction::{ItemUse, ItemUsePhase, ItemUseResult},
    items::Item,
};
use serde::{Deserialize, Serialize};

const SAND_PAPER: &str = "create:sand_paper";
const RED_SAND_PAPER: &str = "create:red_sand_paper";
pub(crate) const DURABILITY: u16 = 8;
const USE_TICKS: u16 = 32;

use moddedmc_api::{
    abi,
    services::{self, create_polishing},
};

static POLISHING: create_polishing::Table = create_polishing::Table {
    size: std::mem::size_of::<create_polishing::Table>(),
    item_use: service_use,
};

unsafe extern "C" fn service_use(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    other_hand: abi::StackRef,
    context: *const abi::ItemUseContext,
) -> i32 {
    // SAFETY: the calling service forwards live host handles synchronously.
    unsafe {
        moddedmc_api::interaction::dispatch_item_use(
            world, player, stack, other_hand, context, item_use,
        )
    }
}

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime table with the declared C layout.
    unsafe {
        host.publish(
            registry,
            create_polishing::NAME,
            create_polishing::VERSION,
            (&raw const POLISHING).cast(),
        )
    }
}

#[derive(Deserialize, Serialize)]
struct Polishing {
    item: Value,
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (id, display_name, carrier, model) in [
        (
            SAND_PAPER,
            "Sand Paper",
            "minecraft:paper",
            "create:item/sand_paper",
        ),
        (
            RED_SAND_PAPER,
            "Red Sand Paper",
            "minecraft:paper",
            "create:item/red_sand_paper",
        ),
        (
            "create:rose_quartz",
            "Rose Quartz",
            "minecraft:quartz",
            "create:item/rose_quartz",
        ),
        (
            "create:polished_rose_quartz",
            "Polished Rose Quartz",
            "minecraft:quartz",
            "create:item/polished_rose_quartz",
        ),
        (
            "create:electron_tube",
            "Electron Tube",
            "minecraft:iron_nugget",
            "create:item/electron_tube",
        ),
    ] {
        items.add_item(
            registry,
            &Item {
                id,
                display_name,
                carrier,
                model,
            },
        )?;
    }
    let interaction = INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    for id in [SAND_PAPER, RED_SAND_PAPER] {
        items.item_durability(registry, id, DURABILITY)?;
        interaction.item_use_animation(registry, id, USE_TICKS)?;
    }
    Ok(())
}

pub(crate) fn is_sandpaper(id: &str) -> bool {
    durability(id).is_some()
}

#[cfg(test)]
#[test]
fn released_sandpaper_durabilities() {
    assert_eq!(durability(SAND_PAPER), Some(8));
    assert_eq!(durability(RED_SAND_PAPER), Some(8));
    assert_eq!(
        durability("createaddition:diamond_grit_sandpaper"),
        Some(1024)
    );
    assert_eq!(durability("minecraft:paper"), None);
}

pub(crate) fn durability(id: &str) -> Option<u16> {
    match id {
        SAND_PAPER | RED_SAND_PAPER => Some(DURABILITY),
        "createaddition:diamond_grit_sandpaper" => Some(1024),
        _ => None,
    }
}

/// Use the actual registered item defaults (including addon configuration)
/// for both handheld and automated polishing, not a fixed addon constant.
pub(crate) fn stack_durability(stack: &[u8]) -> Option<i32> {
    let bytes = STACKS.get()?.component(stack, "minecraft:max_damage")?;
    let value: std::collections::HashMap<String, Value> = fastnbt::from_bytes(&bytes).ok()?;
    match value.get("value") {
        Some(Value::Int(max)) if *max > 0 => Some(*max),
        _ => None,
    }
}

pub(crate) fn item_use(context: &mut ItemUse<'_>) -> ItemUseResult {
    if !is_sandpaper(context.item) {
        return ItemUseResult::Pass;
    }
    let saved = context
        .stack
        .data()
        .and_then(|bytes| fastnbt::from_bytes::<Polishing>(&bytes).ok());
    match context.phase {
        ItemUsePhase::Start => {
            if saved.is_some() || select(context) {
                ItemUseResult::Start(USE_TICKS)
            } else {
                ItemUseResult::Handled
            }
        }
        ItemUsePhase::Finish | ItemUsePhase::Release => {
            if let Some(saved) = saved {
                complete(context, saved);
            }
            ItemUseResult::Handled
        }
    }
}

fn select(context: &mut ItemUse<'_>) -> bool {
    let Some(recipes) = processing_recipes::current() else {
        return false;
    };
    let select = |bytes: &[u8]| {
        let item = fastnbt::from_bytes::<Value>(bytes).ok()?;
        if count(&item) < 1 || recipes.find(Process::Polishing, &item).is_none() {
            return None;
        }
        let saved = fastnbt::to_bytes(&Polishing {
            item: with_count(&item, 1),
        })
        .ok()?;
        Some((item, saved))
    };

    if let Some((_, saved)) = context.other_hand.read().as_deref().and_then(select) {
        if !context.stack.set_data(&saved) {
            return false;
        }
        context.other_hand.shrink(1);
        return true;
    }

    let (Some(&entities), Some(&stacks), Some(view)) = (
        ENTITIES.get(),
        STACKS.get(),
        context.player.and_then(|player| player.view()),
    ) else {
        return false;
    };
    let world = context.world;
    let min = context.hit.map(|coordinate| coordinate - 1.0);
    let max = context.hit.map(|coordinate| coordinate + 1.0);
    for id in entities.entities_matching(
        world,
        min,
        max,
        0,
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        let changed = entities.with_entity(world, id, |entity| {
            let Some(position) = entity.view().map(|view| view.position) else {
                return false;
            };
            let distance = position
                .iter()
                .zip(view.position)
                .map(|(&a, b)| (a - b) * (a - b))
                .sum::<f64>();
            if distance > 9.0 {
                return false;
            }
            let Some((item, saved)) = stacks.entity_stack(entity).as_deref().and_then(select)
            else {
                return false;
            };
            let remaining = if count(&item) == 1 {
                Vec::new()
            } else {
                let Ok(bytes) = fastnbt::to_bytes(&with_count(&item, count(&item) - 1)) else {
                    return false;
                };
                bytes
            };
            if !context.stack.set_data(&saved) {
                return false;
            }
            if !stacks.set_entity_stack(entity, &remaining) {
                context.stack.set_data(&[]);
                return false;
            }
            true
        });
        if changed == Some(true) {
            return true;
        }
    }
    false
}

fn complete(context: &mut ItemUse<'_>, saved: Polishing) {
    let output = (context.phase == ItemUsePhase::Finish)
        .then(|| {
            processing_recipes::current()?
                .find(Process::Polishing, &saved.item)?
                .outputs()
                .into_iter()
                .next()
        })
        .flatten();
    let wear = output.is_some() && !context.creative;
    let Some(original) = context.stack.data() else {
        return;
    };
    let Ok(bytes) = fastnbt::to_bytes(output.as_ref().unwrap_or(&saved.item)) else {
        return;
    };
    if !context.stack.set_data(&[]) {
        return;
    }
    if !context.give(&bytes) {
        context.stack.set_data(&original);
        return;
    }
    if wear
        && let Some(durability) = context.stack.read().as_deref().and_then(stack_durability)
        && let Some(updated) = crate::stack_after_damage(&context.stack, durability)
    {
        context.stack.write(&updated);
    }
}
