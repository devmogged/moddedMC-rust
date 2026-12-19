//! Journal native result delivery against the exact menu, carrier, and player image.

use super::*;
use moddedmc_api::{
    Pos,
    content::EntitySnapshot,
    player_transactions::{ArchiveEdit, CellEdit, InventorySnapshot, StackEdit},
};
use processing::{OutputTarget, RecipeOutput};

pub(super) struct Delivery {
    target: OutputTarget,
    guest: Option<(Context, Owner)>,
    transaction: Option<Transfer>,
    player_items: Vec<Stack>,
    cursor: Stack,
}

struct Transfer {
    expected: Vec<u8>,
    key: Key,
    snapshot: InventorySnapshot,
    cell: Option<(Pos, EntitySnapshot)>,
}

impl Delivery {
    pub(super) fn prepare(
        world: World<'_>,
        entity: Entity<'_>,
        context: Context,
        store: &mut Store,
        target: OutputTarget,
        snapshot_required: bool,
    ) -> Result<Self, &'static str> {
        let guest = context.guest_holder.map(|holder| (context, holder));
        if guest.is_some_and(|(ctx, holder)| {
            !ctx.owner.matches(entity) || !guest_write_allowed(world, entity, ctx, holder)
        }) {
            return Err("Worn backpack is no longer shared with this player.");
        }
        let mut result = Self {
            target,
            guest,
            transaction: None,
            player_items: Vec::new(),
            cursor: None,
        };
        if matches!(target, OutputTarget::Backpack) && !snapshot_required {
            return Ok(result);
        }
        let unavailable = "Recipe storage or player inventory is unavailable.";
        let invalid_carrier = "Backpack carrier changed, is missing, or is duplicated.";
        let host = HOST.get().ok_or(unavailable)?;
        let key = *KEY.get().ok_or(unavailable)?;
        let expected = host
            .transfers
            .read(world, key)
            .flatten()
            .ok_or(unavailable)?;
        *store = Store::decode(&expected).ok_or(unavailable)?;
        if let Some(message) = store.context_lockout(context) {
            return Err(message);
        }
        let snapshot = host.transfers.snapshot(entity).ok_or(unavailable)?;
        let player = entity.as_player().ok_or(unavailable)?;
        let kind = *KIND.get().ok_or(unavailable)?;
        if host.cursor.get(&player, kind, context.menu).as_deref() != Some(&snapshot.cursor) {
            return Err("Backpack recipe menu or cursor changed.");
        }
        let (root, tier) = context.root();
        let has_id = |raw: &[u8], id: u64| stack_bag(raw).is_some_and(|(other, _)| other == id);
        if has_id(&snapshot.cursor, root)
            || (context.parent.is_some()
                && snapshot
                    .slots
                    .iter()
                    .chain([&snapshot.cursor])
                    .any(|raw| has_id(raw, context.bag)))
        {
            return Err(invalid_carrier);
        }
        let cell = if let Some(session) = context.placed {
            if snapshot.slots.iter().any(|raw| has_id(raw, root)) {
                return Err(invalid_carrier);
            }
            let cell =
                placed_transfer::live_carrier_snapshot(world, store, root, tier, session.position)
                    .filter(|cell| {
                        cell.state == session.state && cell.incarnation == session.incarnation
                    })
                    .ok_or(invalid_carrier)?;
            let [x, y, z] = session.position;
            Some((Pos { x, y, z }, cell))
        } else {
            // A consenting guest pays from their own fenced inventory; the bag
            // itself must remain on its actual wearer, never on the payer.
            let valid = if guest.is_some() {
                !snapshot.slots.iter().any(|raw| has_id(raw, root))
            } else {
                worn::unique(world, entity, &snapshot.slots, root, tier)
            };
            if !valid {
                return Err(invalid_carrier);
            }
            None
        };
        result.player_items = snapshot
            .slots
            .iter()
            .take(36)
            .map(|raw| (!raw.is_empty()).then(|| raw.clone()))
            .collect();
        result.cursor = (!snapshot.cursor.is_empty()).then(|| snapshot.cursor.clone());
        result.transaction = Some(Transfer {
            expected,
            key,
            snapshot,
            cell,
        });
        Ok(result)
    }

    pub(super) fn output(&mut self) -> RecipeOutput<'_> {
        RecipeOutput {
            target: self.target,
            inventory: &mut self.player_items,
            cursor: &mut self.cursor,
        }
    }

    /// True means the caller still owns the archive-only write.
    pub(super) fn commit(
        self,
        world: World<'_>,
        entity: Entity<'_>,
        store: &Store,
    ) -> Result<bool, &'static str> {
        self.settle(world, entity, store, None)
    }

    pub(super) fn settle(
        self,
        world: World<'_>,
        entity: Entity<'_>,
        store: &Store,
        levels: Option<i32>,
    ) -> Result<bool, &'static str> {
        if self.guest.is_some_and(|(ctx, holder)| {
            !ctx.owner.matches(entity)
                || !active(ctx)
                || !guest_write_allowed(world, entity, ctx, holder)
        }) {
            return Err("Worn backpack is no longer shared with this player.");
        }
        let Some(tx) = self.transaction else {
            return Ok(true);
        };
        let rejected = "Recipe transfer failed: inventory, cursor or storage changed.";
        let host = HOST.get().ok_or(rejected)?;
        let after = store.encode().ok_or(rejected)?;
        let slots: Vec<_> = tx
            .snapshot
            .slots
            .iter()
            .enumerate()
            .map(|(index, before)| SlotEdit {
                slot: index as u32,
                expected: before,
                replacement: self
                    .player_items
                    .get(index)
                    .map_or(before, |raw| raw.as_deref().unwrap_or_default()),
            })
            .collect();
        let edit = ArchiveEdit {
            key: tx.key,
            expected: Some(&tx.expected),
            replacement: &after,
            slots: &slots,
            selected: Some(tx.snapshot.selected),
            selected_after: None,
            cursor: Some(StackEdit {
                expected: &tx.snapshot.cursor,
                replacement: self.cursor.as_deref().unwrap_or_default(),
            }),
            item: None,
        };
        let cell = tx.cell.as_ref().map(|(position, cell)| CellEdit {
            position: *position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: Some(&cell.nbt),
            replacement_state: cell.state,
            replacement: Some(&cell.nbt),
        });
        let committed = if let Some(levels) = levels {
            player_transactions::require_archive_level_transfers()
                .map_err(|_| "Journaled anvil service is unavailable.")?
                .compare(world, entity, edit, cell, levels)
        } else if let Some(cell) = cell {
            player_transactions::require_archive_cell_transfers()
                .map_err(|_| rejected)?
                .compare(world, entity, edit, cell)
        } else {
            host.transfers.compare(world, entity, edit)
        };
        committed.then_some(false).ok_or(rejected)
    }
}

pub(super) fn target(quick_move: bool) -> OutputTarget {
    if inventory_menu::require_result_actions().is_err() {
        OutputTarget::Backpack
    } else if quick_move {
        OutputTarget::Inventory
    } else {
        OutputTarget::Cursor
    }
}
