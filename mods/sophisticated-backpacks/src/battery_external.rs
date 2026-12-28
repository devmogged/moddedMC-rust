//! FE capabilities for placed and carried backpacks. The archive is the
//! only owner of battery balances, including batteries inside Inception.
use super::*;
use moddedmc_api::{
    Pos, abi, multi_entity_cas,
    player_transactions::InventorySnapshot,
    services::{
        self, carried_energy, energy_world,
        item_energy::{self, Energy},
        stationary_energy::{self, BOTH, Sink, StoreQuote, settlement},
    },
};

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    // Create provides the optional stationary capability registry.
    if let Ok(service) = stationary_energy::require() {
        let ids: Vec<_> = TIERS
            .iter()
            .map(|(name, _, _, _)| format!("{NS}{name}_block"))
            .collect();
        let guarded_pairs = settlement::guarded_archive_pair_available();
        for id in &ids {
            if !service.declare_identified(id, access, transfer, quote)
                || !service.declare_extractor(id, extract_to)
                || (guarded_pairs && !settlement::declare::<PlacedBattery>(id))
            {
                return Err(RegistrationError::InvalidDefinition);
            }
        }
        if guarded_pairs {
            let blocks: Vec<_> = ids.iter().map(String::as_str).collect();
            if !settlement::group::declare::<PlacedBattery>(&blocks) {
                return Err(RegistrationError::InvalidDefinition);
            }
        }
    }

    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: this immutable process-lifetime table implements carried energy v1.
    unsafe {
        services.publish(
            reg,
            "sophisticated-backpacks:carried_energy",
            carried_energy::VERSION,
            (&raw const CARRIED).cast(),
        )
    }
}

static CARRIED: carried_energy::Table = carried_energy::Table {
    size: size_of::<carried_energy::Table>(),
    inspect: inspect_carried,
    exchange_item,
    exchange_block,
};

struct Carried {
    key: Key,
    before: Vec<u8>,
    store: Store,
    snapshot: InventorySnapshot,
    root: u64,
}

impl Carried {
    fn observed(world: World<'_>, player: Entity<'_>, slot: carried_energy::Slot) -> Option<Self> {
        let host = HOST.get()?;
        let key = *KEY.get()?;
        let snapshot = host.transfers.snapshot(player)?;
        let expected = exact_slot(&snapshot, slot)?;
        let (id, tier) = single_bag(expected)?;
        let before = host.transfers.read(world, key)??;
        let store = Store::decode(&before)?;
        let root = store.canonical(id);
        if !worn::unique(world, player, &snapshot.slots, id, tier)
            || store.placed.contains_key(&id)
            || store.nested(id)
            || !no_foreign_carrier(world, Some(player), id)
            || ACTIVE.lock().ok()?.contains_key(&root)
        {
            return None;
        }
        Some(Self {
            key,
            before,
            store,
            snapshot,
            root,
        })
    }
}

fn exact_slot(snapshot: &InventorySnapshot, slot: carried_energy::Slot) -> Option<&[u8]> {
    let observed = snapshot.slots.get(slot.index as usize)?;
    if slot.expected.len == 0
        || slot.expected.len > abi::MAX_STACK_BYTES
        || slot.expected.ptr.is_null()
    {
        return None;
    }
    // SAFETY: the provider invocation lends the exact snapshot bytes for this call.
    (observed.as_slice() == unsafe { slot.expected.bytes() }).then_some(observed)
}

unsafe fn with_carried<T>(
    raw: abi::WorldRef,
    player_id: i32,
    slot: carried_energy::Slot,
    call: impl FnOnce(World<'_>, Entity<'_>, Carried) -> Option<T>,
) -> Option<T> {
    // SAFETY: the ABI caller lends a live world and both borrowed slot images.
    unsafe {
        services::with_borrowed_world(raw, |world| {
            let _guard = STORE_LOCK.try_lock().ok()?;
            HOST.get()?
                .entities
                .with_entity(world, player_id, |player| {
                    let carried = Carried::observed(world, player, slot)?;
                    call(world, player, carried)
                })?
        })
    }?
}

unsafe extern "C" fn inspect_carried(
    raw: abi::WorldRef,
    player: i32,
    slot: carried_energy::Slot,
    out: *mut Energy,
) -> bool {
    // SAFETY: the caller lends a writable output pointer for the call.
    let Some(out) = (unsafe { out.as_mut() }) else {
        return false;
    };
    // SAFETY: forwarding the borrowed world and exact carrier image.
    let inspection = unsafe {
        with_carried(raw, player, slot, |_, _, carried| {
            let batteries = carried_batteries(&carried.store, carried.root);
            if batteries.is_empty() {
                return None;
            }
            let (capacity, stored) =
                batteries
                    .iter()
                    .fold((0_i32, 0_i32), |(cap, stored), (_, _, battery)| {
                        (
                            cap.saturating_add(battery.cap as i32),
                            stored.saturating_add(battery.state.stored as i32),
                        )
                    });
            Some(Energy {
                capacity,
                stored,
                can_receive: batteries
                    .iter()
                    .any(|(_, _, b)| b.rate > 0 && b.available(true) > 0),
                can_extract: batteries
                    .iter()
                    .any(|(_, _, b)| b.rate > 0 && b.available(false) > 0),
            })
        })
    };
    let Some(inspection) = inspection else {
        return false;
    };
    *out = inspection;
    true
}

unsafe extern "C" fn exchange_item(
    raw: abi::WorldRef,
    player: i32,
    carrier: carried_energy::Slot,
    other: carried_energy::Slot,
    amount: i64,
    receive: bool,
) -> i64 {
    if amount <= 0 || carrier.index == other.index {
        return 0;
    }
    // SAFETY: the world and both exact item preimages live through this call.
    unsafe {
        with_carried(raw, player, carrier, |world, player, mut carried| {
            let item = exact_slot(&carried.snapshot, other)?;
            let id = single_item_id(item)?;
            let provider = item_energy::for_item(&id)?;
            let quote = total(&carried_plan(
                &carried.store,
                carried.root,
                amount,
                receive,
            )?);
            let (moved, replacement) =
                provider.transfer(item, i32::try_from(quote).ok()?, !receive, false)?;
            let replacement = replacement?;
            if moved <= 0 || single_item_id(&replacement).as_deref() != Some(&id) {
                return None;
            }
            let moved = i64::from(moved);
            let edits = carried_plan(&carried.store, carried.root, moved, receive)?;
            if total(&edits) != moved || !apply(&mut carried.store, &edits) {
                return None;
            }
            let mut slots = carried.snapshot.slots.clone();
            slots[other.index as usize] = replacement;
            transfers::commit(
                world,
                player,
                HOST.get()?,
                carried.key,
                Some(&carried.before),
                &carried.store,
                &carried.snapshot,
                &slots,
                None,
                None,
            )?
            .then_some(moved)
        })
    }
    .unwrap_or(0)
}

unsafe extern "C" fn exchange_block(
    raw: abi::WorldRef,
    player: i32,
    carrier: carried_energy::Slot,
    block: carried_energy::Cell,
    amount: i64,
    receive: bool,
) -> i64 {
    if amount <= 0
        || block.face >= 6
        || block.entity.len == 0
        || block.entity.len > abi::MAX_BLOCK_ENTITY_BYTES
        || block.entity.ptr.is_null()
    {
        return 0;
    }
    // SAFETY: the world, carrier and block preimages live through this call.
    unsafe {
        with_carried(raw, player, carrier, |world, player, mut carried| {
            let edits = carried_plan(&carried.store, carried.root, amount, receive)?;
            if total(&edits) != amount || !apply(&mut carried.store, &edits) {
                return None;
            }
            let expected = content::EntitySnapshot {
                state: block.state,
                incarnation: block.incarnation,
                nbt: block.entity.bytes().to_vec(),
            };
            let endpoint = energy_world::Endpoint {
                position: block.position,
                face: block.face,
                expected: &expected,
            };
            let replacement = energy_world::require()
                .ok()?
                .plan(world, endpoint, amount, !receive)?;
            let archive = carried.store.encode()?;
            let slots: Vec<_> = carried
                .snapshot
                .slots
                .iter()
                .enumerate()
                .map(|(i, raw)| SlotEdit {
                    slot: i as u32,
                    expected: raw,
                    replacement: raw,
                })
                .collect();
            moddedmc_api::multi_entity_cas::require_player()
                .ok()?
                .compare_player(
                    world,
                    player,
                    &slots,
                    &[moddedmc_api::multi_entity_cas::Participant {
                        position: block.position,
                        expected: &expected,
                        replacement: &replacement,
                    }],
                    Some(moddedmc_api::block_output::ArchiveEdit {
                        key: carried.key,
                        expected: Some(&carried.before),
                        replacement: &archive,
                    }),
                )
                .then_some(amount)
        })
    }
    .unwrap_or(0)
}

#[derive(Clone, Copy)]
enum PlacedViews {
    Closed,
    Live,
}

fn placed_views_allow(world: World<'_>, store: &Store, root: u64, views: PlacedViews) -> bool {
    if matches!(views, PlacedViews::Closed) {
        return store.idle_upgrade_root(root);
    }
    // The settled route pays one exact store image even if a friend is
    // watching a currently placed member. Do not admit stale or held views.
    store.canonical(root) == root
        && ACTIVE.try_lock().is_ok_and(|active| {
            active
                .values()
                .map(|view| view.context)
                .filter(|ctx| store.view_uses_bank(*ctx, root))
                .all(|ctx| ctx.placed.is_some() && store.live_context(world, ctx))
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Endpoint {
    root: u64,
    carrier: u64,
    tier: u8,
    cell: placed_transfer::Session,
}

fn endpoint(world: World<'_>, store: &Store, pos: Pos, views: PlacedViews) -> Option<Endpoint> {
    let dimension = world.dimension_id()?;
    let observed = world.entity_snapshot(pos)?;
    let cell = placed_transfer::Session {
        position: [pos.x, pos.y, pos.z],
        state: observed.state,
        incarnation: observed.incarnation,
    };
    let (&id, placement) = store
        .placed
        .iter()
        .find(|(_, p)| p.dimension == dimension && p.position == cell.position)?;
    let (_, tier) = single_bag(&placement.stack)?;
    let root = store.canonical(id);
    (placed_transfer::live_session(world, store, id, tier, cell)
        && placed_views_allow(world, store, root, views)
        && no_foreign_carrier(world, None, id))
    .then_some(Endpoint {
        root,
        carrier: id,
        tier,
        cell,
    })
}

// Java selects the first energy upgrade of each bag. Inception delegates
// in configured inventory order when contained upgrades are functional.
fn batteries(
    world: World<'_>,
    store: &Store,
    port: Endpoint,
    views: PlacedViews,
) -> Vec<(u64, usize, BatteryState)> {
    let routes = inception::placed_routes(
        store,
        port.carrier,
        port.tier,
        inception::upgrades_enabled(),
        |child, bank| {
            placed_views_allow(world, store, bank, views) && no_foreign_carrier(world, None, child)
        },
    );
    batteries_in(store, &routes)
}

fn carried_batteries(store: &Store, root: u64) -> Vec<(u64, usize, BatteryState)> {
    let members = inception::members(store, root);
    batteries_in(
        store,
        &inception::ordered(store, root, &members, inception::upgrades_enabled()),
    )
}

fn carried_plan(store: &Store, root: u64, amount: i64, receive: bool) -> Option<Vec<Edit>> {
    plan_batteries(store, carried_batteries(store, root), amount, receive)
}

fn batteries_in(store: &Store, members: &[u64]) -> Vec<(u64, usize, BatteryState)> {
    members
        .iter()
        .copied()
        .filter_map(|id| {
            let bag = store.bags.get(&id)?;
            let (slot, raw) = bag.upgrades.iter().enumerate().find_map(|(slot, raw)| {
                let raw = raw.as_deref()?;
                (single_item_id(raw).as_deref() == Some(battery::ID)).then_some((slot, raw))
            })?;
            let state = battery::Battery::decode(raw)?;
            let cap = battery::capacity(bag);
            (state.stored <= cap).then_some((
                id,
                slot,
                BatteryState {
                    state,
                    cap,
                    rate: battery::rate(bag),
                },
            ))
        })
        .collect()
}

struct BatteryState {
    state: battery::Battery,
    cap: u32,
    rate: u32,
}

impl BatteryState {
    fn available(&self, receive: bool) -> u32 {
        if receive {
            self.cap - self.state.stored
        } else {
            self.state.stored
        }
    }
}

struct Edit {
    bag: u64,
    slot: usize,
    before: Vec<u8>,
    after: Vec<u8>,
    moved: u32,
}

fn plan_batteries(
    store: &Store,
    batteries: Vec<(u64, usize, BatteryState)>,
    amount: i64,
    receive: bool,
) -> Option<Vec<Edit>> {
    let mut remaining = amount.clamp(0, i64::from(i32::MAX));
    let mut edits = Vec::new();
    for (id, slot, mut battery) in batteries {
        let moved = remaining.min(i64::from(battery.available(receive).min(battery.rate))) as u32;
        if moved == 0 {
            continue;
        }
        if receive {
            battery.state.stored += moved;
        } else {
            battery.state.stored -= moved;
        }
        let before = store.bags.get(&id)?.upgrades.get(slot)?.as_ref()?.clone();
        let after = battery.state.encode(&before)?;
        edits.push(Edit {
            bag: id,
            slot,
            before,
            after,
            moved,
        });
        remaining -= i64::from(moved);
        if remaining == 0 {
            break;
        }
    }
    Some(edits)
}

pub(super) fn carried_energy(
    store: &Store,
    members: &[u64],
) -> Option<moddedmc_api::services::carried_storage::Energy> {
    let batteries = batteries_in(store, members);
    if batteries.is_empty() {
        return None;
    }
    let (stored, capacity) =
        batteries
            .into_iter()
            .fold((0u64, 0u64), |(stored, cap), (_, _, battery)| {
                (
                    stored + u64::from(battery.state.stored),
                    cap + u64::from(battery.cap),
                )
            });
    Some(moddedmc_api::services::carried_storage::Energy { stored, capacity })
}

pub(super) fn move_carried_energy(
    store: &mut Store,
    members: &[u64],
    amount: u32,
    receive: bool,
) -> Option<u32> {
    let edits = plan_batteries(
        store,
        batteries_in(store, members),
        i64::from(amount),
        receive,
    )?;
    let moved = u32::try_from(total(&edits)).ok()?;
    apply(store, &edits).then_some(moved)
}

fn total(edits: &[Edit]) -> i64 {
    edits.iter().map(|edit| i64::from(edit.moved)).sum()
}

fn apply(store: &mut Store, edits: &[Edit]) -> bool {
    if !edits.iter().all(|edit| {
        store
            .bags
            .get(&edit.bag)
            .and_then(|bag| bag.upgrades.get(edit.slot))
            .and_then(Option::as_ref)
            == Some(&edit.before)
    }) {
        return false;
    }
    for edit in edits {
        store.bags.get_mut(&edit.bag).unwrap().upgrades[edit.slot] = Some(edit.after.clone());
    }
    true
}

// Reverse the unused part of an extraction, preserving the Java inventory
// order for the portion actually accepted by the sink.
fn refund(store: &mut Store, edits: &[Edit], mut amount: i64) -> bool {
    if !(0..=total(edits)).contains(&amount) {
        return false;
    }
    let mut replacements = Vec::new();
    for edit in edits.iter().rev() {
        if amount == 0 {
            break;
        }
        let Some(bag) = store.bags.get(&edit.bag) else {
            return false;
        };
        let Some(raw) = bag.upgrades.get(edit.slot).and_then(Option::as_ref) else {
            return false;
        };
        if raw != &edit.after {
            return false;
        }
        let Some(mut state) = battery::Battery::decode(raw) else {
            return false;
        };
        let returned = amount.min(i64::from(edit.moved)) as u32;
        state.stored += returned;
        if state.stored > battery::capacity(bag) {
            return false;
        }
        let Some(after) = state.encode(raw) else {
            return false;
        };
        replacements.push((edit.bag, edit.slot, after));
        amount -= i64::from(returned);
    }
    if amount != 0 {
        return false;
    }
    for (bag, slot, after) in replacements {
        store.bags.get_mut(&bag).unwrap().upgrades[slot] = Some(after);
    }
    true
}

fn access(world: World<'_>, pos: Pos, face: u8) -> u8 {
    if !automation::connects(world, pos, face) {
        return 0;
    }
    let Ok(_lock) = STORE_LOCK.lock() else {
        return 0;
    };
    let Some(store) = read_shared(world) else {
        return 0;
    };
    let views = wire_views();
    let Some(port) = endpoint(world, &store, pos, views) else {
        return 0;
    };
    if batteries(world, &store, port, views).is_empty() {
        0
    } else {
        BOTH
    }
}

fn quote(world: World<'_>, pos: Pos, face: u8, receive: bool) -> Option<StoreQuote> {
    if !automation::connects(world, pos, face) {
        return None;
    }
    let _lock = STORE_LOCK.lock().ok()?;
    let store = read_shared(world)?;
    let views = wire_views();
    let port = endpoint(world, &store, pos, views)?;
    let batteries = batteries(world, &store, port, views);
    let pos = canonical_port(world, &store, port.root)?;
    (!batteries.is_empty()).then(|| StoreQuote {
        pos,
        slot: 0,
        available: batteries
            .iter()
            .map(|(_, _, b)| i64::from(b.available(receive)))
            .sum(),
    })
}

fn canonical_port(world: World<'_>, store: &Store, root: u64) -> Option<Pos> {
    let dimension = world.dimension_id()?;
    let [x, y, z] = store
        .placed
        .iter()
        .filter(|(id, p)| store.canonical(**id) == root && p.dimension == dimension)
        // Quotes and commits decode separate HashMaps. Prefer the physical
        // primary here, otherwise the oldest same-dimension alias; neither
        // the load order nor the clicked member changes the store identity.
        .min_by_key(|(id, _)| (**id != root, **id))?
        .1
        .position;
    Some(Pos { x, y, z })
}

fn wire_views() -> PlacedViews {
    if settlement::guarded_archive_pair_available() {
        PlacedViews::Live
    } else {
        PlacedViews::Closed
    }
}

/// Lend the placed Battery's exact archive and physical port, not an
/// independent debit. Create's wire owns a separate archive that the same
/// existing stationary-energy decision settles at the same time.
struct PlacedBattery;

struct OfferSite {
    port: Endpoint,
    observed: content::EntitySnapshot,
}

impl OfferSite {
    fn load(world: World<'_>, store: &Store, request: settlement::Request) -> Option<Self> {
        if !automation::connects(world, request.port, request.face) || request.store.slot != 0 {
            return None;
        }
        let port = endpoint(world, store, request.port, PlacedViews::Live)?;
        if canonical_port(world, store, port.root)? != request.store.pos {
            return None;
        }
        let observed = world.entity_snapshot(request.port)?;
        (observed.state == port.cell.state && observed.incarnation == port.cell.incarnation)
            .then_some(Self { port, observed })
    }

    fn plan(
        &self,
        world: World<'_>,
        store: &Store,
        request: settlement::Request,
    ) -> Option<Vec<Edit>> {
        let batteries = batteries(world, store, self.port, PlacedViews::Live);
        let edits = plan_batteries(store, batteries, request.amount, request.receive)?;
        (total(&edits) == request.amount).then_some(edits)
    }

    fn guard(&self, request: settlement::Request) -> multi_entity_cas::Participant<'_> {
        multi_entity_cas::Participant {
            position: request.port,
            expected: &self.observed,
            replacement: &self.observed.nbt,
        }
    }
}

fn settle_placed_battery(
    world: World<'_>,
    commit: impl FnOnce(&mut Store, Key, &[u8]) -> Option<()>,
) -> Option<()> {
    let _lock = STORE_LOCK.try_lock().ok()?;
    let key = *KEY.get()?;
    let before = HOST.get()?.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    commit(&mut store, key, &before)
}

impl settlement::Provider for PlacedBattery {
    fn plan(world: World<'_>, request: settlement::Request, decision: settlement::Decision<'_>) {
        let _ = settle_placed_battery(world, |store, key, before| {
            let port = OfferSite::load(world, store, request)?;
            let edits = port.plan(world, store, request)?;
            if !apply(store, &edits) {
                return None;
            }
            let after = store.encode()?;
            decision
                .commit(
                    &[port.guard(request)],
                    Some(moddedmc_api::block_output::ArchiveEdit {
                        key,
                        expected: Some(before),
                        replacement: &after,
                    }),
                )
                .then_some(())
        });
    }
}

impl settlement::group::Provider for PlacedBattery {
    fn plan(
        world: World<'_>,
        from: settlement::Request,
        to: settlement::Request,
        decision: settlement::group::Decision<'_>,
    ) {
        // A composite conductor may reach a second Backpack directly. Both
        // roots use this same archive; staging a separate replacement for
        // each side would discard one of the two paid changes.
        let _ = settle_placed_battery(world, |store, key, before| {
            let debit = OfferSite::load(world, store, from)?;
            let credit = OfferSite::load(world, store, to)?;
            if debit.port.root == credit.port.root {
                return None;
            }
            let debit_edits = debit.plan(world, store, from)?;
            let credit_edits = credit.plan(world, store, to)?;
            if debit_edits.iter().any(|left| {
                credit_edits
                    .iter()
                    .any(|right| (left.bag, left.slot) == (right.bag, right.slot))
            }) || !apply(store, &debit_edits)
                || !apply(store, &credit_edits)
            {
                return None;
            }
            let after = store.encode()?;
            decision
                .commit(
                    &[debit.guard(from), credit.guard(to)],
                    Some(moddedmc_api::block_output::ArchiveEdit {
                        key,
                        expected: Some(before),
                        replacement: &after,
                    }),
                )
                .then_some(())
        });
    }
}

fn transfer(
    world: World<'_>,
    pos: Pos,
    face: u8,
    amount: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    if amount <= 0 || !automation::connects(world, pos, face) {
        return 0;
    }
    let Ok(_lock) = STORE_LOCK.lock() else {
        return 0;
    };
    let Some(mut store) = read(world) else {
        return 0;
    };
    // The composite router simulates the receiver before selecting a
    // guarded pair. A real direct transfer still requires a closed view.
    let view_policy = if simulate {
        wire_views()
    } else {
        PlacedViews::Closed
    };
    let Some(port) = endpoint(world, &store, pos, view_policy) else {
        return 0;
    };
    let batteries = batteries(world, &store, port, view_policy);
    let Some(edits) = plan_batteries(&store, batteries, amount, receive) else {
        return 0;
    };
    let accepted = total(&edits);
    if simulate || (accepted > 0 && apply(&mut store, &edits) && write(world, &store)) {
        accepted
    } else {
        0
    }
}

fn extract_to(world: World<'_>, pos: Pos, face: u8, amount: i64, sink: Sink<'_>) -> i64 {
    if amount <= 0 || !automation::connects(world, pos, face) {
        return 0;
    }
    let reservation = (|| {
        let _lock = STORE_LOCK.lock().ok()?;
        let mut store = read(world)?;
        let identity = endpoint(world, &store, pos, PlacedViews::Closed)?;
        let batteries = batteries(world, &store, identity, PlacedViews::Closed);
        let edits = plan_batteries(&store, batteries, amount, false)?;
        let reserved = total(&edits);
        (reserved > 0 && apply(&mut store, &edits) && write(world, &store))
            .then_some((identity, edits, reserved))
    })();
    let Some((identity, edits, reserved)) = reservation else {
        return 0;
    };

    // The sink may itself enter a backpack endpoint. Never hold the archive
    // lock across the callback or overwrite unrelated changes it commits.
    let accepted = sink.accept(reserved);
    if accepted < reserved {
        let refunded = (|| {
            let _lock = STORE_LOCK.lock().ok()?;
            let mut store = read(world)?;
            (endpoint(world, &store, pos, PlacedViews::Closed) == Some(identity)
                && refund(&mut store, &edits, reserved - accepted)
                && write(world, &store))
            .then_some(())
        })()
        .is_some();
        if !refunded {
            moddedmc_api::error("Backpack battery extraction refund failed");
        }
    }
    accepted
}
