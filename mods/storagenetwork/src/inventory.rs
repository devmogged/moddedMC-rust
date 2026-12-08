//! Vanilla IItemHandler integration for linked inventories and import/export cables.
//! All stack bytes remain vanilla named-root NBT, with components intact.

use crate::{
    filter::{Filter, Upgrade},
    stack::Stack,
    topology::{Endpoint, Network, Role},
};
use moddedmc_api::{
    Player,
    containers::{
        Container, Containers, MixedItemTransfer, NativeContainerWithdraw, NativeSlotDebit,
        Transfers,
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
    fn container(&self, endpoint: Endpoint) -> Option<Container<'_>> {
        self.api.at(self.world, endpoint.target, endpoint.face)
    }
}

impl Store for Live<'_> {
    fn slots(&mut self, endpoint: Endpoint) -> Option<u32> {
        self.container(endpoint)?.slots()
    }
    fn stack(&mut self, endpoint: Endpoint, slot: u32) -> Option<Vec<u8>> {
        self.container(endpoint)?.stack(slot)
    }
    fn insert(&mut self, endpoint: Endpoint, stack: &[u8], simulate: bool) -> Option<Vec<u8>> {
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
pub struct Entry {
    pub endpoint: Endpoint,
    pub slot: u32,
    pub item: Stack,
}

/// Exactly one view per linked inventory. There is no shared physical storage in the root,
/// terminal or cable. A filtered link exposes only entries matching its saved policy.
pub fn list(store: &mut impl Store, net: &Network) -> Option<Vec<Entry>> {
    let mut entries = Vec::new();
    let mut visited = 0usize;
    for endpoint in net.endpoints.iter().filter(|e| e.role == Role::Link) {
        let Some(count) = store.slots(*endpoint) else {
            continue;
        };
        visited = visited.checked_add(usize::try_from(count).ok()?)?;
        if visited > MAX_SLOTS {
            return None;
        }
        for slot in 0..count {
            if let Some(item) = store.stack(*endpoint, slot) {
                // Invalid nonempty inventories must fail closed: silently ignoring unknown
                // components would make available quantities misleading.
                let item = Stack::parse(&item)?;
                if net
                    .filters
                    .get(&endpoint.cable)
                    .is_some_and(|filter| !filter.allows(&item))
                {
                    continue;
                }
                entries.push(Entry {
                    endpoint: *endpoint,
                    slot,
                    item,
                });
            }
        }
    }
    Some(entries)
}

/// The released root comparator counts occupied slots rather than item amounts.
/// Ghost filters do not hide occupied slots from the fullness calculation.
pub fn comparator_signal(store: &mut impl Store, net: &Network) -> Option<u8> {
    let mut total = 0usize;
    let mut filled = 0usize;
    for endpoint in net.endpoints.iter().filter(|e| e.role == Role::Link) {
        let Some(count) = store.slots(*endpoint) else {
            continue;
        };
        total = total.checked_add(count as usize)?;
        if total > MAX_SLOTS {
            return None;
        }
        for slot in 0..count {
            if store.stack(*endpoint, slot).is_some() {
                filled += 1;
            }
        }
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
    for endpoint in net.endpoints.iter().filter(|e| e.role == Role::Link) {
        if remainder.is_empty() {
            break;
        }
        if Some(endpoint.target) == exclude {
            continue;
        }
        if net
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

pub enum RequestAmount {
    One,
    Half,
    Stack,
}

pub struct Delivery<'a> {
    pub transfer: NativeContainerWithdraw,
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
    let Some(mut entries) = list(store, net) else {
        return 0;
    };
    entries.retain(|entry| entry.item.same_item(expected));
    let stock: u64 = entries
        .iter()
        .map(|entry| u64::from(entry.item.count))
        .sum();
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
        let Some(debit) = native_debit(store.world, &entry, amount - delivered) else {
            continue;
        };
        let count = debit.count;
        let next = if delivery.into_inventory {
            None
        } else {
            let Some(next) = expected.with_count(held + delivered + u32::from(count)) else {
                break;
            };
            Some(next)
        };
        if !delivery.transfer.withdraw(
            store.world,
            &delivery.player,
            delivery.menu,
            debit,
            &cursor,
            delivery.into_inventory,
        ) {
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
    entry: &'a Entry,
    remaining: u32,
) -> Option<NativeSlotDebit<'a>> {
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
            let Some(next) = count.checked_add(u64::from(entry.item.count)) else {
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
    for target_slot in 0..slots {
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

/// Transfer into one exact destination slot. Crafter grids are positional:
/// using insert-stacked would silently shift shaped ingredients into another
/// cell and could turn a valid pattern into a different recipe.
fn move_into_slot(
    store: &mut impl Store,
    (source, source_slot): (Endpoint, u32),
    expected_item: &Stack,
    target: Endpoint,
    target_slot: u32,
    requested: u32,
    target_limit: u32,
) -> u32 {
    if requested == 0 || target_limit == 0 || source.target == target.target {
        return 0;
    }
    let Some(target_slots) = store.slots(target) else {
        return 0;
    };
    if target_slot >= target_slots {
        return 0;
    }
    let Some(preimage) = store.stack(source, source_slot) else {
        return 0;
    };
    let Some(current) = Stack::parse(&preimage) else {
        return 0;
    };
    if !current.same_item(expected_item) {
        return 0;
    }
    let mut target_count = 0;
    if let Some(bytes) = store.stack(target, target_slot) {
        let Some(existing) = Stack::parse(&bytes) else {
            return 0;
        };
        if !existing.same_item(expected_item) || existing.count > target_limit {
            return 0;
        }
        target_count = existing.count;
    }
    let amount = requested
        .min(current.count)
        .min(target_limit.saturating_sub(target_count));
    if amount == 0 {
        return 0;
    }
    let moved = store.transfer(source, source_slot, &preimage, target, target_slot, amount);
    if moved > amount {
        moddedmc_api::error("storagenetwork: invalid host positional transfer count");
        0
    } else {
        moved
    }
}

/// Fill one positional machine slot from the linked network, drawing across
/// multiple storage slots without ever using a different component variant.
#[cfg(test)]
fn fill_slot_from_links(
    store: &mut impl Store,
    net: &Network,
    target: Endpoint,
    target_slot: u32,
    expected: &Stack,
    requested: u32,
) -> u32 {
    if requested == 0 {
        return 0;
    }
    let Some(entries) = list(store, net) else {
        return 0;
    };
    fill_slot_from_entries(store, &entries, target, target_slot, expected, requested)
}

/// Fill from a previously captured network inventory snapshot. Every actual
/// transfer still re-reads and atomically verifies the complete source NBT;
/// this only avoids rescanning every linked chest for each of nine grid cells.
pub fn fill_slot_from_entries(
    store: &mut impl Store,
    entries: &[Entry],
    target: Endpoint,
    target_slot: u32,
    expected: &Stack,
    requested: u32,
) -> u32 {
    if requested == 0 {
        return 0;
    }
    let mut moved = 0u32;
    for entry in entries {
        if moved == requested {
            break;
        }
        if !entry.item.same_item(expected) || entry.endpoint.target == target.target {
            continue;
        }
        moved += move_into_slot(
            store,
            (entry.endpoint, entry.slot),
            &entry.item,
            target,
            target_slot,
            (requested - moved).min(entry.item.count),
            expected.count,
        );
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
    for target in net.endpoints.iter().filter(|e| e.role == Role::Link) {
        if moved == amount {
            break;
        }
        if source.target == target.target
            || net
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::{Filter, Upgrade};
    use crate::topology::{Node, discover, neighbor};
    use fastnbt::Value;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Fake {
        bins: HashMap<moddedmc_api::Pos, Vec<Option<Vec<u8>>>>,
        reject_inserts: bool,
        mutate_before_transfer: bool,
        replace_after_first_transfer: Option<Vec<u8>>,
    }
    impl Store for Fake {
        fn slots(&mut self, e: Endpoint) -> Option<u32> {
            Some(self.bins.get(&e.target)?.len() as u32)
        }
        fn stack(&mut self, e: Endpoint, slot: u32) -> Option<Vec<u8>> {
            self.bins.get(&e.target)?.get(slot as usize)?.clone()
        }
        fn insert(&mut self, e: Endpoint, bytes: &[u8], simulate: bool) -> Option<Vec<u8>> {
            let _ = Stack::parse(bytes)?;
            if self.reject_inserts {
                return Some(bytes.to_vec());
            }
            let bin = self.bins.get_mut(&e.target)?;
            let index = bin.iter().position(Option::is_none)?;
            if !simulate {
                bin[index] = Some(bytes.to_vec())
            }
            Some(Vec::new())
        }
        fn transfer(
            &mut self,
            source: Endpoint,
            slot: u32,
            expected: &[u8],
            target: Endpoint,
            target_slot: u32,
            amount: u32,
        ) -> u32 {
            if self.reject_inserts || amount == 0 || source.target == target.target {
                return 0;
            }
            if self.mutate_before_transfer {
                self.mutate_before_transfer = false;
                if let Some(bin) = self.bins.get_mut(&source.target) {
                    bin[slot as usize] = Some(item(9));
                }
            }
            let Some(current) = self.stack(source, slot) else {
                return 0;
            };
            if current != expected {
                return 0;
            }
            let Some(stack) = Stack::parse(&current) else {
                return 0;
            };
            let Some(target_stack) = self
                .bins
                .get(&target.target)
                .and_then(|bin| bin.get(target_slot as usize))
            else {
                return 0;
            };
            let room = if let Some(bytes) = target_stack {
                let Some(existing) = Stack::parse(bytes) else {
                    return 0;
                };
                if !existing.same_item(&stack) {
                    return 0;
                }
                64u32.saturating_sub(existing.count)
            } else {
                64
            };
            let moved = room.min(amount).min(stack.count);
            if moved == 0 {
                return 0;
            }
            let Some(bin) = self.bins.get_mut(&source.target) else {
                return 0;
            };
            bin[slot as usize] = stack
                .with_count(stack.count - moved)
                .and_then(|bytes| (stack.count > moved).then_some(bytes));
            let Some(target_bin) = self.bins.get_mut(&target.target) else {
                return 0;
            };
            let old = target_bin[target_slot as usize]
                .as_deref()
                .and_then(Stack::parse)
                .map_or(0, |item| item.count);
            target_bin[target_slot as usize] = stack.with_count(old + moved);
            // Model another hopper replacing the source slot immediately after
            // a successful partial insertion, before a later link is visited.
            if let Some(replacement) = self.replace_after_first_transfer.take()
                && let Some(bin) = self.bins.get_mut(&source.target)
            {
                bin[slot as usize] = Some(replacement);
            }
            moved
        }
    }
    fn p(x: i32) -> moddedmc_api::Pos {
        moddedmc_api::Pos { x, y: 64, z: 0 }
    }
    fn item(n: i32) -> Vec<u8> {
        fastnbt::to_bytes(&HashMap::from([
            (
                "id".to_owned(),
                Value::String("minecraft:iron_ingot".into()),
            ),
            ("count".to_owned(), Value::Int(n)),
        ]))
        .unwrap()
    }
    fn variant_item(n: i32, variant: &str) -> Vec<u8> {
        fastnbt::to_bytes(&HashMap::from([
            (
                "id".to_owned(),
                Value::String("minecraft:iron_ingot".into()),
            ),
            ("count".to_owned(), Value::Int(n)),
            ("test:variant".to_owned(), Value::String(variant.into())),
        ]))
        .unwrap()
    }
    fn layout() -> Network {
        let map = HashMap::from([
            (
                p(0),
                Node {
                    role: Role::Root,
                    face: 1,
                },
            ),
            (
                p(1),
                Node {
                    role: Role::Link,
                    face: 5,
                },
            ),
        ]);
        discover(|at| map.get(&at).copied(), p(0)).unwrap()
    }
    #[test]
    fn summary_comes_only_from_linked_chests_and_is_read_only() {
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![Some(item(10)), Some(item(6))]);
        store.bins.insert(p(7), vec![Some(item(60))]);
        let summary = list(&mut store, &layout()).unwrap();
        assert_eq!(summary.len(), 2);
        assert_eq!(summary.iter().map(|e| e.item.count).sum::<u32>(), 16);
        assert_eq!(
            Stack::parse(store.bins[&p(7)][0].as_ref().unwrap())
                .unwrap()
                .count,
            60
        );
    }
    #[test]
    fn comparator_counts_occupied_slots_not_item_counts() {
        let mut store = Fake::default();
        let net = layout();
        store.bins.insert(p(2), vec![None; 4]);
        store.bins.insert(p(7), vec![Some(item(64))]);
        assert_eq!(comparator_signal(&mut store, &net), Some(0));
        store.bins.get_mut(&p(2)).unwrap()[0] = Some(item(64));
        assert_eq!(comparator_signal(&mut store, &net), Some(4));
        store.bins.get_mut(&p(2)).unwrap()[1] = Some(item(1));
        assert_eq!(comparator_signal(&mut store, &net), Some(8));
        store.bins.insert(p(2), vec![Some(item(1)); 4]);
        assert_eq!(comparator_signal(&mut store, &net), Some(15));
        store.bins.remove(&p(2));
        assert_eq!(comparator_signal(&mut store, &net), Some(0));
    }
    #[test]
    fn failed_simulation_does_not_extract_anything() {
        let mut store = Fake {
            reject_inserts: true,
            ..Default::default()
        };
        store.bins.insert(p(2), vec![Some(item(10))]);
        store.bins.insert(p(4), vec![None]);
        let source = layout().endpoints[0];
        let target = Endpoint {
            cable: p(3),
            target: p(4),
            face: 4,
            role: Role::Export,
        };
        assert!(!transfer_one(&mut store, source, target, None, None, 4));
        assert_eq!(
            Stack::parse(store.bins[&p(2)][0].as_ref().unwrap())
                .unwrap()
                .count,
            10
        );
    }
    #[test]
    fn successful_transfer_conserves_stack_count() {
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![Some(item(17))]);
        store.bins.insert(p(4), vec![None]);
        let source = layout().endpoints[0];
        let target = Endpoint {
            cable: p(3),
            target: p(4),
            face: 4,
            role: Role::Export,
        };
        assert!(transfer_one(&mut store, source, target, None, None, 4));
        assert_eq!(
            Stack::parse(store.bins[&p(2)][0].as_ref().unwrap())
                .unwrap()
                .count,
            13
        );
        assert_eq!(
            Stack::parse(store.bins[&p(4)][0].as_ref().unwrap())
                .unwrap()
                .count,
            4
        );
        assert_eq!(neighbor(p(3), 5), Some(p(4)));
    }

    #[test]
    fn stale_full_source_preimage_rejects_without_mutating_destination() {
        let mut store = Fake {
            mutate_before_transfer: true,
            ..Fake::default()
        };
        store.bins.insert(p(2), vec![Some(item(10))]);
        store.bins.insert(p(4), vec![None]);
        let source = layout().endpoints[0];
        let target = Endpoint {
            cable: p(3),
            target: p(4),
            face: 4,
            role: Role::Export,
        };
        assert!(!transfer_one(&mut store, source, target, None, None, 4));
        assert!(store.bins[&p(4)][0].is_none());
        assert_eq!(
            Stack::parse(store.bins[&p(2)][0].as_deref().unwrap())
                .unwrap()
                .count,
            9
        );
    }

    #[test]
    fn partial_target_slot_acceptance_refreshes_source_nbt_each_time() {
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![Some(item(10))]);
        store
            .bins
            .insert(p(4), vec![Some(item(64)), Some(item(63)), None]);
        let source = layout().endpoints[0];
        let target = Endpoint {
            cable: p(3),
            target: p(4),
            face: 4,
            role: Role::Export,
        };
        let expected = Stack::parse(&item(10)).unwrap();
        assert_eq!(move_slots(&mut store, source, 0, &expected, target, 4), 4);
        assert_eq!(
            Stack::parse(store.bins[&p(2)][0].as_deref().unwrap())
                .unwrap()
                .count,
            6
        );
        assert_eq!(
            Stack::parse(store.bins[&p(4)][1].as_deref().unwrap())
                .unwrap()
                .count,
            64
        );
        assert_eq!(
            Stack::parse(store.bins[&p(4)][2].as_deref().unwrap())
                .unwrap()
                .count,
            3
        );
    }

    #[test]
    fn positional_crafter_pattern_fills_distinct_cells_from_multiple_chests() {
        let mut net = layout();
        net.endpoints.push(Endpoint {
            cable: p(3),
            target: p(4),
            face: 4,
            role: Role::Link,
        });
        let machine = Endpoint {
            cable: p(7),
            target: p(8),
            face: 1,
            role: Role::Process,
        };
        let oak = Stack::parse(&variant_item(1, "oak")).unwrap();
        let stick = Stack::parse(&variant_item(1, "stick")).unwrap();
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![Some(variant_item(1, "oak"))]);
        store
            .bins
            .insert(p(4), vec![Some(variant_item(1, "stick"))]);
        store.bins.insert(p(8), vec![None; 9]);

        assert_eq!(
            fill_slot_from_links(&mut store, &net, machine, 0, &oak, 1),
            1
        );
        assert_eq!(
            fill_slot_from_links(&mut store, &net, machine, 4, &stick, 1),
            1
        );
        assert!(store.bins[&p(2)][0].is_none());
        assert!(store.bins[&p(4)][0].is_none());
        assert_eq!(
            Stack::parse(store.bins[&p(8)][0].as_deref().unwrap())
                .unwrap()
                .count,
            1
        );
        assert!(store.bins[&p(8)][1].is_none());
        assert_eq!(
            Stack::parse(store.bins[&p(8)][4].as_deref().unwrap())
                .unwrap()
                .key
                .get("test:variant"),
            Some(&Value::String("stick".into()))
        );
    }

    #[test]
    fn positional_crafter_slot_never_overwrites_another_component_variant() {
        let net = layout();
        let machine = Endpoint {
            cable: p(7),
            target: p(8),
            face: 1,
            role: Role::Process,
        };
        let oak = Stack::parse(&variant_item(1, "oak")).unwrap();
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![Some(variant_item(4, "oak"))]);
        store
            .bins
            .insert(p(8), vec![None, Some(variant_item(1, "birch"))]);

        assert_eq!(
            fill_slot_from_links(&mut store, &net, machine, 1, &oak, 1),
            0
        );
        assert_eq!(
            Stack::parse(store.bins[&p(2)][0].as_deref().unwrap())
                .unwrap()
                .count,
            4
        );
        assert_eq!(
            Stack::parse(store.bins[&p(8)][1].as_deref().unwrap())
                .unwrap()
                .key
                .get("test:variant"),
            Some(&Value::String("birch".into()))
        );
    }

    #[test]
    fn positional_crafter_fill_ignores_same_id_with_different_components() {
        let net = layout();
        let machine = Endpoint {
            cable: p(7),
            target: p(8),
            face: 1,
            role: Role::Process,
        };
        let oak = Stack::parse(&variant_item(1, "oak")).unwrap();
        let mut store = Fake::default();
        store
            .bins
            .insert(p(2), vec![Some(variant_item(4, "birch"))]);
        store.bins.insert(p(8), vec![None; 9]);

        assert_eq!(
            fill_slot_from_links(&mut store, &net, machine, 0, &oak, 1),
            0
        );
        assert_eq!(
            Stack::parse(store.bins[&p(2)][0].as_deref().unwrap())
                .unwrap()
                .count,
            4
        );
        assert!(store.bins[&p(8)][0].is_none());
    }

    #[test]
    fn positional_crafter_fill_never_overfills_a_pattern_cell() {
        let net = layout();
        let machine = Endpoint {
            cable: p(7),
            target: p(8),
            face: 1,
            role: Role::Process,
        };
        let oak = Stack::parse(&variant_item(1, "oak")).unwrap();
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![Some(variant_item(4, "oak"))]);
        store.bins.insert(p(8), vec![Some(variant_item(2, "oak"))]);

        assert_eq!(
            fill_slot_from_links(&mut store, &net, machine, 0, &oak, 1),
            0
        );
        assert_eq!(
            Stack::parse(store.bins[&p(2)][0].as_deref().unwrap())
                .unwrap()
                .count,
            4
        );
        assert_eq!(
            Stack::parse(store.bins[&p(8)][0].as_deref().unwrap())
                .unwrap()
                .count,
            2
        );
    }

    #[test]
    fn stock_export_limits_transfer_to_target_count_across_all_slots() {
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![Some(item(30))]);
        store
            .bins
            .insert(p(4), vec![Some(item(5)), Some(item(8)), None]);
        let source = layout().endpoints[0];
        let target = Endpoint {
            cable: p(3),
            target: p(4),
            face: 4,
            role: Role::Export,
        };
        let mut policy = Filter::defaults("storagenetwork:export_kabel");
        assert!(policy.add(&Stack::parse(&item(15)).unwrap()));
        assert!(policy.install(Upgrade::Stock));
        assert!(transfer_one(
            &mut store,
            source,
            target,
            None,
            Some(&policy),
            4
        ));
        assert_eq!(
            count_matching(
                &mut store,
                target,
                &policy,
                &Stack::parse(&item(1)).unwrap()
            ),
            Some(15)
        );
        assert_eq!(
            count_matching(
                &mut store,
                source,
                &policy,
                &Stack::parse(&item(1)).unwrap()
            ),
            Some(28)
        );
        assert!(!transfer_one(
            &mut store,
            source,
            target,
            None,
            Some(&policy),
            4
        ));
    }

    #[test]
    fn stock_import_preserves_reserve_and_void_keeps_surplus_until_atomic_consume_exists() {
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![None]);
        store.bins.insert(p(4), vec![Some(item(20))]);
        let net = layout();
        let port = Endpoint {
            cable: p(3),
            target: p(4),
            face: 4,
            role: Role::Import,
        };
        let mut policy = Filter::defaults("storagenetwork:import_kabel");
        assert!(policy.add(&Stack::parse(&item(18)).unwrap()));
        // The stock target is also a filter ghost. Its default deny-list mode
        // would suppress exactly this item, so users select allow-list mode.
        policy.allowlist = true;
        assert!(policy.install(Upgrade::Stock));
        assert!(import_one(&mut store, &net, port, &policy));
        assert_eq!(
            count_matching(&mut store, port, &policy, &Stack::parse(&item(1)).unwrap()),
            Some(18)
        );
        assert_eq!(
            count_matching(
                &mut store,
                net.endpoints[0],
                &policy,
                &Stack::parse(&item(1)).unwrap()
            ),
            Some(2)
        );
        assert!(!import_one(&mut store, &net, port, &policy));

        // Opting in to VOID permits extraction of overstock items even when the
        // network cannot accept them. In ordinary mode a full network keeps all items.
        store.bins.insert(p(2), vec![Some(item(64))]);
        store.bins.insert(p(4), vec![Some(item(10))]);
        policy.patterns.clear();
        policy.allowlist = false;
        policy.upgrades.clear();
        assert!(!import_one(&mut store, &net, port, &policy));
        assert_eq!(
            count_matching(&mut store, port, &policy, &Stack::parse(&item(1)).unwrap()),
            Some(10)
        );
        assert!(policy.install(Upgrade::Void));
        assert!(!import_one(&mut store, &net, port, &policy));
        assert_eq!(
            count_matching(&mut store, port, &policy, &Stack::parse(&item(1)).unwrap()),
            Some(10)
        );
        assert_eq!(
            count_matching(
                &mut store,
                net.endpoints[0],
                &policy,
                &Stack::parse(&item(1)).unwrap()
            ),
            Some(64)
        );
    }

    #[test]
    fn stock_import_counts_components_according_to_the_filter_toggle() {
        let net = layout();
        let port = Endpoint {
            cable: p(3),
            target: p(4),
            face: 4,
            role: Role::Import,
        };
        let mut policy = Filter::defaults("storagenetwork:import_kabel");
        assert!(policy.add(&Stack::parse(&variant_item(15, "red")).unwrap()));
        policy.allowlist = true;
        assert!(policy.install(Upgrade::Stock));

        let mut by_type = Fake::default();
        by_type.bins.insert(p(2), vec![None]);
        by_type.bins.insert(
            p(4),
            vec![Some(variant_item(10, "red")), Some(variant_item(8, "blue"))],
        );
        // With component matching off, the two stacks form one 18-item reserve.
        // Only the three items above the target of 15 should move.
        assert!(import_one(&mut by_type, &net, port, &policy));
        assert_eq!(
            Stack::parse(by_type.bins[&p(2)][0].as_deref().unwrap())
                .unwrap()
                .count,
            3
        );

        let mut by_components = Fake::default();
        by_components.bins.insert(p(2), vec![None]);
        by_components.bins.insert(
            p(4),
            vec![Some(variant_item(10, "red")), Some(variant_item(8, "blue"))],
        );
        policy.nbt = true;
        // With component matching on, only the ten red items count toward the
        // red ghost's target. The blue variant must remain outside that reserve.
        assert!(!import_one(&mut by_components, &net, port, &policy));
        assert!(by_components.bins[&p(2)][0].is_none());
        assert_eq!(
            Stack::parse(by_components.bins[&p(4)][0].as_deref().unwrap())
                .unwrap()
                .count,
            10
        );
        assert_eq!(
            Stack::parse(by_components.bins[&p(4)][1].as_deref().unwrap())
                .unwrap()
                .count,
            8
        );
    }

    #[test]
    fn operation_upgrade_gates_on_actual_linked_count_and_honors_filter() {
        use crate::filter::Comparison;
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![Some(item(12)), Some(item(7))]);
        let mut policy = Filter::defaults("storagenetwork:import_kabel");
        let net = layout();
        assert!(policy.install(Upgrade::Operation));
        assert!(policy.configure_operation(&Stack::parse(&item(1)).unwrap()));
        policy.operation.as_mut().unwrap().limit = 20;
        assert!(operation_allows(&mut store, &net, &policy));
        policy.operation.as_mut().unwrap().limit = 19;
        assert!(!operation_allows(&mut store, &net, &policy));
        policy.operation.as_mut().unwrap().comparison = Comparison::Equal;
        assert!(operation_allows(&mut store, &net, &policy));
        policy.operation.as_mut().unwrap().comparison = Comparison::Greater;
        assert!(!operation_allows(&mut store, &net, &policy));

        // A filtered link contributes no count to an operation comparison.
        let mut filtered = layout();
        let mut denied = Filter::defaults("storagenetwork:filter_kabel");
        assert!(denied.add(&Stack::parse(&item(1)).unwrap()));
        filtered.filters.insert(filtered.endpoints[0].cable, denied);
        policy.operation.as_mut().unwrap().comparison = Comparison::Equal;
        policy.operation.as_mut().unwrap().limit = 0;
        assert!(operation_allows(&mut store, &filtered, &policy));
    }

    #[test]
    fn empty_export_allowlist_prevents_unauthorized_transfer() {
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![Some(item(11))]);
        store.bins.insert(p(4), vec![None]);
        let source = layout().endpoints[0];
        let target = Endpoint {
            cable: p(3),
            target: p(4),
            face: 4,
            role: Role::Export,
        };
        let empty_allowlist = Filter::defaults("storagenetwork:export_kabel");
        assert!(!transfer_one(
            &mut store,
            source,
            target,
            None,
            Some(&empty_allowlist),
            4
        ));
        assert_eq!(
            Stack::parse(store.bins[&p(2)][0].as_ref().unwrap())
                .unwrap()
                .count,
            11
        );
        assert!(store.bins[&p(4)][0].is_none());
    }

    #[test]
    fn filtered_link_hides_existing_items_and_refuses_deposit() {
        let mut net = layout();
        let mut filter = Filter::defaults("storagenetwork:filter_kabel");
        assert!(filter.add(&Stack::parse(&item(1)).unwrap()));
        net.filters.insert(net.endpoints[0].cable, filter);
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![Some(item(12)), None]);
        assert!(list(&mut store, &net).unwrap().is_empty());
        let left = insert_links(&mut store, &net, &item(5), false).unwrap();
        assert_eq!(Stack::parse(&left).unwrap().count, 5);
        assert_eq!(
            Stack::parse(store.bins[&p(2)][0].as_ref().unwrap())
                .unwrap()
                .count,
            12
        );
        assert!(store.bins[&p(2)][1].is_none());
    }

    struct PartialGone {
        first: moddedmc_api::Pos,
        accepted: u32,
    }
    impl Store for PartialGone {
        fn slots(&mut self, _: Endpoint) -> Option<u32> {
            None
        }
        fn stack(&mut self, _: Endpoint, _: u32) -> Option<Vec<u8>> {
            None
        }
        fn insert(&mut self, endpoint: Endpoint, stack: &[u8], simulate: bool) -> Option<Vec<u8>> {
            if endpoint.target != self.first {
                return None;
            }
            let requested = Stack::parse(stack)?;
            let moved = requested.count.min(3);
            if !simulate {
                self.accepted += moved;
            }
            requested.with_count(requested.count - moved)
        }
        fn transfer(&mut self, _: Endpoint, _: u32, _: &[u8], _: Endpoint, _: u32, _: u32) -> u32 {
            0
        }
    }

    #[test]
    fn disappearing_second_inventory_returns_precise_remainder_after_first_mutation() {
        let mut net = layout();
        net.endpoints.push(Endpoint {
            cable: p(3),
            target: p(4),
            face: 4,
            role: Role::Link,
        });
        let mut store = PartialGone {
            first: p(2),
            accepted: 0,
        };
        let remaining = insert_links(&mut store, &net, &item(10), false).unwrap();
        assert_eq!(Stack::parse(&remaining).unwrap().count, 7);
        assert_eq!(store.accepted, 3);
        assert_eq!(Stack::parse(&remaining).unwrap().count + store.accepted, 10);
    }

    #[test]
    fn hopper_never_deposits_into_the_hopper_that_offered_its_item() {
        let mut store = Fake::default();
        store.bins.insert(p(2), vec![None]);
        let net = layout();
        let incoming = item(1);
        let left = insert_links_except(&mut store, &net, &incoming, false, Some(p(2))).unwrap();
        assert_eq!(Stack::parse(&left).unwrap().count, 1);
        assert!(store.bins[&p(2)][0].is_none());
        let accepted = insert_links_except(&mut store, &net, &incoming, true, None).unwrap();
        assert!(accepted.is_empty());
        assert!(store.bins[&p(2)][0].is_none());
    }

    #[test]
    fn source_replaced_between_links_cannot_move_a_different_filtered_item() {
        let mut net = layout();
        let first = net.endpoints[0];
        let second = Endpoint {
            cable: p(3),
            target: p(4),
            face: 4,
            role: Role::Link,
        };
        net.endpoints.push(second);
        let red = Stack::parse(&variant_item(10, "red")).unwrap();
        let blue = variant_item(9, "blue");
        let mut allow_red = Filter::defaults("storagenetwork:filter_kabel");
        allow_red.allowlist = true;
        allow_red.nbt = true;
        assert!(allow_red.add(&red));
        net.filters.insert(first.cable, allow_red.clone());
        net.filters.insert(second.cable, allow_red);

        let source = Endpoint {
            cable: p(5),
            target: p(6),
            face: 1,
            role: Role::Import,
        };
        let mut store = Fake {
            replace_after_first_transfer: Some(blue.clone()),
            ..Fake::default()
        };
        store
            .bins
            .insert(source.target, vec![Some(red.raw.clone())]);
        store
            .bins
            .insert(first.target, vec![Some(variant_item(63, "red"))]);
        store.bins.insert(second.target, vec![None]);

        assert_eq!(move_into_links(&mut store, &net, source, 0, &red, 4), 1);
        let first_after = Stack::parse(store.bins[&first.target][0].as_deref().unwrap()).unwrap();
        assert_eq!(first_after.count, 64);
        assert_eq!(
            store.bins[&source.target][0].as_deref(),
            Some(blue.as_slice())
        );
        assert!(
            store.bins[&second.target][0].is_none(),
            "a freshly replaced blue item must not pass the red-item filter"
        );
    }
}
