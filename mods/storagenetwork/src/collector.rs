//! Collector remote's pickup route. The ground stack and receiving slot are
//! participants in the host journal, so a failed insert never consumes the drop.
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::SOUND_PLAYERS,
    containers,
    content::World,
    effects::{self, Effects},
    entities::Entity,
    mobs::{self, Mobs},
    player_actions::{self, ACTION_PRESSED, PlayerActions},
    player_transactions::{self, ArchiveTransfers, InventorySnapshot, SlotEdit, TransferHooks},
    services::curios,
};
use std::{cell::Cell, collections::HashMap};

use crate::{OPERATIONS, RUNTIME, inventory, stack::Stack};

const ID: &str = "storagenetwork:collector_remote";
const TOGGLE: &str = "storagenetwork:collector_toggle";
const REMOTE: &str = "storagenetwork:remote";
/// The Curios slot type Storage Network tags its remotes for.
const CHARM: &str = "charm";
/// RemoteHelpers.searchAndOpen tries these in order.
const KEYBIND_REMOTES: [&str; 3] = [
    "storagenetwork:crafting_remote",
    "storagenetwork:inventory_remote",
    "storagenetwork:expanded_remote",
];

#[derive(Clone, Copy)]
pub(crate) struct Hooks {
    pickup: TransferHooks,
    inventory: ArchiveTransfers,
    effects: Effects,
    actions: PlayerActions,
    mobs: Mobs,
}

impl Hooks {
    pub fn require() -> Result<Self, InterfaceUnavailable> {
        let effects = effects::require()?;
        effects.require_player_sound()?;
        Ok(Self {
            pickup: player_transactions::require_transfer_hooks()?,
            inventory: player_transactions::require_archive_transfers()?,
            effects,
            actions: player_actions::require()?,
            mobs: mobs::require()?,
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
            action,
        )?;
        self.actions.add(
            registry,
            REMOTE,
            "key.storagenetwork.remote",
            "key.keyboard.i",
            ACTION_PRESSED,
            action,
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Held {
    Slot(usize),
    Worn(u32),
}

impl Held {
    pub fn read(self, world: World<'_>, player: Entity<'_>) -> Option<Stack> {
        let raw = match self {
            Self::Slot(slot) => player.player_inventory_stack(u32::try_from(slot).ok()?)?,
            Self::Worn(index) => {
                worn(&crate::EARLY.get()?.collector, world, player)
                    .into_iter()
                    .find(|(i, _)| *i == index)?
                    .1
            }
        };
        Stack::parse(&raw)
    }

    pub fn replace(
        self,
        world: World<'_>,
        player: Entity<'_>,
        expected: &[u8],
        replacement: &[u8],
    ) -> Option<bool> {
        Some(match self {
            Self::Slot(slot) => player_transactions::require().ok()?.compare(
                world,
                player,
                &[SlotEdit {
                    slot: u32::try_from(slot).ok()?,
                    expected,
                    replacement,
                }],
                None,
            ),
            Self::Worn(index) => curios::lookup()?.replace(
                world,
                &crate::EARLY.get()?.collector.mobs.uuid(player)?,
                CHARM,
                index,
                expected,
                replacement,
            ),
        })
    }
}

struct Found {
    held: Held,
    raw: Vec<u8>,
    item: Stack,
    data: Vec<u8>,
}

enum Check {
    Skip,
    Malformed,
    Bound(Stack, Vec<u8>),
}

/// Unbound remotes are skipped; malformed bindings fail closed.
fn check(raw: &[u8], id: &str) -> Check {
    let Some(item) = Stack::parse(raw) else {
        return Check::Skip;
    };
    if item.id != id {
        return Check::Skip;
    }
    let Some(Value::Compound(components)) = item.key.get("components") else {
        return Check::Skip;
    };
    let Some(Value::Compound(custom)) = components.get("minecraft:custom_data") else {
        return Check::Skip;
    };
    let Some(Value::ByteArray(data)) = custom.get("moddedmc:data") else {
        return Check::Malformed;
    };
    let data = data.iter().map(|&b| b as u8).collect();
    Check::Bound(item, data)
}

/// UtilInventory.getCurioRemote: the selected hand, then worn Curios charms, then the other
/// inventory slots and offhand. A disabled first match must not silently select a second
/// remote. For Collector, the release checks only the first matching Curio, even when
/// that item has no binding. The ender chest step is not ported because the host has no
/// ender chest interface. Other remote menus retain their existing selection.
fn find(snapshot: &InventorySnapshot, worn: &[(u32, Vec<u8>)], id: &str) -> Option<Found> {
    let selected = usize::from(snapshot.selected);
    let slot = |slot: usize| {
        let raw = snapshot.slots.get(slot)?;
        Some((Held::Slot(slot), raw.clone()))
    };
    let worn = worn
        .iter()
        .filter(|(_, raw)| id != ID || Stack::parse(raw).is_some_and(|item| item.id == id))
        .take(if id == ID { 1 } else { worn.len() })
        .map(|(index, raw)| (Held::Worn(*index), raw.clone()));
    let order = slot(selected)
        .into_iter()
        .chain(worn)
        .chain((0..41).filter(|&s| s != selected).filter_map(slot));
    for (held, raw) in order {
        match check(&raw, id) {
            Check::Skip => {}
            Check::Malformed => return None,
            Check::Bound(item, data) => {
                return Some(Found {
                    held,
                    raw,
                    item,
                    data,
                });
            }
        }
    }
    None
}

/// Worn charm stacks; empty when Curios is not installed.
fn worn(hooks: &Hooks, world: World<'_>, player: Entity<'_>) -> Vec<(u32, Vec<u8>)> {
    curios::lookup()
        .zip(hooks.mobs.uuid(player))
        .map(|(table, uuid)| table.equipped(world, &uuid, CHARM))
        .unwrap_or_default()
}

fn binding(snapshot: &InventorySnapshot, worn: &[(u32, Vec<u8>)]) -> Option<(String, Pos)> {
    let found = find(snapshot, worn, ID)?;
    let fields: HashMap<String, Value> = fastnbt::from_bytes(&found.data).ok()?;
    if !enabled(&fields)? {
        return None;
    }
    crate::decode_binding(&found.data)
}

fn enabled(fields: &HashMap<String, Value>) -> Option<bool> {
    match fields.get("Enabled") {
        None | Some(Value::Byte(1)) => Some(true),
        Some(Value::Byte(0)) => Some(false),
        _ => None,
    }
}

/// The player actions interface takes one callback per mod.
fn action(world: World<'_>, player: Entity<'_>, action: &str, phase: u8) {
    if phase != ACTION_PRESSED {
        return;
    }
    match action {
        TOGGLE => toggle(world, player),
        REMOTE => open(world, player),
        _ => {}
    }
}

fn toggle(world: World<'_>, player: Entity<'_>) {
    let toggle = || {
        let _guard = OPERATIONS.try_lock().ok()?;
        let hooks = &crate::EARLY.get()?.collector;
        let snapshot = hooks.inventory.snapshot(player)?;
        let Found {
            held,
            raw,
            mut item,
            data,
        } = find(&snapshot, &worn(hooks, world, player), ID)?;
        crate::decode_binding(&data)?;
        let mut fields: HashMap<String, Value> = fastnbt::from_bytes(&data).ok()?;
        let previous = crate::remote::tooltip_lines(&item.id, Some(&item));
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
        crate::remote::refresh_tooltip(&mut item, &previous)?;
        let replacement = item.with_count(item.count)?;
        let ok = held.replace(world, player, &raw, &replacement)?;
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
    let Some((dimension, root)) = hooks
        .inventory
        .snapshot(player)
        .and_then(|snapshot| binding(&snapshot, &worn(&hooks, world, player)))
    else {
        return false;
    };
    let Some(item) = Stack::parse(raw) else {
        return false;
    };
    // The additive provider route only applies when the actual pickup is at
    // the bound Root's world. Other loaded roots keep existing V1 behavior.
    let linked = containers::require_linked_pickup_provider()
        .ok()
        .filter(|_| world.dimension_id() == Some(dimension.as_str()));
    let moved = crate::with_remote_graph(api, &dimension, root, linked.is_some(), |master, net| {
        let expected = Cell::new(Some(raw.to_vec()));
        let settle = |remaining: u32, pay: &mut dyn FnMut(&[u8]) -> u32| {
            let Some(current) = expected.take() else {
                return 0;
            };
            let paid = pay(&current);
            expected.set(match paid {
                0 => Some(current),
                paid if paid < remaining => api.stacks.entity_stack(entity).filter(|raw| {
                    Stack::parse(raw)
                        .is_some_and(|next| next.count == remaining - paid && next.same_item(&item))
                }),
                _ => None,
            });
            paid
        };
        let collect_live =
            |storage: World<'_>, credit: inventory::Credit<'_>, _: &[u8], remaining| {
                let amount = credit.count();
                let mut credit = Some(credit.destination());
                settle(remaining, &mut |current| {
                    if credit.take().is_some_and(|target| {
                        api.remote_items
                            .collect(world, entity, current, amount, storage, target)
                    }) {
                        amount
                    } else {
                        0
                    }
                }) != 0
            };
        let store = crate::live(api, master);
        let moved = if let Some(linked) = linked {
            inventory::pickup_deposit(
                &store,
                net,
                &item,
                |remote, endpoint, before, limit, remaining| {
                    let Some(route) =
                        inventory::registered::FarRoute::read(master, remote, net, endpoint)
                            .filter(|route| route.allows_pickup(&item))
                    else {
                        return 0;
                    };
                    let provider =
                        inventory::registered::snapshot_cell(remote, endpoint.endpoint, &before);
                    settle(remaining, &mut |current| {
                        linked.collect(
                            world,
                            entity,
                            current,
                            limit,
                            provider,
                            &[route.local_guard()],
                            &route.remote_guards(),
                        )
                    })
                },
                collect_live,
            )
        } else {
            inventory::deposit(&store, net, &item, item.count, collect_live)
        };
        if moved != 0 {
            crate::comparator::mark_root(&net.root);
        }
        Some(moved)
    })
    .unwrap_or_default();
    if moved == item.count
        && let Some(view) = player.view()
    {
        hooks.effects.play_player_sound(
            player,
            view.position,
            "minecraft:entity.item.pickup",
            SOUND_PLAYERS,
            0.2,
            1.0,
        );
    }
    // Do not let native pickup spend the original stack after a partial commit.
    moved != 0
}

/// KeybindCurioMessage: open the first bound remote menu the player carries or wears.
fn open(world: World<'_>, player: Entity<'_>) {
    let Some(hooks) = crate::EARLY.get().map(|early| &early.collector) else {
        return;
    };
    let (Some(snapshot), Some(user)) = (hooks.inventory.snapshot(player), player.as_player())
    else {
        return;
    };
    let worn = worn(hooks, world, player);
    if let Some(found) = KEYBIND_REMOTES
        .iter()
        .find_map(|id| find(&snapshot, &worn, id))
    {
        crate::open_remote(&user, world, found.held, &found.item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(id: &str, target: Option<Pos>, enabled: bool) -> Option<Vec<u8>> {
        let mut components = HashMap::new();
        if let Some(target) = target {
            let encoded = crate::encode_binding(None, "minecraft:overworld", target)?;
            let mut saved: HashMap<String, Value> = fastnbt::from_bytes(&encoded).ok()?;
            saved.insert("Enabled".into(), Value::Byte(i8::from(enabled)));
            let encoded = fastnbt::to_bytes(&saved).ok()?;
            components.insert(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([(
                    "moddedmc:data".into(),
                    Value::ByteArray(ByteArray::new(
                        encoded.into_iter().map(|byte| byte as i8).collect(),
                    )),
                )])),
            );
        }
        fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String(id.into())),
            ("count", Value::Int(1)),
            ("components", Value::Compound(components)),
        ]))
        .ok()
    }

    #[test]
    fn collector_only_considers_the_first_matching_worn_item() -> Result<(), &'static str> {
        let a = Pos { x: 1, y: 80, z: 3 };
        let b = Pos { x: 4, y: 80, z: 5 };
        let blank = remote(ID, None, true).ok_or("blank")?;
        let bound_a = remote(ID, Some(a), true).ok_or("worn")?;
        let bound_b = remote(ID, Some(b), true).ok_or("carried")?;
        let mut slots = vec![Vec::new(); 41];
        slots[3] = bound_b;
        let mut snapshot = InventorySnapshot {
            slots,
            selected: 8,
            cursor: Vec::new(),
        };
        let worn = [(0, blank), (1, bound_a)];
        assert!(matches!(
            find(&snapshot, &worn, ID).ok_or("fallback")?.held,
            Held::Slot(3)
        ));
        assert_eq!(
            binding(&snapshot, &worn),
            Some(("minecraft:overworld".into(), b))
        );
        assert_eq!(
            binding(&snapshot, &worn[1..]),
            Some(("minecraft:overworld".into(), a))
        );

        snapshot.selected = 3;
        assert_eq!(
            binding(&snapshot, &worn[1..]),
            Some(("minecraft:overworld".into(), b))
        );
        snapshot.selected = 8;
        let disabled = remote(ID, Some(a), false).ok_or("disabled")?;
        assert!(binding(&snapshot, &[(0, disabled), worn[1].clone()]).is_none());

        let menu = "storagenetwork:inventory_remote";
        let others = [
            (0, remote(menu, None, true).ok_or("blank menu")?),
            (1, remote(menu, Some(a), true).ok_or("bound menu")?),
        ];
        assert!(matches!(
            find(&snapshot, &others, menu).ok_or("old menu")?.held,
            Held::Worn(1)
        ));
        Ok(())
    }
}
