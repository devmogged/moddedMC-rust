//! Exact saved medieval bag contents and a guarded same-inventory opening.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::Entities,
    interaction::{self, InteractionExtension, ItemUse, ItemUsePhase, ItemUseResult},
    player_transactions::{self, AtomicExchange},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};

pub const ID: &str = "magistuarmory:medieval_bag";
type Tag = HashMap<String, Value>;
static EXCHANGE: OnceLock<AtomicExchange> = OnceLock::new();
struct Opening {
    slot: u32,
    expected: Vec<u8>,
    outputs: Vec<Vec<u8>>,
}
type Pending = HashMap<&'static str, HashMap<i32, Opening>>;
static PENDING: LazyLock<Mutex<Pending>> = LazyLock::new(Mutex::default);

pub fn start() -> Result<(), InterfaceUnavailable> {
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    interaction.require_extension(InteractionExtension::ItemUse)?;
    let _ = EXCHANGE.set(player_transactions::require_atomic_exchange()?);
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_item_use(reg, use_item)?;
    crate::register_equipment(
        reg,
        "medieval_bag",
        "Medieval Bag",
        "paper",
        Tag::from([
            ("minecraft:max_stack_size".into(), Value::Int(1)),
            ("minecraft:container".into(), Value::List(Vec::new())),
            (
                "minecraft:lore".into(),
                Value::List(vec![crate::text("Right click to open")]),
            ),
        ]),
    )
}

pub(crate) fn contents(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let stack: Tag = fastnbt::from_bytes(bytes).ok()?;
    if stack.get("id") != Some(&crate::text(ID)) || stack.get("count") != Some(&Value::Int(1)) {
        return None;
    }
    let Some(Value::Compound(data)) = stack.get("components") else {
        return None;
    };
    let Some(value) = data.get("minecraft:container") else {
        return Some(Vec::new());
    };
    let Value::List(items) = value else {
        return None;
    };
    if items.len() > 256 {
        return None;
    }
    let mut slots = Vec::with_capacity(items.len());
    for entry in items {
        let Value::Compound(entry) = entry else {
            return None;
        };
        let (Some(Value::Int(slot)), Some(Value::Compound(item))) =
            (entry.get("slot"), entry.get("item"))
        else {
            return None;
        };
        if !(0..=255).contains(slot)
            || slots.iter().any(|(previous, _)| previous == slot)
            || !matches!(item.get("id"), Some(Value::String(id)) if id != ID && !id.is_empty())
            || !matches!(item.get("count"), Some(Value::Int(count)) if (1..=99).contains(count))
        {
            return None;
        }
        slots.push((*slot, fastnbt::to_bytes(item).ok()?));
    }
    slots.sort_by_key(|(slot, _)| *slot);
    Some(slots.into_iter().map(|(_, bytes)| bytes).collect())
}

fn use_item(ctx: &mut ItemUse<'_>) -> ItemUseResult {
    if ctx.item != ID {
        return ItemUseResult::Pass;
    }
    if ctx.phase != ItemUsePhase::Start {
        return ItemUseResult::Handled;
    }
    let (Some(player), Some(dimension), Some(expected)) =
        (ctx.player, ctx.world.dimension_id(), ctx.stack.read())
    else {
        return ItemUseResult::Handled;
    };
    let Some(outputs) = contents(&expected) else {
        return ItemUseResult::Handled;
    };
    let slot = if ctx.main_hand {
        let Some(slot) = player.player_selected_slot().filter(|slot| *slot < 9) else {
            return ItemUseResult::Handled;
        };
        slot
    } else {
        40
    };
    // Held use is staged. Defer the complete source-preimage transaction
    // until world tick, after the native hand borrow is released.
    if let Ok(mut pending) = PENDING.lock() {
        pending
            .entry(dimension)
            .or_default()
            .entry(player.id())
            .or_insert(Opening {
                slot,
                expected,
                outputs,
            });
    }
    ItemUseResult::Handled
}

pub fn tick(world: World<'_>, entities: Entities) {
    let (Some(exchange), Some(dimension)) = (EXCHANGE.get(), world.dimension_id()) else {
        return;
    };
    let requests = PENDING
        .lock()
        .ok()
        .and_then(|mut pending| pending.remove(dimension))
        .unwrap_or_default();
    for (id, request) in requests {
        entities.with_entity(world, id, |player| {
            if request.slot == 40 || player.player_selected_slot() == Some(request.slot) {
                // Full inventory or stale source fails without consuming anything.
                exchange.exchange(
                    world,
                    player,
                    request.slot,
                    &request.expected,
                    &request.outputs,
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bag_contents_reject_duplicate_slots_and_preserve_order() {
        let entry = |slot, id| {
            crate::map([
                ("slot", Value::Int(slot)),
                (
                    "item",
                    crate::map([("id", crate::text(id)), ("count", Value::Int(1))]),
                ),
            ])
        };
        let bag = |items| {
            fastnbt::to_bytes(&crate::map([
                ("id", crate::text(ID)),
                ("count", Value::Int(1)),
                (
                    "components",
                    crate::map([("minecraft:container", Value::List(items))]),
                ),
            ]))
            .unwrap()
        };
        let items = contents(&bag(vec![
            entry(3, "minecraft:stone"),
            entry(1, "minecraft:dirt"),
        ]))
        .unwrap();
        let first: Tag = fastnbt::from_bytes(&items[0]).unwrap();
        assert_eq!(first["id"], crate::text("minecraft:dirt"));
        assert!(
            contents(&bag(vec![
                entry(1, "minecraft:stone"),
                entry(1, "minecraft:dirt")
            ]))
            .is_none()
        );
        assert!(contents(&bag(vec![entry(0, ID)])).is_none());
    }
}
