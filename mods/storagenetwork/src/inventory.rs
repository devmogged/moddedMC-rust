//! Vanilla IItemHandler integration for linked inventories and import/export cables.
//! All stack bytes remain vanilla named-root NBT, with components intact.

use crate::{
    cradle,
    filter::{Filter, Upgrade},
    stack::Stack,
    topology::{Endpoint, Link, Network, Role, with_storage},
};
use moddedmc_api::{
    Player,
    containers::{
        Container, Containers, LinkedInventoryTransfer, MixedItemTransfer, NativeSlotCredit,
        NativeSlotDebit, Transfers,
    },
    content::World,
    inventory_menu::MenuKind,
    multi_entity_cas::Participant,
};

pub const MAX_SLOTS: usize = 65_536;

pub struct SlotCheckpoint<'a> {
    pub cable: moddedmc_api::Pos,
    pub expected_filter: &'a Filter,
    pub replacement_filter: &'a Filter,
    pub endpoint: Endpoint,
    pub slot: u32,
    pub expected: &'a [u8],
    pub moved: &'a [u8],
    pub insert: bool,
}

pub trait Store {
    fn portable(&self, endpoint: Endpoint) -> Option<cradle::View>;
    fn slots(&mut self, endpoint: Endpoint) -> Option<u32>;
    fn stack(&mut self, endpoint: Endpoint, slot: u32) -> Option<Vec<u8>>;
    fn insert(&mut self, endpoint: Endpoint, stack: &[u8], simulate: bool) -> Option<Vec<u8>>;
    /// Exact complete source-slot preimage, verified inside the host's single
    /// atomic transfer. A zero return never changes either slot.
    fn transfer(
        &mut self,
        source: Endpoint,
        slot: u32,
        expected: &[u8],
        target: Endpoint,
        target_slot: u32,
        count: u32,
    ) -> u32;
    /// Simulate insertion into one exact physical slot. The returned value is
    /// the complete remainder, including an empty vector for full acceptance.
    fn insert_slot(
        &mut self,
        _endpoint: Endpoint,
        _slot: u32,
        _stack: &[u8],
        _simulate: bool,
    ) -> Option<Vec<u8>> {
        None
    }
    /// Apply one exact native-slot delta with the process cable's replacement
    /// image in the same durable journal transaction.
    fn checkpoint_slot(&mut self, _checkpoint: SlotCheckpoint<'_>) -> bool {
        false
    }
}

pub struct Live<'a> {
    pub api: Containers,
    pub transfers: Transfers,
    pub mixed: MixedItemTransfer,
    pub world: World<'a>,
}

impl Live<'_> {
    fn in_world<'a>(&self, world: World<'a>) -> Live<'a> {
        Live {
            api: self.api,
            transfers: self.transfers,
            mixed: self.mixed,
            world,
        }
    }

    fn container(&self, endpoint: Endpoint) -> Option<Container<'_>> {
        self.api.at(self.world, endpoint.target, endpoint.face)
    }

    /// A cable moves one exact native slot and a whole carrier image together.
    fn transfer_portable(
        &self,
        (source, slot): (Endpoint, u32),
        expected: &[u8],
        (target, target_slot): (Endpoint, u32),
        count: u32,
    ) -> Option<u32> {
        let item = Stack::parse(expected)?;
        let count = count.min(item.count);
        let to_native = source.is_cradle();
        if to_native == target.is_cradle() || (!to_native && target_slot != 0) {
            return None;
        }
        let (native, index, position) = if to_native {
            (target, target_slot, source.target)
        } else {
            (source, slot, target.target)
        };
        let mut state = [crate::content::UNLOADED_STATE];
        if !self.world.read(&[native.target], &mut state)
            || state[0] == crate::content::UNLOADED_STATE
        {
            return None;
        }
        let (preimage, amount) = if to_native {
            let container = self.container(native)?;
            let before = container.stack(index).unwrap_or_default();
            let left = container.insert(index, &item.with_count(count)?, true)?;
            let remaining = if left.is_empty() {
                0
            } else {
                Stack::parse(&left)
                    .filter(|rest| rest.same_item(&item))?
                    .count
            };
            (before, count.checked_sub(remaining)?)
        } else {
            (expected.to_vec(), count)
        };
        let edit = cradle::plan(self.world, position, &item, amount, !to_native)?;
        let moved = item.with_count(edit.moved)?;
        edit.settle(
            self.world,
            self.mixed.compare_at(
                self.world,
                native.target,
                native.face,
                index,
                state[0],
                &preimage,
                &moved,
                to_native,
                &[edit.participant()],
            ),
        )
        .then_some(edit.moved)
    }
}

impl Store for Live<'_> {
    fn portable(&self, endpoint: Endpoint) -> Option<cradle::View> {
        cradle::view(self.world, endpoint.target)
    }

    fn slots(&mut self, endpoint: Endpoint) -> Option<u32> {
        if endpoint.is_cradle() {
            return u32::try_from(self.portable(endpoint)?.rows.len() + 1).ok();
        }
        self.container(endpoint)?.slots()
    }
    fn stack(&mut self, endpoint: Endpoint, slot: u32) -> Option<Vec<u8>> {
        if endpoint.is_cradle() {
            // Slot zero is the combined insertion route. Other slots are read-only samples.
            let index = slot.checked_sub(1)? as usize;
            return Some(self.portable(endpoint)?.rows.get(index)?.0.raw.clone());
        }
        self.container(endpoint)?.stack(slot)
    }
    fn insert(&mut self, endpoint: Endpoint, stack: &[u8], simulate: bool) -> Option<Vec<u8>> {
        if endpoint.is_cradle() {
            let item = Stack::parse(stack)?;
            let Some(edit) = cradle::plan(self.world, endpoint.target, &item, item.count, true)
            else {
                return Some(stack.to_vec());
            };
            let left = if edit.moved == item.count {
                Vec::new()
            } else {
                item.with_count(item.count - edit.moved)?
            };
            return if simulate || edit.commit(self.world) {
                Some(left)
            } else {
                Some(stack.to_vec())
            };
        }
        self.container(endpoint)?.insert_stacked(stack, simulate)
    }
    fn transfer(
        &mut self,
        source: Endpoint,
        slot: u32,
        expected: &[u8],
        target: Endpoint,
        target_slot: u32,
        count: u32,
    ) -> u32 {
        if source.is_cradle() || target.is_cradle() {
            return self
                .transfer_portable((source, slot), expected, (target, target_slot), count)
                .unwrap_or(0);
        }
        self.transfers.transfer(
            self.world,
            (source.target, source.face, slot),
            expected,
            (target.target, target.face, target_slot),
            count,
        )
    }

    fn insert_slot(
        &mut self,
        endpoint: Endpoint,
        slot: u32,
        stack: &[u8],
        simulate: bool,
    ) -> Option<Vec<u8>> {
        if endpoint.is_cradle() {
            return (slot == 0)
                .then(|| self.insert(endpoint, stack, simulate))
                .flatten();
        }
        self.container(endpoint)?.insert(slot, stack, simulate)
    }

    fn checkpoint_slot(&mut self, checkpoint: SlotCheckpoint<'_>) -> bool {
        let SlotCheckpoint {
            cable,
            expected_filter,
            replacement_filter,
            endpoint,
            slot,
            expected,
            moved,
            insert,
        } = checkpoint;
        let snapshot = self.world.entity_snapshot(cable);
        let Some(snapshot) = snapshot else {
            return false;
        };
        let Some(replacement) = crate::filter::transaction_replacement(
            &snapshot,
            "storagenetwork:process_kabel",
            expected_filter,
            replacement_filter,
        ) else {
            return false;
        };
        let mut state = [crate::content::UNLOADED_STATE];
        if !self.world.read(&[endpoint.target], &mut state)
            || state[0] == crate::content::UNLOADED_STATE
        {
            return false;
        }
        let participant = Participant {
            position: cable,
            expected: &snapshot,
            replacement: &replacement,
        };
        if endpoint.is_cradle() {
            let Some(item) = Stack::parse(moved) else {
                return false;
            };
            if insert && slot != 0
                || !insert
                    && !Stack::parse(expected)
                        .is_some_and(|stack| stack.same_item(&item) && stack.count >= item.count)
            {
                return false;
            }
            let Some(edit) = cradle::plan(self.world, endpoint.target, &item, item.count, insert)
            else {
                return false;
            };
            return edit.moved == item.count
                && edit.settle(
                    self.world,
                    moddedmc_api::multi_entity_cas::require().is_ok_and(|cas| {
                        cas.compare(self.world, &[participant, edit.participant()])
                    }),
                );
        }
        self.mixed.compare_at(
            self.world,
            endpoint.target,
            endpoint.face,
            slot,
            state[0],
            expected,
            moved,
            insert,
            &[participant],
        )
    }
}

#[derive(Clone)]
pub struct Entry<'a> {
    pub dimension: Option<&'a str>,
    pub endpoint: Endpoint,
    pub slot: u32,
    pub item: Stack,
    /// A disk can hold many stacks in a single row.
    pub available: u64,
}

/// Local machine operations can never borrow a slot from another world by position alone.
pub fn list<'a>(store: &mut impl Store, net: &'a Network) -> Option<Vec<Entry<'a>>> {
    let mut entries = Vec::new();
    let mut visited = 0usize;
    for link in net.local.links(None) {
        list_link(store, link, &mut visited, &mut entries)?;
    }
    Some(entries)
}

pub fn linked_list<'a>(store: &Live<'_>, net: &'a Network) -> Option<Vec<Entry<'a>>> {
    let mut entries = Vec::new();
    let mut visited = 0usize;
    for link in net.links() {
        with_storage(store.world, link.dimension, |world| {
            list_link(&mut store.in_world(world), link, &mut visited, &mut entries)
        })??;
    }
    Some(entries)
}

fn list_link<'a>(
    store: &mut impl Store,
    Link {
        endpoint,
        dimension,
        filter,
    }: Link<'a>,
    visited: &mut usize,
    entries: &mut Vec<Entry<'a>>,
) -> Option<()> {
    if endpoint.is_cradle() {
        let Some(view) = store.portable(endpoint) else {
            return Some(());
        };
        *visited = visited.checked_add(view.rows.len())?;
        if *visited > MAX_SLOTS {
            return None;
        }
        entries.extend(
            view.rows
                .into_iter()
                .enumerate()
                .map(|(index, (item, available))| Entry {
                    endpoint,
                    dimension,
                    slot: index as u32 + 1,
                    item,
                    available,
                }),
        );
        return Some(());
    }
    let Some(count) = store.slots(endpoint) else {
        return Some(());
    };
    *visited = visited.checked_add(usize::try_from(count).ok()?)?;
    if *visited > MAX_SLOTS {
        return None;
    }
    for slot in 0..count {
        if let Some(item) = store.stack(endpoint, slot) {
            // Invalid nonempty inventories must fail closed: silently ignoring unknown
            // components would make available quantities misleading.
            let item = Stack::parse(&item)?;
            if filter.is_some_and(|filter| !filter.allows(&item)) {
                continue;
            }
            entries.push(Entry {
                endpoint,
                dimension,
                slot,
                available: u64::from(item.count),
                item,
            });
        }
    }
    Some(())
}

/// The released root comparator counts occupied slots rather than item amounts.
/// Ghost filters do not hide occupied slots from the fullness calculation.
pub fn comparator_signal(store: &Live<'_>, net: &Network) -> Option<u8> {
    let mut total = 0u64;
    let mut filled = 0u64;
    let mut visited = 0usize;
    for link in net.links() {
        with_storage(store.world, link.dimension, |world| {
            let mut store = store.in_world(world);
            let endpoint = link.endpoint;
            if endpoint.is_cradle() {
                if let Some(view) = store.portable(endpoint) {
                    total = total.checked_add(view.total)?;
                    filled = filled.checked_add(view.filled)?;
                }
            } else if let Some(count) = store.slots(endpoint) {
                total = total.checked_add(u64::from(count))?;
                visited = visited.checked_add(count as usize)?;
                if visited > MAX_SLOTS {
                    return None;
                }
                for slot in 0..count {
                    if store.stack(endpoint, slot).is_some() {
                        filled += 1;
                    }
                }
            }
            Some(())
        })??;
    }
    Some(if total == 0 || filled == 0 {
        0
    } else {
        (filled * 14 / total + 1) as u8
    })
}

/// Insert through linked chests in a stable order. The returned remainder is what remains
/// owned by the caller. Never infer acceptance from a successful call alone.
pub fn insert_links(
    store: &mut impl Store,
    net: &Network,
    original: &[u8],
    simulate: bool,
) -> Option<Vec<u8>> {
    insert_links_except(store, net, original, simulate, None)
}

/// Exclude the external inventory currently offering the item. This avoids recursive
/// hopper-to-network-to-same-hopper transfers while the host owns the source inventory.
pub fn insert_links_except(
    store: &mut impl Store,
    net: &Network,
    original: &[u8],
    simulate: bool,
    exclude: Option<moddedmc_api::Pos>,
) -> Option<Vec<u8>> {
    let source = Stack::parse(original)?;
    let mut remainder = original.to_vec();
    for endpoint in net.local.endpoints.iter().filter(|e| e.role == Role::Link) {
        if remainder.is_empty() {
            break;
        }
        if Some(endpoint.target) == exclude {
            continue;
        }
        if net
            .local
            .filters
            .get(&endpoint.cable)
            .is_some_and(|filter| !filter.allows(&source))
        {
            continue;
        }
        // A disappearing later handler must not erase knowledge of what an earlier handler
        // already accepted. `None` from the ABI means the handler was gone or the input was
        // unreadable, so preserve the last confirmed remainder for the caller to shrink.
        let Some(next) = store.insert(*endpoint, &remainder, simulate) else {
            return Some(remainder);
        };
        if !next.is_empty() {
            let stack = Stack::parse(&next)?;
            let previous = Stack::parse(&remainder)?;
            if !stack.same_item(&source) || stack.count > previous.count {
                return None;
            }
        }
        remainder = next;
    }
    Some(remainder)
}

pub enum Credit<'a> {
    Native(NativeSlotCredit<'a>),
    Cradle(&'a cradle::Edit),
}
impl Credit<'_> {
    pub fn count(&self) -> u32 {
        match self {
            Self::Native(slot) => u32::from(slot.count),
            Self::Cradle(edit) => edit.moved,
        }
    }
}

/// Plan one exact slot at a time so a partial deposit never spends unaccepted items.
/// Like insertItemStacked, merge compatible stacks before visiting empty slots.
pub fn deposit(
    store: &Live<'_>,
    net: &Network,
    item: &Stack,
    limit: u32,
    mut commit: impl FnMut(World<'_>, Credit<'_>, &[u8], u32) -> bool,
) -> u32 {
    let mut moved = 0;
    let mut visited = 0;
    let limit = limit.min(item.count);
    for link in net.links() {
        if moved == limit {
            break;
        }
        if link.filter.is_some_and(|filter| !filter.allows(item)) {
            continue;
        }
        let endpoint = link.endpoint;
        if with_storage(store.world, link.dimension, |world| {
            let store = store.in_world(world);
            if endpoint.is_cradle() {
                if let Some(edit) =
                    cradle::plan(store.world, endpoint.target, item, limit - moved, true)
                    && let Some(part) = item.with_count(edit.moved)
                    && edit.settle(
                        store.world,
                        commit(world, Credit::Cradle(&edit), &part, item.count - moved),
                    )
                {
                    moved += edit.moved;
                }
                return Some(());
            }
            let Some(target) = store.container(endpoint) else {
                return Some(());
            };
            let Some(count) = target.slots() else {
                return Some(());
            };
            visited += count as usize;
            if visited > MAX_SLOTS {
                return None;
            }
            let mut state = [crate::content::UNLOADED_STATE];
            if !store.world.read(&[endpoint.target], &mut state)
                || state[0] == crate::content::UNLOADED_STATE
            {
                return Some(());
            }
            for empty in [false, true] {
                for slot in 0..count {
                    if moved == limit {
                        return None;
                    }
                    let existing = target.stack(slot);
                    if existing.is_none() != empty
                        || existing.as_deref().is_some_and(|raw| {
                            Stack::parse(raw).is_none_or(|stack| !stack.same_item(item))
                        })
                    {
                        continue;
                    }
                    let wanted = limit - moved;
                    let offered = item.with_count(wanted)?;
                    let Some(left) = target.insert(slot, &offered, true) else {
                        continue;
                    };
                    let accepted = if left.is_empty() {
                        wanted
                    } else if let Some(rest) = Stack::parse(&left)
                        .filter(|rest| rest.same_item(item) && rest.count < wanted)
                    {
                        wanted - rest.count
                    } else {
                        continue;
                    };
                    let Ok(amount) = u8::try_from(accepted) else {
                        continue;
                    };
                    let credit = NativeSlotCredit {
                        position: endpoint.target,
                        state: state[0],
                        face: endpoint.face,
                        slot,
                        count: amount,
                        expected: existing.as_deref().unwrap_or_default(),
                    };
                    let part = item.with_count(accepted)?;
                    if commit(world, Credit::Native(credit), &part, item.count - moved) {
                        moved += accepted;
                    }
                }
            }
            Some(())
        })
        .flatten()
        .is_none()
        {
            break;
        }
    }
    moved
}

pub enum RequestAmount {
    One,
    Half,
    Stack,
}

pub struct Delivery<'a> {
    pub transfer: LinkedInventoryTransfer,
    pub player: Player<'a>,
    pub menu: (MenuKind, u64),
    pub cursor: &'a [u8],
    pub into_inventory: bool,
}

/// Collect the requested stack across linked slots. Each slot debit and the
/// corresponding delivery have one durable decision.
pub fn withdraw(
    store: &mut Live<'_>,
    net: &Network,
    expected: &Stack,
    request: RequestAmount,
    stack_limit: u32,
    delivery: Delivery<'_>,
) -> u32 {
    let Some(mut entries) = linked_list(store, net) else {
        return 0;
    };
    entries.retain(|entry| entry.item.same_item(expected));
    let stock: u64 = entries
        .iter()
        .map(|entry| entry.available)
        .fold(0, u64::saturating_add);
    let amount = match request {
        RequestAmount::One => 1,
        RequestAmount::Half => (stock / 2).min(u64::from(stack_limit / 2)).max(1) as u32,
        RequestAmount::Stack => stack_limit,
    };
    let mut cursor = delivery.cursor.to_vec();
    let held = if delivery.into_inventory || cursor.is_empty() {
        0
    } else {
        let Some(stack) = Stack::parse(&cursor).filter(|stack| stack.same_item(expected)) else {
            return 0;
        };
        stack.count
    };
    let amount = amount.min(stack_limit.saturating_sub(held));
    let mut delivered = 0;
    for entry in entries {
        if delivered == amount {
            break;
        }
        let count = u64::from(amount - delivered).min(entry.available) as u32;
        let Some(count) = u8::try_from(count).ok().filter(|count| *count > 0) else {
            continue;
        };
        let next = if delivery.into_inventory {
            None
        } else {
            let Some(next) = expected.with_count(held + delivered + u32::from(count)) else {
                break;
            };
            Some(next)
        };
        let committed = with_storage(store.world, entry.dimension, |world| {
            if entry.endpoint.is_cradle() {
                let Some(edit) = cradle::plan(
                    world,
                    entry.endpoint.target,
                    expected,
                    u32::from(count),
                    false,
                )
                .filter(|edit| edit.moved == u32::from(count)) else {
                    return false;
                };
                let Some(moved) = expected.with_count(edit.moved) else {
                    return false;
                };
                let view = moddedmc_api::containers::CatalogueView {
                    player: &delivery.player,
                    menu: delivery.menu,
                    cursor: &cursor,
                };
                edit.settle(
                    world,
                    delivery.transfer.content.withdraw(
                        world,
                        view,
                        edit.participant(),
                        &moved,
                        delivery.into_inventory,
                    ),
                )
            } else {
                let Some(debit) = native_debit(world, &entry, u32::from(count)) else {
                    return false;
                };
                delivery.transfer.withdraw.withdraw(
                    world,
                    &delivery.player,
                    delivery.menu,
                    debit,
                    &cursor,
                    delivery.into_inventory,
                )
            }
        })
        .unwrap_or(false);
        if !committed {
            continue;
        }
        if let Some(next) = next {
            cursor = next;
        }
        delivered += u32::from(count);
    }
    delivered
}

pub fn native_debit<'a>(
    world: World<'_>,
    entry: &'a Entry<'_>,
    remaining: u32,
) -> Option<NativeSlotDebit<'a>> {
    if entry.endpoint.is_cradle()
        || entry
            .dimension
            .is_some_and(|id| world.dimension_id() != Some(id))
    {
        return None;
    }
    let position = entry.endpoint.target;
    let mut state = [crate::content::UNLOADED_STATE];
    if !world.read(&[position], &mut state) {
        return None;
    }
    let count = u8::try_from(entry.item.count.min(remaining)).ok()?;
    (count > 0).then_some(NativeSlotDebit {
        position,
        state: state[0],
        slot: entry.slot,
        face: entry.endpoint.face,
        count,
        expected: &entry.item.raw,
    })
}

/// Read the complete attached inventory before applying a stock threshold. A
/// per-slot comparison would overfill a chest containing the same item in
/// several slots, or drain it below the configured import reserve.
fn count_matching(
    store: &mut impl Store,
    endpoint: Endpoint,
    policy: &Filter,
    item: &Stack,
) -> Option<u32> {
    let slots = store.slots(endpoint)?;
    if usize::try_from(slots).ok()? > MAX_SLOTS {
        return None;
    }
    let mut total = 0u32;
    for slot in 0..slots {
        if let Some(bytes) = store.stack(endpoint, slot) {
            let current = Stack::parse(&bytes)?;
            if policy.matches(&current, item) {
                total = total.checked_add(current.count)?;
            }
        }
    }
    Some(total)
}

/// OP upgrade evaluates the entire linked network rather than only one container
/// slot. Filtering and deduplicated link views match what the request terminal sees.
pub fn operation_allows(store: &mut impl Store, net: &Network, policy: &Filter) -> bool {
    if !policy.has_upgrade(Upgrade::Operation) || policy.operation.is_none() {
        return true;
    }
    let Some(operation) = policy.operation.as_ref() else {
        return true;
    };
    let Some(entries) = list(store, net) else {
        return false;
    };
    let mut count = 0u64;
    for entry in entries {
        if policy.matches(&entry.item, &operation.item) {
            let Some(next) = count.checked_add(entry.available) else {
                return false;
            };
            count = next;
        }
    }
    policy.operation_allows(count)
}

/// Move an item across actual host-owned container slots with the source's
/// *complete* current NBT as preimage. Re-read after each success so a later
/// target slot cannot reuse the stale preimage and accidentally move twice.
/// Partial progress is a valid transfer result; no extraction/rollback occurs.
/// The caller's original item identity must remain stable even when a hopper
/// replaces the source slot between separate destination inventories.
pub fn move_slots(
    store: &mut impl Store,
    source: Endpoint,
    source_slot: u32,
    expected_item: &Stack,
    target: Endpoint,
    requested: u32,
) -> u32 {
    if requested == 0 || source.target == target.target {
        return 0;
    }
    let Some(slots) = store.slots(target) else {
        return 0;
    };
    if slots as usize > MAX_SLOTS {
        return 0;
    }
    let Some(initial) = store
        .stack(source, source_slot)
        .and_then(|bytes| Stack::parse(&bytes))
    else {
        return 0;
    };
    if !initial.same_item(expected_item) {
        return 0;
    }
    let mut moved = 0u32;
    for target_slot in 0..if target.is_cradle() { 1 } else { slots } {
        let remaining = requested - moved;
        if remaining == 0 {
            break;
        }
        let Some(preimage) = store.stack(source, source_slot) else {
            break;
        };
        let Some(original) = Stack::parse(&preimage) else {
            break;
        };
        if !initial.same_item(&original) || original.count > initial.count.saturating_sub(moved) {
            break;
        }
        let amount = remaining.min(original.count);
        if amount == 0 {
            break;
        }
        let count = store.transfer(source, source_slot, &preimage, target, target_slot, amount);
        if count > amount {
            moddedmc_api::error("storagenetwork: invalid host transfer count");
            break;
        }
        moved += count;
    }
    moved
}

/// Route items from a known source slot through linked inventory destinations.
/// A target container is never the same physical inventory as the source.
pub fn move_into_links(
    store: &mut impl Store,
    net: &Network,
    source: Endpoint,
    slot: u32,
    item: &Stack,
    amount: u32,
) -> u32 {
    let mut moved = 0u32;
    for target in net.local.endpoints.iter().filter(|e| e.role == Role::Link) {
        if moved == amount {
            break;
        }
        if source.target == target.target
            || net
                .local
                .filters
                .get(&target.cable)
                .is_some_and(|filter| !filter.allows(item))
        {
            continue;
        }
        moved += move_slots(store, source, slot, item, *target, amount - moved);
    }
    moved
}

/// Upstream import behavior with an optional source reserve. Every accepted
/// quantity moves through the host's exact-preimage slot transaction. A VOID
/// upgrade needs a host-owned atomic consume operation; until supplied, surplus
/// remains in its source inventory to avoid irreversible loss.
pub fn import_one(
    store: &mut impl Store,
    net: &Network,
    source: Endpoint,
    policy: &Filter,
) -> bool {
    if source.role != Role::Import {
        return false;
    }
    let Some(slots) = store.slots(source) else {
        return false;
    };
    for slot in 0..slots.min(256) {
        let Some(raw) = store.stack(source, slot) else {
            continue;
        };
        let Some(item) = Stack::parse(&raw) else {
            continue;
        };
        if !policy.allows(&item) {
            continue;
        }
        let reserve = if policy.has_upgrade(Upgrade::Stock) {
            let Some(count) = count_matching(store, source, policy, &item) else {
                return false;
            };
            count.saturating_sub(policy.stock_target(&item))
        } else {
            u32::MAX
        };
        let count = item.count.min(policy.transfer_rate()).min(reserve);
        if count == 0 {
            continue;
        }
        if move_into_links(store, net, source, slot, &item, count) > 0 {
            return true;
        }
    }
    false
}

/// Move one qualifying stack through the host transfer contract. Each attempt
/// verifies the complete latest source NBT; partial acceptance is conserved.
pub fn transfer_one(
    store: &mut impl Store,
    source: Endpoint,
    target: Endpoint,
    source_filter: Option<&Filter>,
    target_filter: Option<&Filter>,
    max_per_operation: u32,
) -> bool {
    if source.target == target.target || max_per_operation == 0 {
        return false;
    }
    let Some(count) = store.slots(source) else {
        return false;
    };
    for slot in 0..count.min(256) {
        let Some(raw) = store.stack(source, slot) else {
            continue;
        };
        let Some(stack) = Stack::parse(&raw) else {
            continue;
        };
        if source_filter.is_some_and(|filter| !filter.allows(&stack))
            || target_filter.is_some_and(|filter| !filter.allows(&stack))
        {
            continue;
        }
        // DEFAULT_ITEMS_PER=4, SINGLE=1, STACK=64; the port policy sets this limit.
        let mut amount = stack.count.min(max_per_operation.min(64));
        if target.role == Role::Export
            && target_filter.is_some_and(|policy| policy.has_upgrade(Upgrade::Stock))
        {
            let Some(policy) = target_filter else {
                return false;
            };
            let desired = policy.stock_target(&stack);
            let Some(have) = count_matching(store, target, policy, &stack) else {
                return false;
            };
            amount = amount.min(desired.saturating_sub(have));
        }
        if amount == 0 {
            continue;
        }
        if move_slots(store, source, slot, &stack, target, amount) > 0 {
            return true;
        }
    }
    false
}
