//! Inventory-wide cartridge loading through the staged item-use journal.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    entities::{self, EntitiesExtension, Entity},
    interaction::{ItemUse, ItemUseStagePhase},
    player_transactions::{
        self, ArchiveEdit, ArchiveTransfers, EquippedArchiveTransactions, SlotEdit,
    },
    saved_data::{self, Key, SavedData},
};

use crate::{CARTRIDGE, stack_id};

#[derive(Clone, Copy)]
struct Host {
    saved: SavedData,
    archive: ArchiveTransfers,
    transactions: EquippedArchiveTransactions,
}

static HOST: OnceLock<Host> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static CARTRIDGE_COMMIT: Mutex<()> = Mutex::new(());

pub fn start() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::PlayerInventory)?;
    entities.require_extension(EntitiesExtension::PlayerFlight)?;
    let _ = HOST.set(Host {
        saved: saved_data::require()?,
        archive: player_transactions::require_archive_transfers()?,
        transactions: player_transactions::require_equipped_archive_transactions()?
            .require_item_use()?,
    });
    Ok(())
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    let key = host.saved.register(registry, "cartridges_consumed")?;
    KEY.set(key).map_err(|_| RegistrationError::DuplicateId)
}

pub struct Cartridge {
    selected: u32,
    slot: u32,
    before: Vec<u8>,
    after: Vec<u8>,
}

/// Source priority: offhand, main hand, then physical inventory order.
/// The borrowed gun occupies one of those hands; inspect the other hand
/// directly and avoid reading its staged slot from the live inventory.
pub fn find(ctx: &ItemUse<'_, ItemUseStagePhase>, player: Entity<'_>) -> Option<Cartridge> {
    let selected = player.player_selected_slot().filter(|slot| *slot < 9)?;
    let other_slot = if ctx.main_hand { 40 } else { selected };
    let slots = std::iter::once(other_slot).chain((0..40).filter(|slot| *slot != selected));
    for slot in slots {
        let before = if slot == other_slot {
            ctx.other_hand.read()
        } else {
            player.player_inventory_stack(slot)
        };
        let Some(before) = before else { continue };
        if let Some(after) = spend_one(&before) {
            return Some(Cartridge {
                selected,
                slot,
                before,
                after,
            });
        }
    }
    None
}

fn spend_one(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut value: Value = fastnbt::from_bytes(bytes).ok()?;
    if stack_id(&value).as_deref() != Some(CARTRIDGE) {
        return None;
    }
    let Value::Compound(root) = &mut value else {
        return None;
    };
    let Value::Int(count) = root.get_mut("count")? else {
        return None;
    };
    match *count {
        1 => Some(Vec::new()),
        2..=64 => {
            *count -= 1;
            fastnbt::to_bytes(&value).ok()
        }
        _ => None,
    }
}

fn gun_data(bytes: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let mut value: Value = fastnbt::from_bytes(bytes).ok()?;
    let Value::Compound(root) = &mut value else {
        return None;
    };
    let Value::Compound(components) = root
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    custom.insert(
        "moddedmc:data".into(),
        Value::ByteArray(ByteArray::new(
            data.iter().map(|b| b.cast_signed()).collect(),
        )),
    );
    fastnbt::to_bytes(&value).ok()
}

/// One durable decision consumes the cartridge, advances the borrowed gun
/// and records the cumulative number of cartridges spent on reloads. The
/// archive is the journal's accounting participant; it never stores ammo.
pub fn commit(
    ctx: &ItemUse<'_, ItemUseStagePhase>,
    player: Entity<'_>,
    cartridge: &Cartridge,
    data: &[u8],
) -> bool {
    let (Some(host), Some(&key), Some(before)) = (HOST.get(), KEY.get(), ctx.stack.read()) else {
        return false;
    };
    let Some(after) = gun_data(&before, data) else {
        return false;
    };
    // Parallel player ticks share the same archive counter.
    let Ok(_commit) = CARTRIDGE_COMMIT.lock() else {
        return false;
    };
    let Some(expected) = host.archive.read(ctx.world, key) else {
        return false;
    };
    let consumed = match expected.as_deref() {
        None => 0,
        Some(bytes) => {
            let Ok(bytes) = <[u8; 8]>::try_from(bytes) else {
                return false;
            };
            u64::from_le_bytes(bytes)
        }
    };
    let Some(next) = consumed.checked_add(1) else {
        return false;
    };
    let gun_slot = if ctx.main_hand {
        cartridge.selected
    } else {
        40
    };
    let edits = [
        SlotEdit {
            slot: gun_slot,
            expected: &before,
            replacement: &after,
        },
        SlotEdit {
            slot: cartridge.slot,
            expected: &cartridge.before,
            replacement: &cartridge.after,
        },
    ];
    host.transactions.compare_item_use(
        ctx.world,
        player,
        ArchiveEdit {
            key,
            expected: expected.as_deref(),
            replacement: &next.to_le_bytes(),
            slots: &edits,
            selected: Some(cartridge.selected as u8),
            selected_after: None,
            cursor: None,
            item: None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debit_preserves_components_and_consumes_last_cartridge() {
        let mut stack = HashMap::from([
            ("id".into(), Value::String(CARTRIDGE.into())),
            ("count".into(), Value::Int(2)),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([("example".into(), Value::Int(7))])),
                )])),
            ),
        ]);
        let before = fastnbt::to_bytes(&stack).unwrap();
        stack.insert("count".into(), Value::Int(1));
        let after = spend_one(&before).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<Value>(&after).unwrap(),
            Value::Compound(stack)
        );
        assert_eq!(spend_one(&after), Some(Vec::new()));
        assert_eq!(spend_one(&[]), None);
    }
}
