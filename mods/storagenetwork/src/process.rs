//! Processing cable: queue recipe inputs into an adjacent machine and return
//! its real output to linked storage. Its optional 3x3 Crafter mode fills exact
//! shaped-grid slots; vanilla recipe matching and redstone still perform craft.

use crate::{
    filter::{EscrowSource, Filter, ProcessPhase},
    inventory::{self, CheckpointSlot, Live, SlotCheckpoint, registered},
    stack::Stack,
    topology::{Endpoint, Link, Network, Role, with_storage},
};
use moddedmc_api::{
    content::{self, World},
    crafting::Crafting,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrafterStep {
    pub moved: u32,
    /// Adopt a pre-existing pattern when no transaction has already marked it loaded.
    pub loaded: Option<bool>,
    /// The previously loaded grid has been emptied by crafting or manual clearing.
    pub finished: bool,
}

/// Convert the persisted nine-cell row-major pattern to the exact input shape
/// expected by Minecraft's own datapack recipe matcher.
pub fn recipe_grid(pattern: &[Option<Stack>]) -> Option<Vec<Vec<u8>>> {
    if pattern.len() != 9 || pattern.iter().all(Option::is_none) {
        return None;
    }
    pattern
        .iter()
        .map(|cell| match cell {
            Some(item) if item.count == 1 => item.with_count(1),
            Some(_) => None,
            None => Some(Vec::new()),
        })
        .collect()
}

/// Validate all nine positions before taking a single item. A later unexpected stack
/// or disabled ingredient slot must block the earlier empty cells too.
fn missing_cells(
    store: &Live<'_>,
    machine: Endpoint,
    pattern: &[Option<Stack>],
) -> Option<Vec<usize>> {
    if store.slots(machine)? != 9 {
        return None;
    }
    let mut missing = Vec::new();
    for (slot, expected) in pattern.iter().enumerate() {
        match (expected, store.stack(machine, slot as u32)) {
            (None, None) => {}
            (Some(_), None) => missing.push(slot),
            (None, Some(_)) => return None,
            (Some(item), Some(raw)) => {
                let actual = Stack::parse(&raw)?;
                if actual.count != 1 || !actual.same_item(item) {
                    return None;
                }
            }
        }
    }
    Some(missing)
}

/// One journal decision moves the exact ingredient into the cable. A second
/// publishes it into the saved empty cell and clears the cable in the same write.
fn deliver_crafter_item(store: &Live<'_>, machine: Endpoint, staged: &Filter) -> Option<Filter> {
    let process = &staged.process;
    let item = process.escrow.as_ref()?;
    if process.escrow_source.as_ref()?.is_at(machine.target, None) {
        return None;
    }
    let mut delivered = staged.clone();
    delivered.process.index = 0;
    delivered.process.escrow = None;
    delivered.process.escrow_source = None;
    store
        .checkpoint_slot(
            store.world,
            SlotCheckpoint {
                cable: machine.cable,
                expected_filter: staged,
                replacement_filter: &delivered,
                endpoint: machine,
                slot: CheckpointSlot::Exact {
                    index: process.index as u32,
                    expected: &[],
                },
                moved: &item.raw,
                insert: true,
            },
        )
        .then_some(delivered)
}

fn stage_crafter_item(
    store: &Live<'_>,
    entries: &[inventory::Entry],
    machine: Endpoint,
    policy: &Filter,
    slot: usize,
    ingredient: &[u8],
) -> Option<Filter> {
    // Use the same canonical image that passed the recipe and insertion checks.
    let requested = Stack::parse(ingredient)?;
    for entry in entries {
        if !entry.item.same_item(&requested) {
            continue;
        }
        let mut staged = policy.clone();
        staged.process.crafting_loaded = true;
        staged.process.index = slot;
        staged.process.escrow = Some(requested.clone());
        if stage_link(store, machine, entry, policy, &mut staged) != 0 {
            return Some(staged);
        }
    }
    None
}

fn stage_link(
    store: &Live<'_>,
    machine: Endpoint,
    entry: &inventory::Entry<'_>,
    policy: &Filter,
    staged: &mut Filter,
) -> u32 {
    let source = EscrowSource::new(entry.endpoint, entry.dimension);
    if source.is_at(machine.target, None) {
        return 0;
    }
    staged.process.escrow_source = Some(source);
    with_storage(store.world, entry.dimension, |world| {
        let Some(item) = &staged.process.escrow else {
            return 0;
        };
        let from = store.in_world(world);
        // Repeated grid ingredients can share a slot. Re-read its exact image after each debit.
        let remote = entry.dimension.is_some();
        let raw = if remote && from.registered_snapshot(entry.endpoint).is_some() {
            if !policy.process.crafting_grid.is_empty() {
                return 0;
            }
            registered::view_snapshot(world, entry.endpoint).and_then(|view| {
                view.occupied
                    .into_iter()
                    .find_map(|(slot, raw)| (slot == entry.slot).then_some(raw))
            })
        } else {
            from.stack(entry.endpoint, entry.slot)
        };
        let Some(current) = raw
            .and_then(|raw| Stack::parse(&raw))
            .filter(|stack| stack.same_item(item) && stack.count >= item.count)
        else {
            return 0;
        };
        stage_item(
            &from,
            store.world,
            machine,
            policy,
            staged,
            (entry.endpoint, entry.slot),
            &current,
        )
    })
    .unwrap_or_default()
}

/// A differing physical escrow is never admitted to an old registered or
/// linked transfer route; exact ordinary and Crafter rows keep their old path.
fn differing_escrow(policy: &Filter, paid: &Stack) -> bool {
    let process = &policy.process;
    process.crafting_grid.is_empty()
        && match process.phase {
            ProcessPhase::Exporting => policy.patterns.get(process.index),
            ProcessPhase::Importing => process.outputs.get(process.index),
        }
        .is_some_and(|sample| !sample.same_item(paid))
}

/// Settle the owner's exact sided extraction together with cable custody.
/// A registered provider may offer less than was requested; only the amount it
/// actually quotes becomes an escrow item.
fn stage_item(
    store: &Live<'_>,
    cable_world: World<'_>,
    cable: Endpoint,
    policy: &Filter,
    staged: &mut Filter,
    (source, index): (Endpoint, u32),
    current: &Stack,
) -> u32 {
    let Some(offer) = staged.process.escrow.as_ref() else {
        return 0;
    };
    let foreign = cable_world.dimension_id() != store.world.dimension_id();
    let provider = store.registered_snapshot(source);
    if differing_escrow(policy, offer)
        && (foreign || provider.is_some() || !native_barrel(store, source))
    {
        return 0;
    }
    let registered = if let Some(before) = provider {
        let planned = if foreign {
            let Ok(count) = u8::try_from(offer.count) else {
                return 0;
            };
            registered::take_snapshot_slot(store.world, source, index, current, before, count)
        } else {
            registered::take_slot(store, source, index, current, before, offer.count)
        };
        let Some((edit, paid)) = planned else {
            return 0;
        };
        staged.process.escrow = Some(paid);
        Some(edit)
    } else {
        None
    };
    let Some(paid) = staged.process.escrow.as_ref() else {
        return 0;
    };
    let slot = registered.as_ref().map_or(
        CheckpointSlot::Exact {
            index,
            expected: &current.raw,
        },
        |edit| {
            if foreign {
                CheckpointSlot::LinkedRegistered(edit.at())
            } else {
                CheckpointSlot::Registered(edit.at())
            }
        },
    );
    if store.checkpoint_slot(
        cable_world,
        SlotCheckpoint {
            cable: cable.cable,
            expected_filter: policy,
            replacement_filter: staged,
            endpoint: source,
            slot,
            moved: &paid.raw,
            insert: false,
        },
    ) {
        paid.count
    } else {
        0
    }
}

/// Supply one shaped 3?3 pattern. Vanilla still matches the recipe and handles redstone.
pub fn feed_crafter(
    store: &Live<'_>,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    crafting: Crafting,
    world: World<'_>,
) -> CrafterStep {
    let pattern = &policy.process.crafting_grid;
    let Some(grid) = recipe_grid(pattern) else {
        return CrafterStep::default();
    };
    let machine = Endpoint {
        face: policy.process.input_face,
        ..cable
    };
    let Some(missing) = missing_cells(store, machine, pattern) else {
        return CrafterStep::default();
    };
    if policy.process.escrow.is_some() {
        // A crash between debit and delivery may leave the entire grid empty.
        // Only the recorded cell may claim the ingredient, even for repeated items.
        let delivered = missing.contains(&policy.process.index)
            && deliver_crafter_item(store, machine, policy).is_some();
        return CrafterStep {
            moved: u32::from(delivered),
            ..CrafterStep::default()
        };
    }
    let empty = missing.len() == pattern.iter().flatten().count();
    if empty && policy.process.crafting_loaded {
        return CrafterStep {
            finished: true,
            ..CrafterStep::default()
        };
    }
    // A filled grid may predate checkpointed transfers or have been edited by a player.
    let mut step = CrafterStep {
        loaded: (!empty && !policy.process.crafting_loaded).then_some(true),
        ..CrafterStep::default()
    };
    if !policy.process.active()
        || missing.is_empty()
        || crafting
            .match_recipe(world, 3, 3, &grid)
            .and_then(|recipe| Stack::parse(&recipe.result))
            .is_none()
        || missing.iter().any(|&slot| {
            !store
                .insert_slot(machine, slot as u32, &grid[slot], true)
                .is_some_and(|rest| rest.is_empty())
        })
    {
        return step;
    }
    let Some(entries) = inventory::linked_list(store, net) else {
        return step;
    };
    let mut current = policy.clone();
    for slot in missing {
        let Some(staged) =
            stage_crafter_item(store, &entries, machine, &current, slot, &grid[slot])
        else {
            continue;
        };
        step.moved += 1;
        step.loaded = None; // The in-flight marker was committed with the source debit.
        let Some(delivered) = deliver_crafter_item(store, machine, &staged) else {
            break;
        };
        current = delivered;
    }
    step
}

/// The released cable visits the current phase's samples in order until one
/// cannot settle. Keep the existing paired custody writes, but do not put a
/// full cable interval between the debit, delivery, or successfully paid rows.
pub(crate) fn run_phase(
    store: &Live<'_>,
    net: &Network,
    cable: Endpoint,
    mut policy: Filter,
    block: &str,
    incarnation: u64,
) -> bool {
    let phase = policy.process.phase;
    let pending = policy.process.pending;
    let samples = match phase {
        ProcessPhase::Exporting => &policy.patterns,
        ProcessPhase::Importing => &policy.process.outputs,
    };
    // Every successful leg moves at least one unit; each admitted unit can
    // make at most one debit and one delivery in this phase.
    let legs = 2 * samples
        .iter()
        .skip(policy.process.index)
        .map(|sample| sample.count)
        .sum::<u32>();
    let mut changed = false;
    for _ in 0..legs {
        if step(store, net, cable, &policy) == 0 {
            break;
        }
        changed = true;
        let Some((next, snapshot)) = crate::filter::load_snapshot(store.world, cable.cable, block)
        else {
            break;
        };
        if snapshot.incarnation != incarnation
            || next.process.phase != phase
            || next.process.pending != pending
            || !next.process.crafting_grid.is_empty()
            || !next.enabled(store.world.has_neighbor_signal(cable.cable))
        {
            break;
        }
        // A paid partial sample must settle before checking the operation
        // threshold again. It must not authorize starting a different row.
        if next.process.index != policy.process.index
            && !inventory::linked_operation_allows(store, net, &next)
        {
            break;
        }
        policy = next;
    }
    changed
}

/// Move one processing stack through the persisted cable escrow. The source
/// debit and escrow write share one journal transaction; destination insertion,
/// escrow clearing and stage progress share the next one.
fn step(store: &Live<'_>, net: &Network, cable: Endpoint, policy: &Filter) -> u32 {
    if cable.role != Role::Process
        || policy.patterns.is_empty()
        || policy.process.outputs.is_empty()
    {
        return 0;
    }
    if let Some(escrow) = &policy.process.escrow {
        return deliver_escrow(store, net, cable, policy, escrow);
    }
    if !policy.process.active() {
        return 0;
    }
    match policy.process.phase {
        ProcessPhase::Exporting => {
            let Some(pattern) = policy.patterns.get(policy.process.index) else {
                return 0;
            };
            escrow_input(store, net, cable, policy, pattern)
        }
        ProcessPhase::Importing => {
            let Some(output) = policy.process.outputs.get(policy.process.index) else {
                return 0;
            };
            escrow_output(store, net, cable, policy, output)
        }
    }
}

/// Limit the new differing-component route to a known native Barrel at
/// both ends, one local Link and one actual Processing Cable. Input retains
/// the original plain-only path; output may use a current filtered Link.
/// Existing exact-component, registered and remote routes stay unchanged.
fn block_is(world: World<'_>, position: moddedmc_api::Pos, expected: &str) -> bool {
    let mut state = [content::UNLOADED_STATE];
    world.read(&[position], &mut state) && state_is(state[0], expected)
}

fn state_is(state: u32, expected: &str) -> bool {
    state != content::UNLOADED_STATE
        && content::require()
            .ok()
            .and_then(|api| api.describe_state(state))
            .is_some_and(|selector| {
                selector == expected
                    || selector
                        .strip_prefix(expected)
                        .is_some_and(|suffix| suffix.starts_with('['))
            })
}

fn native_barrel(store: &Live<'_>, endpoint: Endpoint) -> bool {
    !endpoint.is_cradle()
        && store.registered_snapshot(endpoint).is_none()
        && block_is(store.world, endpoint.target, "minecraft:barrel")
        && store.slots(endpoint) == Some(27)
}

fn filtered_output_policy(phase: ProcessPhase, filter: &Filter) -> bool {
    phase == ProcessPhase::Importing
        && !filter.needs_redstone
        && filter.priority == 0
        && filter.operation.item.is_none()
        && (0..crate::release_layouts::CABLE_UPGRADE_SLOTS)
            .all(|slot| filter.upgrade(slot).is_none())
}

/// Admit only an actual current Filter Link whose decoded graph policy
/// still equals the live owner snapshot. Its filter is evaluated on the
/// physical return (not the configured output ghost) before debit.
fn current_filtered_output_link(
    store: &Live<'_>,
    net: &Network,
    link: Link<'_>,
    phase: ProcessPhase,
) -> bool {
    const BLOCK: &str = "storagenetwork:filter_kabel";
    let Some(policy) = link.filter else {
        return false;
    };
    filtered_output_policy(phase, policy)
        && net
            .local
            .nodes
            .values()
            .filter(|node| node.role == Role::Link)
            .count()
            == 1
        && store
            .world
            .entity_snapshot(link.endpoint.cable)
            .is_some_and(|snapshot| {
                state_is(snapshot.state, BLOCK)
                    && crate::filter::transaction_replacement(&snapshot, BLOCK, policy, policy)
                        .is_some()
            })
}

fn ordinary_alternate_link(
    store: &Live<'_>,
    net: &Network,
    cable: Endpoint,
    machine: Endpoint,
    phase: ProcessPhase,
) -> Option<Endpoint> {
    if net.local.missing_link
        || !net.remote.is_empty()
        || store.world.dimension_id() != Some(net.origin.as_str())
        || net.local.nodes.values().any(|node| {
            !matches!(
                node.role,
                Role::Root | Role::Cable | Role::Link | Role::Process
            )
        })
        || net
            .local
            .nodes
            .values()
            .filter(|node| node.role == Role::Process)
            .count()
            != 1
        || !net
            .local
            .nodes
            .get(&cable.cable)
            .is_some_and(|node| node.role == Role::Process)
    {
        return None;
    }
    let mut links = net.local.links(None);
    let link = links.next()?;
    let filter = link.filter?;
    if links.next().is_some() {
        return None;
    }
    // Keep the original unrestricted plain-Link admission identical.
    let plain = !filter.allowlist
        && !filter.nbt
        && filter.patterns.is_empty()
        && !filter.needs_redstone
        && filter.priority == 0
        && filter.operation.item.is_none()
        && block_is(
            store.world,
            link.endpoint.cable,
            "storagenetwork:storage_kabel",
        );
    if (!plain && !current_filtered_output_link(store, net, link, phase))
        || link.endpoint.target == machine.target
        || !native_barrel(store, link.endpoint)
        || !native_barrel(store, machine)
    {
        return None;
    }
    Some(link.endpoint)
}

/// Native-only inspection before opening either ordinary barrel. A deferred
/// loot table or registered image must not become an alternate output route.
fn guarded_native_barrel(store: &Live<'_>, endpoint: Endpoint) -> bool {
    let mut state = [content::UNLOADED_STATE];
    !endpoint.is_cradle()
        && store.world.read(&[endpoint.target], &mut state)
        && state_is(state[0], "minecraft:barrel")
        && store.registered_snapshot(endpoint).is_none()
        && moddedmc_api::containers::require_catalogue_bucket().is_ok_and(|preflight| {
            preflight.can_inspect_native(store.world, endpoint.target, state[0])
        })
        && store.slots(endpoint) == Some(27)
}

fn plain_remote_output_policy(filter: &Filter) -> bool {
    filtered_output_policy(ProcessPhase::Importing, filter)
        && !filter.allowlist
        && !filter.nbt
        && filter.patterns.is_empty()
}

/// The remote alternate is intentionally a single direct root-side Processing
/// Cable and a single bound far-side Receiver/ordinary Link. Do not admit a
/// partial graph, a second route, or a machine on the far side.
fn remote_output_shape<'a>(net: &'a Network, cable: Endpoint) -> Option<(moddedmc_api::Pos, Link<'a>)> {
    if net.local.missing_link
        || cable.role != Role::Process
        || net.root.dimension != net.origin
        || net.local.nodes.len() != 2
        || !net.local.nodes.get(&net.root.pos).is_some_and(|node| node.role == Role::Root)
        || !net.local.nodes.get(&cable.cable).is_some_and(|node| node.role == Role::Process)
        || !net.local.endpoints.contains(&cable)
        || net.local.links(None).next().is_some()
        || net.remote.len() != 1
    {
        return None;
    }
    let (dimension, segment) = net.remote.iter().next()?;
    if dimension == &net.origin || segment.missing_link || segment.nodes.len() != 2 {
        return None;
    }
    let receiver = segment.nodes.iter().find_map(|(pos, node)| {
        (node.role == Role::Receiver).then_some(*pos)
    })?;
    let mut links = segment.links(Some(dimension.as_str()));
    let link = links.next()?;
    if links.next().is_some()
        || !segment.nodes.get(&link.endpoint.cable).is_some_and(|node| node.role == Role::Link)
        || !plain_remote_output_policy(link.filter?)
    {
        return None;
    }
    Some((receiver, link))
}

fn ordinary_remote_output_link<'a>(
    store: &Live<'_>,
    net: &'a Network,
    cable: Endpoint,
    machine: Endpoint,
) -> Option<Link<'a>> {
    let (receiver, link) = remote_output_shape(net, cable)?;
    let policy = link.filter?;
    if store.world.dimension_id() != Some(net.origin.as_str())
        || !block_is(store.world, net.root.pos, "storagenetwork:master")
        || !block_is(store.world, cable.cable, "storagenetwork:process_kabel")
        || !guarded_native_barrel(store, machine)
    {
        return None;
    }
    let admitted = with_storage(store.world, link.dimension, |world| {
        world.dimension_id() == link.dimension
            && world.entity_snapshot(receiver).is_some_and(|snapshot| {
                state_is(snapshot.state, crate::receiver::ID)
                    && crate::receiver::master(&snapshot.nbt).as_ref() == Some(&net.root)
                    && crate::receiver::upgrade(&snapshot.nbt) == Some(None)
            })
            && world.entity_snapshot(link.endpoint.cable).is_some_and(|snapshot| {
                state_is(snapshot.state, "storagenetwork:storage_kabel")
                    && crate::filter::transaction_replacement(
                        &snapshot, "storagenetwork:storage_kabel", policy, policy,
                    ).is_some()
            })
            && guarded_native_barrel(&store.in_world(world), link.endpoint)
    })?;
    admitted.then_some(link)
}

/// This narrow alternate must not change the release's native merge ordering.
/// One slot can take the whole variant; every other slot must reject it, not
/// accept a prefix or offer another choice.
fn unique_full_slot(
    count: u32,
    quotes: impl IntoIterator<Item = (u32, Option<u32>)>,
) -> Option<u32> {
    if count == 0 {
        return None;
    }
    let mut selected = None;
    for (slot, accepted) in quotes {
        match accepted? {
            0 => {}
            paid if paid == count && selected.is_none() => selected = Some(slot),
            _ => return None,
        }
    }
    selected
}

fn remote_output_slot(store: &Live<'_>, target: Endpoint, escrow: &Stack) -> Option<u32> {
    if !guarded_native_barrel(store, target) {
        return None;
    }
    unique_full_slot(escrow.count, (0..27).map(|slot| {
        let accepted = store.insert_slot(target, slot, &escrow.raw, true).and_then(|raw| {
            if raw.is_empty() {
                return Some(escrow.count);
            }
            let rest = Stack::parse(&raw)?;
            rest.same_item(escrow).then_some(escrow.count.checked_sub(rest.count)?)
        });
        (slot, accepted)
    }))
}

fn remote_output_has_room(store: &Live<'_>, link: Link<'_>, escrow: &Stack) -> bool {
    link.filter.is_some_and(|policy| policy.allows(escrow))
        && with_storage(store.world, link.dimension, |world| {
            remote_output_slot(&store.in_world(world), link.endpoint, escrow)
        }).flatten().is_some()
}

/// Select one whole physical alternate stack. Even two stacks of the same
/// item ID are held by this narrow route rather than merging unlike components
/// or distributing a single sample across independent physical variants.
fn single_alternate<'a>(
    phase: ProcessPhase,
    nbt: bool,
    sample: &Stack,
    candidates: impl IntoIterator<Item = (u32, &'a Stack)>,
) -> Option<(u32, &'a Stack)> {
    let mut matching = candidates
        .into_iter()
        .filter(|(_, item)| item.id == sample.id);
    let (slot, item) = matching.next()?;
    (matching.next().is_none()
        && item.count >= sample.count
        && phase.component_alternate(nbt, sample, item))
    .then_some((slot, item))
}

fn escrow_alternate_input(
    store: &Live<'_>,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    sample: &Stack,
    entries: &[inventory::Entry<'_>],
) -> Option<u32> {
    if policy.nbt || policy.process.progress != 0 {
        return None;
    }
    let machine = Endpoint {
        face: policy.process.input_face,
        ..cable
    };
    let link = ordinary_alternate_link(store, net, cable, machine, ProcessPhase::Exporting)?;
    if entries
        .iter()
        .any(|entry| entry.dimension.is_some() || entry.endpoint != link)
    {
        return None;
    }
    let (slot, actual) = single_alternate(
        ProcessPhase::Exporting,
        policy.nbt,
        sample,
        entries.iter().map(|entry| (entry.slot, &entry.item)),
    )?;
    // Quote the actual exact component image, not the ghost sample's NBT.
    let escrow = Stack::parse(&actual.with_count(sample.count)?)?;
    if store.quote_take(link, slot, actual, sample.count) != sample.count
        || !accepts_amount(store, machine, &escrow, sample.count)
    {
        return Some(0);
    }
    let entry = entries.iter().find(|entry| entry.slot == slot)?;
    let mut replacement = policy.clone();
    replacement.process.escrow = Some(escrow);
    Some(stage_link(store, cable, entry, policy, &mut replacement))
}

fn escrow_alternate_output(
    store: &Live<'_>,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    sample: &Stack,
) -> Option<u32> {
    if policy.process.progress != 0 {
        return None;
    }
    let machine = Endpoint {
        face: policy.process.output_face,
        ..cable
    };
    let remote = ordinary_remote_output_link(store, net, cable, machine);
    if remote.is_none() {
        ordinary_alternate_link(store, net, cable, machine, ProcessPhase::Importing)?;
    }
    let mut candidates = Vec::new();
    for slot in 0..27 {
        if let Some(raw) = store.stack(machine, slot) {
            candidates.push((slot, Stack::parse(&raw)?));
        }
    }
    let (slot, actual) = single_alternate(
        ProcessPhase::Importing,
        policy.nbt,
        sample,
        candidates.iter().map(|(slot, item)| (*slot, item)),
    )?;
    let escrow = Stack::parse(&actual.with_count(sample.count)?)?;
    if store.quote_take(machine, slot, actual, sample.count) != sample.count {
        return Some(0);
    }
    let fits = remote.map_or_else(
        || whole_return_fits(store, net, machine, &escrow, sample.count),
        |link| remote_output_has_room(store, link, &escrow),
    );
    if !fits {
        return Some(0);
    }
    let mut replacement = policy.clone();
    replacement.process.escrow = Some(escrow);
    replacement.process.escrow_source = Some(EscrowSource::new(machine, None));
    Some(stage_item(
        store,
        store.world,
        cable,
        policy,
        &mut replacement,
        (machine, slot),
        actual,
    ))
}

fn escrow_input(
    store: &Live<'_>,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    requested: &Stack,
) -> u32 {
    let Some(entries) = inventory::processing_list(store, net) else {
        return 0;
    };
    if let Some(moved) = escrow_alternate_input(store, net, cable, policy, requested, &entries) {
        return moved;
    }
    let machine = Endpoint {
        face: policy.process.input_face,
        ..cable
    };
    let remaining = requested.count.saturating_sub(policy.process.progress);
    let whole = requested.count > 1;
    if whole {
        // A released sample requires the whole remaining count. Quote its
        // exact sided sources and machine space before staging any part,
        // including sources through a Receiver.
        let mut short = remaining;
        for entry in &entries {
            if short == 0 {
                break;
            }
            if entry.item.same_item(requested)
                && (entry.dimension.is_some() || entry.endpoint.target != machine.target)
            {
                short -= quote_link(
                    store,
                    entry.dimension,
                    entry.endpoint,
                    LinkQuote::Take {
                        slot: entry.slot,
                        item: &entry.item,
                    },
                    short,
                );
            }
        }
        if short != 0 || !accepts_amount(store, machine, requested, remaining) {
            return 0;
        }
    }
    let registered_machine = store.registered_snapshot(machine).is_some();
    for entry in entries {
        // A differing component image is only admitted by the explicit
        // whole-stack native route above, never by an existing foreign route.
        if !entry.item.same_item(requested) {
            continue;
        }
        let amount = remaining.min(entry.item.count);
        let Some(moved) = entry.item.with_count(amount) else {
            continue;
        };
        let Some(escrow) = Stack::parse(&moved) else {
            continue;
        };
        // The release quotes the machine before debiting the network.
        if registered_machine && !accepts_amount(store, machine, &escrow, escrow.count) {
            continue;
        }
        let mut replacement = policy.clone();
        replacement.process.escrow = Some(escrow);
        let staged = stage_link(store, cable, &entry, policy, &mut replacement);
        if staged != 0 {
            return staged;
        }
    }
    0
}

fn escrow_output(
    store: &Live<'_>,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    output: &Stack,
) -> u32 {
    if let Some(moved) = escrow_alternate_output(store, net, cable, policy, output) {
        return moved;
    }
    let machine = Endpoint {
        face: policy.process.output_face,
        ..cable
    };
    let Some(slots) = store.slots(machine) else {
        return 0;
    };
    let slots = slots.min(256);
    let remaining = output.count.saturating_sub(policy.process.progress);
    let whole = output.count > 1;
    if whole {
        let mut missing = remaining;
        for slot in 0..slots {
            if missing == 0 {
                break;
            }
            let Some(stack) = store
                .stack(machine, slot)
                .and_then(|raw| Stack::parse(&raw))
            else {
                continue;
            };
            if stack.same_item(output) {
                missing -= store.quote_take(machine, slot, &stack, missing);
            }
        }
        if missing != 0 || !whole_return_fits(store, net, machine, output, remaining) {
            return 0;
        }
    }
    let registered_machine = store.registered_snapshot(machine).is_some();
    for slot in 0..slots {
        let Some(raw) = store.stack(machine, slot) else {
            continue;
        };
        let Some(stack) = Stack::parse(&raw) else {
            continue;
        };
        if !stack.same_item(output) {
            continue;
        }
        let amount = remaining.min(stack.count);
        let Some(moved) = stack.with_count(amount) else {
            continue;
        };
        let Some(escrow) = Stack::parse(&moved) else {
            continue;
        };
        if registered_machine
            && !whole
            && !whole_return_fits(store, net, machine, &escrow, escrow.count)
        {
            // Keep the actual output until a physically connected Link has
            // measured room, including an opted-in foreign provider.
            continue;
        }
        let mut replacement = policy.clone();
        replacement.process.escrow = Some(escrow);
        replacement.process.escrow_source = Some(EscrowSource::new(machine, None));
        let staged = stage_item(
            store,
            store.world,
            cable,
            policy,
            &mut replacement,
            (machine, slot),
            &stack,
        );
        if staged != 0 {
            return staged;
        }
    }
    0
}

fn accepts_amount(store: &Live<'_>, target: Endpoint, item: &Stack, count: u32) -> bool {
    crate::release_admission::PROCESS_SAMPLE
        .plan(count, |amount| {
            (store.quote_put(target, item, amount) == amount).then_some(())
        })
        .is_some()
}

fn whole_return_fits(
    store: &Live<'_>,
    net: &Network,
    machine: Endpoint,
    item: &Stack,
    mut missing: u32,
) -> bool {
    for link in net.links(store.world) {
        if missing == 0 {
            break;
        }
        if (link.dimension.is_some() || link.endpoint.target != machine.target)
            && link.filter.is_none_or(|filter| filter.allows(item))
        {
            missing -= quote_link(
                store,
                link.dimension,
                link.endpoint,
                LinkQuote::Put(item),
                missing,
            );
        }
    }
    missing == 0
}

enum LinkQuote<'a> {
    Take { slot: u32, item: &'a Stack },
    Put(&'a Stack),
}

/// Admit a whole recipe sample from the exact linked endpoints. A foreign
/// registered provider may only answer from its current pure saved image.
fn quote_link(
    store: &Live<'_>,
    dimension: Option<&str>,
    target: Endpoint,
    request: LinkQuote<'_>,
    count: u32,
) -> u32 {
    with_storage(store.world, dimension, |world| {
        let side = store.in_world(world);
        if dimension.is_some()
            && let Some(before) = side.registered_snapshot(target)
        {
            return match request {
                LinkQuote::Take { slot, item } => u8::try_from(count)
                    .ok()
                    .and_then(|count| {
                        registered::take_snapshot_slot(world, target, slot, item, before, count)
                    })
                    .map_or(0, |(_, paid)| paid.count),
                LinkQuote::Put(item) => {
                    registered::put_snapshot(world, target, before, item, count)
                        .map_or(0, |(_, accepted)| accepted)
                }
            };
        }
        match request {
            LinkQuote::Take { slot, item } => side.quote_take(target, slot, item, count),
            LinkQuote::Put(item) => side.quote_put(target, item, count),
        }
    })
    .unwrap_or(0)
}

fn deliver_escrow(
    store: &Live<'_>,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    escrow: &Stack,
) -> u32 {
    let Some(source) = &policy.process.escrow_source else {
        return 0;
    };
    let targets = match policy.process.phase {
        ProcessPhase::Exporting => vec![Link {
            dimension: None,
            endpoint: Endpoint {
                face: policy.process.input_face,
                ..cable
            },
            filter: None,
        }],
        ProcessPhase::Importing => net.links(store.world),
    };
    let Some(required) = (match policy.process.phase {
        ProcessPhase::Exporting => policy.patterns.get(policy.process.index),
        ProcessPhase::Importing => policy.process.outputs.get(policy.process.index),
    }) else {
        return 0;
    };
    let mut linked_alternate = None;
    if !required.same_item(escrow) {
        // A paid alternate must re-admit an ordinary native route; no
        // registered, mixed or ambiguous route can consume its exact escrow.
        let face = match policy.process.phase {
            ProcessPhase::Exporting => policy.process.input_face,
            ProcessPhase::Importing => policy.process.output_face,
        };
        let machine = Endpoint { face, ..cable };
        let paid_from = if let Some(link) =
            ordinary_alternate_link(store, net, cable, machine, policy.process.phase)
        {
            match policy.process.phase {
                ProcessPhase::Exporting => link,
                ProcessPhase::Importing => machine,
            }
        } else if policy.process.phase == ProcessPhase::Importing {
            let Some(link) = ordinary_remote_output_link(store, net, cable, machine) else {
                return 0;
            };
            linked_alternate = Some(link);
            machine
        } else {
            return 0;
        };
        if !source.is_at(paid_from.target, None) || source.face != paid_from.face {
            return 0;
        }
    }
    for link in targets {
        let linked = linked_alternate.is_some_and(|chosen| {
            chosen.dimension == link.dimension && chosen.endpoint == link.endpoint
        });
        if (linked_alternate.is_some() && !linked)
            || source.is_at(link.endpoint.target, link.dimension)
            || link.filter.is_some_and(|filter| !filter.allows(escrow))
        {
            continue;
        }
        let delivery = Delivery {
            cable: cable.cable,
            target: link.endpoint,
            policy,
            escrow,
            required: required.count,
            linked_alternate: linked,
        };
        let moved = with_storage(store.world, link.dimension, |world| {
            deliver_to(&store.in_world(world), store.world, &delivery)
        })
        .unwrap_or(0);
        if moved > 0 {
            return moved;
        }
    }
    0
}

struct Delivery<'a> {
    cable: moddedmc_api::Pos,
    target: Endpoint,
    policy: &'a Filter,
    escrow: &'a Stack,
    required: u32,
    linked_alternate: bool,
}

fn deliver_to(store: &Live<'_>, cable_world: World<'_>, delivery: &Delivery<'_>) -> u32 {
    let Delivery { target, escrow, .. } = *delivery;
    let provider = store.registered_snapshot(target);
    let foreign = cable_world.dimension_id() != store.world.dimension_id();
    let differing = differing_escrow(delivery.policy, escrow);
    let linked_slot = if delivery.linked_alternate {
        if !foreign || !differing || provider.is_some() {
            return 0;
        }
        let Some(slot) = remote_output_slot(store, target, escrow) else {
            return 0;
        };
        Some(slot)
    } else {
        if differing && (foreign || provider.is_some() || !native_barrel(store, target)) {
            return 0;
        }
        None
    };
    if let Some(before) = provider {
        let planned = if foreign {
            registered::put_snapshot(store.world, target, before, escrow, escrow.count)
        } else {
            store.container(target).and_then(|side| {
                registered::put(&side, target.target, before, escrow, escrow.count)
            })
        };
        return planned.map_or(0, |(edit, accepted)| {
            let slot = if foreign {
                CheckpointSlot::LinkedRegistered(edit.at())
            } else {
                CheckpointSlot::Registered(edit.at())
            };
            delivery.settle(store, cable_world, slot, accepted)
        });
    }
    let Some(slots) = store.slots(target) else {
        return 0;
    };
    let slots = if target.is_cradle() {
        1
    } else {
        slots.min(inventory::MAX_SLOTS as u32)
    };
    for slot in 0..slots {
        if linked_slot.is_some_and(|selected| selected != slot) {
            continue;
        }
        let expected = store.stack(target, slot).unwrap_or_default();
        let Some(remainder) = store.insert_slot(target, slot, &escrow.raw, true) else {
            continue;
        };
        let accepted = if remainder.is_empty() {
            escrow.count
        } else {
            let Some(rest) = Stack::parse(&remainder) else {
                continue;
            };
            if !rest.same_item(escrow) || rest.count >= escrow.count {
                continue;
            }
            escrow.count - rest.count
        };
        if delivery.linked_alternate && accepted != escrow.count {
            continue;
        }
        let slot = CheckpointSlot::Exact {
            index: slot,
            expected: &expected,
        };
        let moved = delivery.settle(store, cable_world, slot, accepted);
        if moved != 0 {
            return moved;
        }
    }
    0
}

impl Delivery<'_> {
    fn settle(
        &self,
        store: &Live<'_>,
        cable_world: World<'_>,
        slot: CheckpointSlot<'_>,
        accepted: u32,
    ) -> u32 {
        let policy = self.policy;
        let escrow = self.escrow;
        if accepted == 0 || accepted > self.required.saturating_sub(policy.process.progress) {
            return 0;
        }
        let Some(moved) = escrow.with_count(accepted) else {
            return 0;
        };
        let leftover = (accepted < escrow.count)
            .then(|| escrow.with_count(escrow.count - accepted))
            .flatten()
            .and_then(|raw| Stack::parse(&raw));
        let mut replacement = policy.clone();
        replacement.process.escrow = leftover;
        if replacement.process.escrow.is_none() {
            replacement.process.escrow_source = None;
        }
        replacement
            .process
            .advanced(policy.patterns.len(), self.required, accepted);
        if store.checkpoint_slot(
            cable_world,
            SlotCheckpoint {
                cable: self.cable,
                expected_filter: policy,
                replacement_filter: &replacement,
                endpoint: self.target,
                slot,
                moved: &moved,
                insert: true,
            },
        ) {
            accepted
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_alternate_refuses_prefixes_and_multiple_destinations() {
        assert_eq!(unique_full_slot(2, [(0, Some(0)), (1, Some(2))]), Some(1));
        assert_eq!(unique_full_slot(2, [(0, Some(1)), (1, Some(2))]), None);
        assert_eq!(unique_full_slot(2, [(0, Some(2)), (1, Some(1))]), None);
        assert_eq!(unique_full_slot(2, [(0, Some(2)), (1, Some(2))]), None);
        assert_eq!(unique_full_slot(2, [(0, Some(2)), (1, None)]), None);
        assert_eq!(unique_full_slot(2, [(0, Some(0)), (1, Some(0))]), None);
    }

    #[test]
    fn remote_alternate_requires_one_direct_shape_and_plain_policy()
    -> Result<(), &'static str> {
        use crate::{receiver::Address, topology::{Node, Segment}};
        let p = |x| moddedmc_api::Pos { x, y: 150, z: 1025 };
        let cable = Endpoint { cable: p(1), target: p(2), face: 4, role: Role::Process };
        let far_link = Endpoint { cable: p(11), target: p(12), face: 4, role: Role::Link };
        let origin = "minecraft:overworld";
        let far_name = "minecraft:the_nether";
        let mut local = Segment::default();
        local.nodes.insert(p(0), Node { role: Role::Root, face: 0 });
        local.nodes.insert(cable.cable, Node { role: Role::Process, face: 5 });
        local.endpoints.push(cable);
        let mut far = Segment::default();
        far.nodes.insert(p(10), Node { role: Role::Receiver, face: 0 });
        far.nodes.insert(far_link.cable, Node { role: Role::Link, face: 5 });
        far.endpoints.push(far_link);
        far.filters.insert(far_link.cable, Filter::defaults("storagenetwork:storage_kabel"));
        let mut net = Network {
            origin: origin.into(), root: Address::new(origin, p(0)), local,
            remote: [(far_name.into(), far)].into_iter().collect(),
        };
        let (receiver, link) = remote_output_shape(&net, cable).ok_or("one direct route")?;
        assert_eq!((receiver, link.dimension, link.endpoint), (p(10), Some(far_name), far_link));
        net.remote.get_mut(far_name).ok_or("far")?.missing_link = true;
        assert!(remote_output_shape(&net, cable).is_none());
        net.remote.get_mut(far_name).ok_or("far")?.missing_link = false;
        net.remote.get_mut(far_name).ok_or("far")?.filters
            .get_mut(&far_link.cable).ok_or("filter")?.nbt = true;
        assert!(remote_output_shape(&net, cable).is_none());
        net.remote.get_mut(far_name).ok_or("far")?.filters
            .get_mut(&far_link.cable).ok_or("filter")?.nbt = false;
        net.remote.get_mut(far_name).ok_or("far")?.nodes
            .insert(p(13), Node { role: Role::Cable, face: 0 });
        assert!(remote_output_shape(&net, cable).is_none());
        assert!(net.remote.get_mut(far_name).ok_or("far")?.nodes.remove(&p(13)).is_some());
        net.local.nodes.insert(p(3), Node { role: Role::Link, face: 0 });
        assert!(remote_output_shape(&net, cable).is_none());
        assert!(net.local.nodes.remove(&p(3)).is_some());
        net.root.dimension = far_name.into();
        assert!(remote_output_shape(&net, cable).is_none());
        Ok(())
    }

    #[test]
    fn filtered_alternate_is_output_only_with_an_ordinary_current_policy() {
        let mut filter = Filter::defaults("storagenetwork:filter_kabel");
        assert!(filtered_output_policy(ProcessPhase::Importing, &filter));
        assert!(!filtered_output_policy(ProcessPhase::Exporting, &filter));
        filter.nbt = true;
        filter.allowlist = true;
        assert!(filtered_output_policy(ProcessPhase::Importing, &filter));
        filter.needs_redstone = true;
        assert!(!filtered_output_policy(ProcessPhase::Importing, &filter));
        filter.needs_redstone = false;
        filter.priority = 1;
        assert!(!filtered_output_policy(ProcessPhase::Importing, &filter));
    }

    #[test]
    fn alternate_selects_only_one_complete_component_bearing_physical_stack()
    -> Result<(), &'static str> {
        let stack = |id: &str, count: i32, marker: Option<i32>| -> Result<Stack, &'static str> {
            let tag = if let Some(marker) = marker {
                fastnbt::nbt!({"id": id, "count": count,
                    "components": {"minecraft:custom_data": {"Actual": marker}}})
            } else {
                fastnbt::nbt!({"id": id, "count": count})
            };
            Stack::parse(&fastnbt::to_bytes(&tag).map_err(|_| "encode")?).ok_or("stack")
        };
        let sample = stack("minecraft:iron_ingot", 2, None)?;
        let marked = stack("minecraft:iron_ingot", 3, Some(7))?;
        let short = stack("minecraft:iron_ingot", 1, Some(7))?;
        let different = stack("minecraft:iron_ingot", 2, Some(8))?;
        let unrelated = stack("minecraft:diamond", 1, Some(9))?;
        let nonvanilla = stack("storagenetwork:storage_kabel", 2, None)?;
        let nonvanilla_marked = stack("storagenetwork:storage_kabel", 2, Some(7))?;
        let chosen = single_alternate(
            ProcessPhase::Exporting,
            false,
            &sample,
            [(3, &unrelated), (5, &marked)],
        )
        .ok_or("single alternate")?;
        assert_eq!(chosen.0, 5);
        assert!(chosen.1.same_item(&marked) && chosen.1.count == 3);
        assert!(single_alternate(ProcessPhase::Exporting, true, &sample, [(5, &marked)]).is_none());
        assert!(single_alternate(ProcessPhase::Importing, true, &sample, [(5, &marked)]).is_some());
        assert!(single_alternate(ProcessPhase::Importing, true, &sample, [(5, &short)]).is_none());
        assert!(
            single_alternate(
                ProcessPhase::Importing,
                true,
                &sample,
                [(5, &marked), (6, &different)]
            )
            .is_none()
        );
        assert!(
            single_alternate(
                ProcessPhase::Importing,
                true,
                &sample,
                [(5, &short), (6, &short)]
            )
            .is_none()
        );
        assert!(
            single_alternate(
                ProcessPhase::Importing,
                true,
                &sample,
                [(5, &sample), (6, &marked)]
            )
            .is_none()
        );
        assert!(single_alternate(ProcessPhase::Importing, true, &sample, [(5, &sample)]).is_none());
        assert!(
            single_alternate(
                ProcessPhase::Importing,
                true,
                &nonvanilla,
                [(5, &nonvanilla_marked)]
            )
            .is_none()
        );
        Ok(())
    }
}
