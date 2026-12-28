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
        self, Container, Containers, LinkedInventoryTransfer, LinkedItemTransfer,
        MixedItemTransfer, NativeSlotCredit, NativeSlotDebit, Transfers,
    },
    content::{EntitySnapshot, World},
    inventory_menu::MenuKind,
    multi_entity_cas::Participant,
};

mod machines;
pub(crate) mod registered;

pub const MAX_SLOTS: usize = 65_536;

pub struct SlotCheckpoint<'a> {
    pub cable: moddedmc_api::Pos,
    pub expected_filter: &'a Filter,
    pub replacement_filter: &'a Filter,
    pub endpoint: Endpoint,
    pub slot: CheckpointSlot<'a>,
    pub moved: &'a [u8],
    pub insert: bool,
}

pub enum CheckpointSlot<'a> {
    Exact { index: u32, expected: &'a [u8] },
    Registered(Participant<'a>),
    LinkedRegistered(Participant<'a>),
}

pub struct Live<'a> {
    pub api: Containers,
    pub transfers: Transfers,
    pub mixed: MixedItemTransfer,
    pub machines: LinkedItemTransfer,
    pub world: World<'a>,
}

impl Live<'_> {
    pub fn in_world<'a>(&self, world: World<'a>) -> Live<'a> {
        Live {
            api: self.api,
            transfers: self.transfers,
            mixed: self.mixed,
            machines: self.machines,
            world,
        }
    }

    pub(crate) fn container(&self, endpoint: Endpoint) -> Option<Container<'_>> {
        self.api.at(self.world, endpoint.target, endpoint.face)
    }

    pub(crate) fn registered_snapshot(&self, endpoint: Endpoint) -> Option<EntitySnapshot> {
        (!endpoint.is_cradle())
            .then(|| self.world.entity_snapshot(endpoint.target))
            .flatten()
    }

    pub(crate) fn quote_take(
        &self,
        endpoint: Endpoint,
        slot: u32,
        item: &Stack,
        limit: u32,
    ) -> u32 {
        if limit == 0 {
            return 0;
        }
        if endpoint.is_cradle() {
            return cradle::plan(self.world, endpoint.target, item, limit, false)
                .map_or(0, |edit| edit.moved);
        }
        if let Some(before) = self.registered_snapshot(endpoint) {
            return registered::take_slot(self, endpoint, slot, item, before, limit)
                .map_or(0, |(_, paid)| paid.count);
        }
        self.container(endpoint)
            .and_then(|side| side.extract(slot, limit, true))
            .and_then(|raw| Stack::parse(&raw))
            .filter(|paid| paid.same_item(item) && paid.count <= limit)
            .map_or(0, |paid| paid.count)
    }

    pub(crate) fn quote_put(&self, target: Endpoint, item: &Stack, limit: u32) -> u32 {
        if let Some(before) = self.registered_snapshot(target) {
            return self
                .container(target)
                .and_then(|side| registered::put(&side, target.target, before, item, limit))
                .map_or(0, |(_, accepted)| accepted);
        }
        let Some(raw) = item.with_count(limit) else {
            return 0;
        };
        self.insert(target, &raw, true).map_or(0, |remainder| {
            if remainder.is_empty() {
                limit
            } else {
                Stack::parse(&remainder)
                    .filter(|rest| rest.same_item(item) && rest.count <= limit)
                    .map_or(0, |rest| limit - rest.count)
            }
        })
    }

    fn portable(&self, endpoint: Endpoint) -> Option<cradle::View> {
        cradle::view(self.world, endpoint.target)
    }

    pub fn slots(&self, endpoint: Endpoint) -> Option<u32> {
        if endpoint.is_cradle() {
            return u32::try_from(self.portable(endpoint)?.rows.len() + 1).ok();
        }
        self.container(endpoint)?.slots()
    }
    pub fn stack(&self, endpoint: Endpoint, slot: u32) -> Option<Vec<u8>> {
        if endpoint.is_cradle() {
            // Slot zero is the combined insertion route. Other slots are read-only samples.
            let index = slot.checked_sub(1)? as usize;
            return Some(self.portable(endpoint)?.rows.get(index)?.0.raw.clone());
        }
        self.container(endpoint)?.stack(slot)
    }
    pub(crate) fn insert(
        &self,
        endpoint: Endpoint,
        stack: &[u8],
        simulate: bool,
    ) -> Option<Vec<u8>> {
        if endpoint.is_cradle() {
            let item = Stack::parse(stack)?;
            let Some(edit) = cradle::plan(self.world, endpoint.target, &item, item.count, true)
            else {
                // A missing or unreadable carrier is not proof that storage is full.
                if simulate && !cradle::readable(self.world, endpoint.target) {
                    return None;
                }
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
    pub fn insert_slot(
        &self,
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

/// Pay a direct player gesture from one live sided slot or mounted carrier.
/// This does not open a menu or bypass either provider's durable custody path.
pub(crate) fn deliver_entry(
    api: crate::Runtime,
    world: World<'_>,
    player: &Player<'_>,
    entry: &Entry<'_>,
    wanted: u32,
) -> u32 {
    deliver_entry_scoped(api, world, player, entry, wanted, false)
}

pub(crate) fn deliver_terminal_entry(
    api: crate::Runtime,
    world: World<'_>,
    player: &Player<'_>,
    entry: &Entry<'_>,
    wanted: u32,
) -> u32 {
    deliver_entry_scoped(api, world, player, entry, wanted, true)
}

fn deliver_entry_scoped(
    api: crate::Runtime,
    world: World<'_>,
    player: &Player<'_>,
    entry: &Entry<'_>,
    wanted: u32,
    serial: bool,
) -> u32 {
    with_storage(world, entry.dimension, |source| {
        if entry.endpoint.is_cradle() {
            let edit = cradle::plan(source, entry.endpoint.target, &entry.item, wanted, false)?;
            let stack = entry.item.with_count(edit.moved)?;
            return edit
                .settle(
                    source,
                    api.linked
                        .content
                        .to_inventory(source, player, edit.participant(), &stack),
                )
                .then_some(edit.moved);
        }
        if let Some(before) = source.entity_snapshot(entry.endpoint.target) {
            let (edit, paid) = if serial && entry.dimension.is_some() {
                registered::take_snapshot(source, entry, before, u8::try_from(wanted).ok()?)
            } else {
                registered::take(&crate::live(api, source), entry, before, wanted)
            }?;
            return api
                .linked
                .content
                .to_inventory(source, player, edit.at(), &paid.raw)
                .then_some(paid.count);
        }
        let debit = native_debit(source, entry, wanted)?;
        let count = u32::from(debit.count);
        containers::require_native_container_deliveries()
            .ok()?
            .to_inventory(source, player, debit)
            .then_some(count)
    })
    .flatten()
    .unwrap_or_default()
}

/// Settle one ingredient from the registered provider's actual sided plan
/// into the crafting archive. A virtual slot is never a native slot.
pub(crate) fn take_registered_to_archive(
    store: &Live<'_>,
    entry: &Entry<'_>,
    before: moddedmc_api::content::EntitySnapshot,
    archive: moddedmc_api::block_output::ArchiveEdit<'_>,
) -> bool {
    let planned = if entry.dimension.is_some() {
        // The crafting request runs in the root owner's serial callback;
        // do not borrow the other world's live inventory provider.
        registered::take_snapshot(store.world, entry, before, 1)
    } else {
        registered::take(store, entry, before, 1)
    };
    let Some((edit, paid)) = planned else {
        return false;
    };
    paid.count == 1
        && moddedmc_api::multi_entity_cas::require_archive()
            .is_ok_and(|cas| cas.compare_archive(store.world, &[edit.at()], archive))
}

pub fn linked_list<'a>(store: &Live<'_>, net: &'a Network) -> Option<Vec<Entry<'a>>> {
    linked_entries(store, net, RemoteView::Legacy)
}

pub fn terminal_list<'a>(store: &Live<'_>, net: &'a Network) -> Option<Vec<Entry<'a>>> {
    linked_entries(store, net, RemoteView::Terminal)
}

pub fn processing_list<'a>(store: &Live<'_>, net: &'a Network) -> Option<Vec<Entry<'a>>> {
    linked_entries(store, net, RemoteView::Processing)
}

#[derive(Clone, Copy)]
enum RemoteView {
    Legacy,
    Terminal,
    Automation,
    Processing,
}

fn linked_entries<'a>(
    store: &Live<'_>,
    net: &'a Network,
    remote_view: RemoteView,
) -> Option<Vec<Entry<'a>>> {
    let mut entries = Vec::new();
    let mut visited = 0usize;
    for link in net.links(store.world) {
        with_storage(store.world, link.dimension, |world| {
            list_link(
                &store.in_world(world),
                link,
                &mut visited,
                &mut entries,
                remote_view,
            )
        })??;
    }
    Some(entries)
}

fn list_link<'a>(
    store: &Live<'_>,
    Link {
        endpoint,
        dimension,
        filter,
    }: Link<'a>,
    visited: &mut usize,
    entries: &mut Vec<Entry<'a>>,
    remote_view: RemoteView,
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
    if !matches!(remote_view, RemoteView::Legacy)
        && dimension.is_some()
        && let Some(view) = registered::view_snapshot(store.world, endpoint)
    {
        *visited = visited.checked_add(view.slots as usize)?;
        if *visited > MAX_SLOTS {
            return None;
        }
        for (slot, raw) in view.occupied {
            let item = Stack::parse(&raw)?;
            if filter.is_none_or(|filter| filter.allows(&item)) {
                entries.push(Entry {
                    dimension,
                    endpoint,
                    slot,
                    available: u64::from(item.count),
                    item,
                });
            }
        }
        return Some(());
    }
    if dimension.is_some() && store.registered_snapshot(endpoint).is_some() {
        match remote_view {
            // A refused provider is unknown, not zero for an Operation threshold.
            RemoteView::Automation => return None,
            // Known payable stock may still satisfy the whole processing row.
            // Never use the unknown foreign provider's legacy callback.
            RemoteView::Processing => return Some(()),
            _ => (),
        }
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

/// Linked occupancy, shared by the Root comparator and its empty-hand inspection.
/// Ghost filters do not hide occupied slots from the fullness calculation.
pub fn occupancy(store: &Live<'_>, net: &Network) -> Option<(u64, u64)> {
    let mut total = 0u64;
    let mut filled = 0u64;
    let mut visited = 0usize;
    for link in net.links(store.world) {
        with_storage(store.world, link.dimension, |world| {
            let store = store.in_world(world);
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
    Some((filled, total))
}

pub fn comparator_signal(store: &Live<'_>, net: &Network) -> Option<u8> {
    let (filled, total) = occupancy(store, net)?;
    Some(if total == 0 || filled == 0 {
        0
    } else {
        (filled * 14 / total + 1) as u8
    })
}

/// Insert through linked chests in a stable order. The returned remainder is what remains
/// owned by the caller. Never infer acceptance from a successful call alone.
pub fn insert_links(
    store: &Live<'_>,
    net: &Network,
    original: &[u8],
    simulate: bool,
) -> Option<Vec<u8>> {
    insert_links_except(store, net, original, simulate, None)
}

/// Exclude the external inventory currently offering the item. This avoids recursive
/// hopper-to-network-to-same-hopper transfers while the host owns the source inventory.
pub fn insert_links_except(
    store: &Live<'_>,
    net: &Network,
    original: &[u8],
    simulate: bool,
    exclude: Option<moddedmc_api::Pos>,
) -> Option<Vec<u8>> {
    let source = Stack::parse(original)?;
    let mut remainder = original.to_vec();
    for link in net.links(store.world) {
        if remainder.is_empty() {
            break;
        }
        if (link.dimension.is_none() && Some(link.endpoint.target) == exclude)
            || link.filter.is_some_and(|filter| !filter.allows(&source))
        {
            continue;
        }
        // A disappearing later handler cannot undo a deposit at an earlier link.
        let Some(next) = with_storage(store.world, link.dimension, |world| {
            store
                .in_world(world)
                .insert(link.endpoint, &remainder, simulate)
        })
        .flatten() else {
            return (!simulate).then_some(remainder);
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

/// Exchange's native push simulation checks the same pure admission as the
/// actual one-item transaction. This call does not release any item.
pub(crate) fn terminal_accepts_one(
    store: &Live<'_>,
    net: &Network,
    item: &Stack,
    exclude: Option<moddedmc_api::Pos>,
) -> bool {
    net.links(store.world).into_iter().any(|link| {
        if (link.dimension.is_none() && Some(link.endpoint.target) == exclude)
            || link.filter.is_some_and(|filter| !filter.allows(item))
        {
            return false;
        }
        with_storage(store.world, link.dimension, |world| {
            let target = store.in_world(world);
            if link.dimension.is_some()
                && let Some(before) = target.registered_snapshot(link.endpoint)
            {
                return registered::put_snapshot(world, link.endpoint, before, item, 1)
                    .is_some_and(|(_, count)| count == 1);
            }
            target
                .insert(link.endpoint, &item.raw, true)
                .is_some_and(|remainder| remainder.is_empty())
        }) == Some(true)
    })
}

pub enum Credit<'a> {
    Native(NativeSlotCredit<'a>),
    Content { cell: Participant<'a>, count: u32 },
}
impl<'a> Credit<'a> {
    pub fn count(&self) -> u32 {
        match self {
            Self::Native(slot) => u32::from(slot.count),
            Self::Content { count, .. } => *count,
        }
    }

    pub fn destination(self) -> containers::LinkedItemEnd<'a> {
        match self {
            Self::Content { cell, .. } => containers::LinkedItemEnd::Content(cell),
            Self::Native(slot) => containers::LinkedItemEnd::Native {
                position: slot.position,
                state: slot.state,
                face: slot.face,
                slot: slot.slot,
                expected: slot.expected,
            },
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
    commit: impl FnMut(World<'_>, Credit<'_>, &[u8], u32) -> bool,
) -> u32 {
    deposit_inventories(store, net, item, limit, DepositScope::Ordinary, commit)
}

pub fn terminal_deposit(
    store: &Live<'_>,
    net: &Network,
    item: &Stack,
    limit: u32,
    commit: impl FnMut(World<'_>, Credit<'_>, &[u8], u32) -> bool,
) -> u32 {
    deposit_inventories(store, net, item, limit, DepositScope::Terminal, commit)
}

type RegisteredPickup<'a> = dyn FnMut(World<'_>, Link<'_>, EntitySnapshot, u32, u32) -> u32 + 'a;

enum DepositScope<'a> {
    Ordinary,
    Terminal,
    Pickup(&'a mut RegisteredPickup<'a>),
}

/// Keep the original ordered Links, native slots, and Cradles. A genuine
/// pickup may additionally pay an opted-in far registered owner without
/// calling its foreign live callback.
pub(crate) fn pickup_deposit(
    store: &Live<'_>,
    net: &Network,
    item: &Stack,
    mut registered: impl FnMut(World<'_>, Link<'_>, EntitySnapshot, u32, u32) -> u32,
    commit: impl FnMut(World<'_>, Credit<'_>, &[u8], u32) -> bool,
) -> u32 {
    deposit_inventories(
        store,
        net,
        item,
        item.count,
        DepositScope::Pickup(&mut registered),
        commit,
    )
}

fn deposit_inventories(
    store: &Live<'_>,
    net: &Network,
    item: &Stack,
    limit: u32,
    mut scope: DepositScope<'_>,
    mut commit: impl FnMut(World<'_>, Credit<'_>, &[u8], u32) -> bool,
) -> u32 {
    let mut moved = 0;
    let mut visited = 0;
    let limit = limit.min(item.count);
    for link in net.links(store.world) {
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
                        commit(
                            world,
                            Credit::Content {
                                cell: edit.participant(),
                                count: edit.moved,
                            },
                            &part,
                            item.count - moved,
                        ),
                    )
                {
                    moved += edit.moved;
                }
                return Some(());
            }
            if let Some(before) = store.world.entity_snapshot(endpoint.target) {
                if let (Some(_), DepositScope::Pickup(pay)) = (link.dimension, &mut scope) {
                    moved += pay(world, link, before, limit - moved, item.count - moved);
                    return Some(());
                }
                let quote = if matches!(scope, DepositScope::Terminal) && link.dimension.is_some() {
                    registered::put_snapshot(world, endpoint, before, item, limit - moved)
                } else {
                    store.container(endpoint).and_then(|target| {
                        registered::put(&target, endpoint.target, before, item, limit - moved)
                    })
                };
                if let Some((edit, count)) = quote
                    && let Some(part) = item.with_count(count)
                    && commit(
                        world,
                        Credit::Content {
                            cell: edit.at(),
                            count,
                        },
                        &part,
                        item.count - moved,
                    )
                {
                    moved += count;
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
    store: &Live<'_>,
    net: &Network,
    expected: &Stack,
    request: RequestAmount,
    stack_limit: u32,
    delivery: Delivery<'_>,
) -> u32 {
    let Some(mut entries) = terminal_list(store, net) else {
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
        let view = containers::CatalogueView {
            player: &delivery.player,
            menu: delivery.menu,
            cursor: &cursor,
        };
        let paid = with_storage(store.world, entry.dimension, |world| {
            if entry.endpoint.is_cradle() {
                let edit = cradle::plan(
                    world,
                    entry.endpoint.target,
                    expected,
                    u32::from(count),
                    false,
                )?;
                let moved = expected.with_count(edit.moved)?;
                return edit
                    .settle(
                        world,
                        delivery.transfer.content.withdraw(
                            world,
                            view,
                            edit.participant(),
                            &moved,
                            delivery.into_inventory,
                        ),
                    )
                    .then_some(edit.moved);
            }
            if let Some(before) = world.entity_snapshot(entry.endpoint.target) {
                let (edit, paid) = if entry.dimension.is_some() {
                    registered::take_snapshot(world, &entry, before, count)
                } else {
                    registered::take(&store.in_world(world), &entry, before, u32::from(count))
                }?;
                return delivery
                    .transfer
                    .content
                    .withdraw(world, view, edit.at(), &paid.raw, delivery.into_inventory)
                    .then_some(paid.count);
            }
            let debit = native_debit(world, &entry, u32::from(count))?;
            let amount = u32::from(debit.count);
            delivery
                .transfer
                .withdraw
                .withdraw(
                    world,
                    &delivery.player,
                    delivery.menu,
                    debit,
                    &cursor,
                    delivery.into_inventory,
                )
                .then_some(amount)
        })
        .flatten();
        let Some(paid) = paid else { continue };
        delivered += paid;
        if !delivery.into_inventory {
            let Some(next) = expected.with_count(held + delivered) else {
                break;
            };
            cursor = next;
        }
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

/// Import counts exact stock, even when the cable accepts matching IDs with
/// different components. Export retains its existing filter policy.
#[derive(Clone, Copy)]
enum StockMatch<'a> {
    ImportExact,
    ExportPolicy(&'a Filter),
}

impl StockMatch<'_> {
    fn accepts(self, current: &Stack, item: &Stack) -> bool {
        match self {
            Self::ImportExact => current.same_item(item),
            Self::ExportPolicy(policy) => policy.matches(current, item),
        }
    }
}

/// Read the complete attached inventory before applying a stock threshold. A
/// per-slot comparison would overfill a chest containing the same item in
/// several slots, or drain it below the configured import reserve.
fn count_matching(
    store: &Live<'_>,
    endpoint: Endpoint,
    matching: StockMatch<'_>,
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
            if matching.accepts(&current, item) {
                total = total.checked_add(current.count)?;
            }
        }
    }
    Some(total)
}

/// OP upgrade evaluates the entire linked network rather than only one container
/// slot. Filtering and deduplicated link views match what the request terminal sees.
pub fn operation_allows(store: &Live<'_>, net: &Network, policy: &Filter) -> bool {
    operation_allows_in(store, net, policy, RemoteView::Legacy)
}

pub fn linked_operation_allows(store: &Live<'_>, net: &Network, policy: &Filter) -> bool {
    operation_allows_in(store, net, policy, RemoteView::Automation)
}

fn operation_allows_in(
    store: &Live<'_>,
    net: &Network,
    policy: &Filter,
    remote_view: RemoteView,
) -> bool {
    if !policy.has_upgrade(Upgrade::Operation) {
        return true;
    }
    let Some(sample) = policy.operation.item.as_ref() else {
        return true;
    };
    let Some(entries) = linked_entries(store, net, remote_view) else {
        return false;
    };
    let mut count = 0u64;
    for entry in entries {
        if policy.matches(&entry.item, sample) {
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
fn move_slots(
    store: &Live<'_>,
    (source, source_slot): (Endpoint, u32),
    expected_item: &Stack,
    destination: &Live<'_>,
    target: Endpoint,
    requested: u32,
) -> u32 {
    if requested == 0
        || (source.target == target.target
            && store.world.dimension_id() == destination.world.dimension_id())
    {
        return 0;
    }
    let same_world = store.world.dimension_id() == destination.world.dimension_id();
    let registered_source = store.registered_snapshot(source).is_some();
    let registered_target = destination.registered_snapshot(target).is_some();
    let use_plans =
        !source.is_cradle() && !target.is_cradle() && (registered_source || registered_target);
    let foreign_source = !same_world && registered_source && source.role != Role::Import;
    let foreign_target = !same_world && registered_target && target.role != Role::Export;
    if (foreign_source || foreign_target) && !use_plans {
        return 0;
    }
    let source_stack = || {
        if foreign_source {
            registered::view_snapshot(store.world, source)?
                .occupied
                .into_iter()
                .find_map(|(slot, raw)| (slot == source_slot).then_some(raw))
        } else {
            store.stack(source, source_slot)
        }
    };
    // An opted-in foreign provider chooses the destination slot from its full
    // exact plan. Never ask its foreign live slot view, even for enumeration.
    let slots = if foreign_target {
        1
    } else {
        let Some(slots) = destination.slots(target) else {
            return 0;
        };
        if slots as usize > MAX_SLOTS {
            return 0;
        }
        slots
    };
    let Some(initial) = source_stack().and_then(|bytes| Stack::parse(&bytes)) else {
        return 0;
    };
    if !initial.same_item(expected_item) {
        return 0;
    }
    let mut moved = 0u32;
    let combined_target = target.is_cradle() || (use_plans && registered_target);
    for target_slot in 0..if combined_target { 1 } else { slots } {
        let remaining = requested - moved;
        if remaining == 0 {
            break;
        }
        let Some(preimage) = source_stack() else {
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
        let count = if use_plans {
            store.transfer_registered(
                (source, source_slot),
                &original,
                destination,
                (target, target_slot),
                amount,
            )
        } else {
            store.transfer(
                (source, source_slot),
                &original,
                destination,
                (target, target_slot),
                amount,
            )
        }
        .unwrap_or(0);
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
fn move_into_links(
    store: &Live<'_>,
    net: &Network,
    source: Endpoint,
    slot: u32,
    item: &Stack,
    amount: u32,
) -> u32 {
    let mut moved = 0u32;
    for link in net.links(store.world) {
        if moved == amount {
            break;
        }
        if link.filter.is_some_and(|filter| !filter.allows(item)) {
            continue;
        }
        moved += with_storage(store.world, link.dimension, |world| {
            move_slots(
                store,
                (source, slot),
                item,
                &store.in_world(world),
                link.endpoint,
                amount - moved,
            )
        })
        .unwrap_or(0);
    }
    moved
}

/// Only discard the unaccepted part of this import. A rejected transfer
/// (stale slot, busy world) can still have room, so simulate the remainder
/// again. The exact cable snapshot guards the opt-in and its filter settings.
fn void_surplus(
    store: &Live<'_>,
    net: &Network,
    (source, slot): (Endpoint, u32),
    (policy, cable): (&Filter, &EntitySnapshot),
    item: &Stack,
    moved: u32,
    surplus: u32,
) -> Option<bool> {
    if net.local.missing_link
        || net.remote.values().any(|segment| segment.missing_link)
        || !crate::receiver::bindings_settled()
        || !policy.enabled(store.world.has_neighbor_signal(source.cable))
    {
        return None;
    }
    let eligible: Vec<_> = net
        .links(store.world)
        .into_iter()
        .filter(|link| {
            !(link.dimension.is_none() && link.endpoint.target == source.target)
                && link.filter.is_none_or(|filter| filter.allows(item))
        })
        .collect();
    // Do not interpret a collapsed Receiver path as a full or intentionally
    // empty network while an importer has an active paid Void Upgrade.
    if eligible.is_empty() && !net.remote.is_empty() {
        return None;
    }
    let foreign = eligible.iter().any(|link| {
        link.dimension.is_some()
            && with_storage(store.world, link.dimension, |world| {
                store
                    .in_world(world)
                    .registered_snapshot(link.endpoint)
                    .is_some()
            })
            .unwrap_or(true)
    });
    let offered = item.with_count(surplus)?;
    if !foreign {
        let left = insert_links_except(store, net, &offered, true, Some(source.target))?;
        let remaining = Stack::parse(&left)?;
        if remaining.count != surplus || !item.same_item(&remaining) {
            return None;
        }
    }
    let mut state = [crate::content::UNLOADED_STATE];
    if !store.world.read(&[source.target], &mut state) || state[0] == crate::content::UNLOADED_STATE
    {
        return None;
    }
    let container = store.container(source)?;
    let current = Stack::parse(&container.stack(slot)?)?;
    if current.count != item.count.checked_sub(moved)? || !current.same_item(item) {
        return None;
    }
    if policy.has_upgrade(Upgrade::Stock)
        && policy.import_stock_surplus(
            item,
            count_matching(store, source, StockMatch::ImportExact, item)?,
        ) < surplus
    {
        return None;
    }
    if foreign {
        // Only the one exact opted-in far Link may authorize this debit. A
        // missing owner or another compatible receiver can never fund the Void.
        let [link] = eligible.as_slice() else {
            return None;
        };
        if store.registered_snapshot(source).is_some()
            || (policy.has_upgrade(Upgrade::Stock)
                && policy.import_stock_surplus(item, current.count) < surplus)
        {
            return None;
        }
        return registered::void_far(
            store,
            net,
            *link,
            (source, cable),
            containers::LinkedItemDebit {
                container: &container,
                slot,
                expected_state: state[0],
                expected: &current.raw,
                removed: &offered,
            },
        );
    }
    Some(containers::require_guarded_item_debit().ok()?.compare(
        &container,
        slot,
        state[0],
        &current.raw,
        &offered,
        false,
        &[Participant {
            position: source.cable,
            expected: cable,
            replacement: &cable.nbt,
        }],
    ))
}

/// Import one eligible source slot per interval, respecting its stock reserve.
pub fn import_one(
    store: &Live<'_>,
    net: &Network,
    source: Endpoint,
    policy: &Filter,
    cable: &EntitySnapshot,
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
            let Some(count) = count_matching(store, source, StockMatch::ImportExact, &item) else {
                return false;
            };
            policy.import_stock_surplus(&item, count)
        } else {
            u32::MAX
        };
        let count = item.count.min(policy.transfer_rate()).min(reserve);
        if count == 0 {
            continue;
        }
        let moved = move_into_links(store, net, source, slot, &item, count);
        if moved < count
            && policy.has_upgrade(Upgrade::Void)
            && void_surplus(
                store,
                net,
                (source, slot),
                (policy, cable),
                &item,
                moved,
                count - moved,
            )
            .unwrap_or(false)
        {
            return true;
        }
        if moved > 0 {
            return true;
        }
    }
    false
}

/// Check the stock reserve on the machine side, even when its supply
/// comes from a different dimension.
pub fn export_one(store: &Live<'_>, net: &Network, target: Endpoint, policy: &Filter) -> bool {
    net.links(store.world).into_iter().any(|link| {
        with_storage(store.world, link.dimension, |world| {
            transfer_one(&store.in_world(world), link, store, target, policy)
        })
        .unwrap_or(false)
    })
}

fn transfer_one(
    store: &Live<'_>,
    link: Link<'_>,
    destination: &Live<'_>,
    target: Endpoint,
    policy: &Filter,
) -> bool {
    let source = link.endpoint;
    if link.dimension.is_none() && source.target == target.target {
        return false;
    }
    use std::ops::ControlFlow::{Break, Continue};
    let mut transfer = |(slot, raw): (u32, Vec<u8>)| {
        let Some(stack) = Stack::parse(&raw) else {
            return Continue(());
        };
        if link.filter.is_some_and(|filter| !filter.allows(&stack)) || !policy.allows(&stack) {
            return Continue(());
        }
        // DEFAULT_ITEMS_PER=4, SINGLE=1, STACK=64; the port policy sets this limit.
        let mut amount = stack.count.min(policy.transfer_rate().min(64));
        if policy.has_upgrade(Upgrade::Stock) {
            let desired = policy.stock_target(&stack);
            let Some(have) = count_matching(
                destination,
                target,
                StockMatch::ExportPolicy(policy),
                &stack,
            ) else {
                return Break(false);
            };
            amount = amount.min(desired.saturating_sub(have));
        }
        if amount > 0 && move_slots(store, (source, slot), &stack, destination, target, amount) > 0
        {
            Break(true)
        } else {
            Continue(())
        }
    };
    let result = if link.dimension.is_some() && store.registered_snapshot(source).is_some() {
        let Some(view) = registered::view_snapshot(store.world, source) else {
            return false;
        };
        view.occupied
            .into_iter()
            .filter(|(slot, _)| *slot < 256)
            .try_for_each(&mut transfer)
    } else {
        let Some(count) = store.slots(source) else {
            return false;
        };
        (0..count.min(256))
            .filter_map(|slot| Some((slot, store.stack(source, slot)?)))
            .try_for_each(&mut transfer)
    };
    matches!(result, Break(true))
}

#[test]
fn import_stock_quotas_and_void_rechecks_keep_exact_components() {
    let stack = |count, marker| {
        let raw = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:iron_ingot",
            "count": count,
            "components": {"minecraft:custom_data": {"Marker": marker}}
        }))
        .unwrap();
        Stack::parse(&raw).unwrap()
    };
    let sample = stack(5i32, 1i32);
    let exact = stack(2i32, 1i32);
    let later = stack(4i32, 1i32);
    let alternate = stack(12i32, 2i32);
    let available = [&exact, &later, &alternate];
    let count = |matching: StockMatch<'_>, item: &Stack| {
        available
            .iter()
            .filter(|current| matching.accepts(current, item))
            .map(|current| current.count)
            .sum::<u32>()
    };
    let mut policy = Filter::defaults("storagenetwork:import_filter_kabel");
    policy.allowlist = true;
    assert!(policy.add(&sample));

    // A loose filter can admit both component variants, without borrowing
    // the sample's reserve or counting the other variant's stock.
    assert!(policy.allows(&exact));
    assert!(policy.allows(&alternate));
    assert_eq!(count(StockMatch::ImportExact, &exact), 6);
    assert_eq!(count(StockMatch::ImportExact, &alternate), 12);
    assert_eq!(policy.import_stock_surplus(&exact, 6), 1);
    assert_eq!(policy.import_stock_surplus(&alternate, 12), 12);
    assert_eq!(policy.stock_target(&alternate), 5);
    assert_eq!(count(StockMatch::ExportPolicy(&policy), &exact), 18);

    // After one genuine matching transfer only the five reserved items
    // remain. Neither another variant nor a same-item count in another
    // slot can authorize extra Void removal through the per-slot guard.
    assert_eq!(policy.import_stock_surplus(&exact, 5), 0);
    assert_eq!(policy.import_stock_surplus(&exact, 4), 0);
    assert_eq!(policy.import_stock_surplus(&exact, exact.count), 0);

    policy.nbt = true;
    assert!(policy.allows(&exact));
    assert!(!policy.allows(&alternate));
    assert_eq!(count(StockMatch::ImportExact, &exact), 6);
    assert_eq!(policy.import_stock_surplus(&exact, 6), 1);
    assert_eq!(count(StockMatch::ExportPolicy(&policy), &exact), 6);
    assert_eq!(policy.stock_target(&alternate), 0);
}
