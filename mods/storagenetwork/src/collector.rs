//! Collector remote's pickup route. The ground stack and receiving slot are
//! participants in the host journal, so a failed insert never consumes the drop.
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::SOUND_PLAYERS,
    containers::{self, GroundInsert},
    content::World,
    effects::{self, Effects},
    entities::Entity,
    player_actions::{self, ACTION_PRESSED, PlayerActions},
    player_transactions::{self, ArchiveTransfers, InventorySnapshot, SlotEdit, TransferHooks},
};
use std::collections::HashMap;

use crate::{OPERATIONS, RUNTIME, stack::Stack, topology::Role};

const ID: &str = "storagenetwork:collector_remote";
const TOGGLE: &str = "storagenetwork:collector_toggle";

#[derive(Clone, Copy)]
pub(crate) struct Hooks {
    pickup: TransferHooks,
    inventory: ArchiveTransfers,
    ground: GroundInsert,
    effects: Effects,
    actions: PlayerActions,
}

impl Hooks {
    pub fn require() -> Result<Self, InterfaceUnavailable> {
        let effects = effects::require()?;
        effects.require_player_sound()?;
        Ok(Self {
            pickup: player_transactions::require_transfer_hooks()?,
            inventory: player_transactions::require_archive_transfers()?,
            ground: containers::require_ground_insert()?,
            effects,
            actions: player_actions::require()?,
        })
    }

    pub fn register(self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        self.pickup.on_pickup(registry, pickup)?;
        self.actions.add(
            registry,
            TOGGLE,
            "key.storagenetwork.collector_toggle",
            "key.keyboard.delete",
            ACTION_PRESSED,
            toggle,
        )
    }
}

/// The release checks the selected hand first, then the other inventory slots
/// and offhand. A disabled first matching remote must not silently select a
/// second remote. Unbound remotes are skipped; malformed bindings fail closed.
/// Curios and ender chest lookup require their separate inventory interfaces.
fn remote(snapshot: &InventorySnapshot) -> Option<(usize, Stack, Vec<u8>)> {
    let selected = usize::from(snapshot.selected);
    let order = std::iter::once(selected).chain((0..41).filter(|&slot| slot != selected));
    for slot in order {
        let Some(item) = snapshot.slots.get(slot).and_then(|raw| Stack::parse(raw)) else {
            continue;
        };
        if item.id != ID {
            continue;
        }
        let Some(Value::Compound(components)) = item.key.get("components") else {
            continue;
        };
        let Some(Value::Compound(custom)) = components.get("minecraft:custom_data") else {
            continue;
        };
        let Some(Value::ByteArray(raw)) = custom.get("moddedmc:data") else {
            return None;
        };
        let data = raw.iter().map(|&b| b as u8).collect();
        return Some((slot, item, data));
    }
    None
}

fn binding(snapshot: &InventorySnapshot) -> Option<(String, Pos)> {
    let (_, _, data) = remote(snapshot)?;
    let fields: HashMap<String, Value> = fastnbt::from_bytes(&data).ok()?;
    if !enabled(&fields)? {
        return None;
    }
    crate::decode_binding(&data)
}

fn enabled(fields: &HashMap<String, Value>) -> Option<bool> {
    match fields.get("Enabled") {
        None | Some(Value::Byte(1)) => Some(true),
        Some(Value::Byte(0)) => Some(false),
        _ => None,
    }
}

fn toggle(world: World<'_>, player: Entity<'_>, action: &str, phase: u8) {
    if action != TOGGLE || phase != ACTION_PRESSED {
        return;
    }
    let toggle = || {
        let _guard = OPERATIONS.try_lock().ok()?;
        let snapshot = crate::EARLY.get()?.collector.inventory.snapshot(player)?;
        let (slot, mut item, data) = remote(&snapshot)?;
        crate::decode_binding(&data)?;
        let mut fields: HashMap<String, Value> = fastnbt::from_bytes(&data).ok()?;
        let enabled = !enabled(&fields)?;
        fields.insert("Enabled".into(), Value::Byte(i8::from(enabled)));
        let data = ByteArray::new(
            fastnbt::to_bytes(&fields)
                .ok()?
                .into_iter()
                .map(|b| b as i8)
                .collect(),
        );
        let Value::Compound(components) = item.key.get_mut("components")? else {
            return None;
        };
        let Value::Compound(custom) = components.get_mut("minecraft:custom_data")? else {
            return None;
        };
        custom.insert("moddedmc:data".into(), Value::ByteArray(data));
        let replacement = item.with_count(item.count)?;
        let ok = player_transactions::require().ok()?.compare(
            world,
            player,
            &[SlotEdit {
                slot: u32::try_from(slot).ok()?,
                expected: snapshot.slots.get(slot)?,
                replacement: &replacement,
            }],
            None,
        );
        if ok {
            player.as_player()?.action_bar(if enabled {
                "Collector Remote enabled"
            } else {
                "Collector Remote disabled"
            });
        }
        Some(())
    };
    let _ = toggle();
}

/// Check the complete simulated remainder, preserving item components. The
/// journal independently verifies the source and receiver preimages and the
/// actual sided acceptance, so simulation cannot authorize an incorrect move.
fn accepted(item: &Stack, remainder: &[u8]) -> Option<u32> {
    if remainder.is_empty() {
        return Some(item.count);
    }
    let rest = Stack::parse(remainder)?;
    if !item.same_item(&rest) {
        return None;
    }
    item.count.checked_sub(rest.count)
}

fn pickup(world: World<'_>, player: Entity<'_>, entity: Entity<'_>, raw: &[u8]) -> bool {
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    let Some(early) = crate::EARLY.get() else {
        return false;
    };
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return false;
    };
    let hooks = early.collector;
    let Some((dimension, root)) = hooks.inventory.snapshot(player).as_ref().and_then(binding)
    else {
        return false;
    };
    if world.dimension_id() != Some(dimension.as_str()) {
        return false;
    }
    if !crate::is_entry_point(api, world, root, true) {
        return false;
    }
    let Ok(net) = crate::graph(api, world, root) else {
        return false;
    };
    let Some(mut item) = Stack::parse(raw) else {
        return false;
    };
    let mut moved = false;
    let mut visited = 0usize;
    for endpoint in net.endpoints.iter().filter(|e| e.role == Role::Link) {
        if net
            .filters
            .get(&endpoint.cable)
            .is_some_and(|f| !f.allows(&item))
        {
            continue;
        }
        let Some(container) = api.containers.at(world, endpoint.target, endpoint.face) else {
            continue;
        };
        let Some(slots) = container.slots() else {
            continue;
        };
        visited = visited.saturating_add(slots as usize);
        if visited > crate::inventory::MAX_SLOTS {
            break;
        }
        // Match the stacked-insert order: existing compatible stacks before empty slots.
        for empty in [false, true] {
            for slot in 0..slots {
                let receiver = container.stack(slot);
                if receiver.is_none() != empty {
                    continue;
                }
                let Some(amount) = container
                    .insert(slot, &item.raw, true)
                    .and_then(|remainder| accepted(&item, &remainder))
                else {
                    continue;
                };
                if amount == 0 {
                    continue;
                }
                if !hooks.ground.native(
                    world,
                    (endpoint.target, endpoint.face, slot),
                    entity,
                    &item.raw,
                    receiver.as_deref().unwrap_or_default(),
                    amount,
                ) {
                    continue;
                }
                moved = true;
                crate::comparator::mark(world, net.root);
                if amount == item.count {
                    if let Some(view) = player.view() {
                        hooks.effects.play_player_sound(
                            player,
                            view.position,
                            "minecraft:entity.item.pickup",
                            SOUND_PLAYERS,
                            0.2,
                            1.0,
                        );
                    }
                    return true;
                }
                // The entity's canonical preimage must be read again after each
                // successful partial commit; synthesizing NBT is not an exact CAS.
                let Some(next) = api
                    .stacks
                    .entity_stack(entity)
                    .as_deref()
                    .and_then(Stack::parse)
                else {
                    return true;
                };
                if !item.same_item(&next) || next.count != item.count - amount {
                    return true;
                }
                item = next;
            }
        }
    }
    // With a partial commit the host suppresses native insertion this contact;
    // a later ordinary pickup can accept any remaining item when storage is full.
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(site: Pos, enabled: Option<i8>) -> Vec<u8> {
        let mut fields: HashMap<String, Value> =
            fastnbt::from_bytes(&crate::encode_binding(None, "minecraft:overworld", site).unwrap())
                .unwrap();
        if let Some(enabled) = enabled {
            fields.insert("Enabled".into(), Value::Byte(enabled));
        }
        let data = fastnbt::ByteArray::new(
            fastnbt::to_bytes(&fields)
                .unwrap()
                .into_iter()
                .map(|b| b as i8)
                .collect(),
        );
        fastnbt::to_bytes(&fastnbt::nbt!({"id": ID, "count": 1i32, "components": {"minecraft:custom_data": {"moddedmc:data": data}}})).unwrap()
    }

    #[test]
    fn selected_remote_has_priority_and_disabled_first_does_not_fall_through() {
        let a = Pos { x: 1, y: 2, z: 3 };
        let b = Pos { x: 4, y: 5, z: 6 };
        let mut slots = vec![vec![]; 41];
        slots[0] = remote(a, None);
        slots[3] = remote(b, None);
        let mut snap = InventorySnapshot {
            slots,
            selected: 3,
            cursor: vec![],
        };
        assert_eq!(binding(&snap), Some(("minecraft:overworld".into(), b)));
        snap.slots[3] = remote(b, Some(0));
        assert_eq!(binding(&snap), None);
        snap.slots[3].clear();
        assert_eq!(binding(&snap), Some(("minecraft:overworld".into(), a)));
        snap.slots[0].clear();
        snap.slots[40] = remote(b, Some(1));
        assert_eq!(binding(&snap), Some(("minecraft:overworld".into(), b)));
    }

    #[test]
    fn simulated_remainder_cannot_change_identity_or_increase_count() {
        let stack = |id: &str, count| {
            fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": count})).unwrap()
        };
        let item = Stack::parse(&stack("minecraft:diamond", 10i32)).unwrap();
        assert_eq!(accepted(&item, &[]), Some(10));
        assert_eq!(accepted(&item, &stack("minecraft:diamond", 3i32)), Some(7));
        assert_eq!(accepted(&item, &stack("minecraft:diamond", 11i32)), None);
        assert_eq!(accepted(&item, &stack("minecraft:emerald", 3i32)), None);
    }
}
