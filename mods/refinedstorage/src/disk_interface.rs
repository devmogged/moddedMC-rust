//! Six disk slots, persistent settings and exact cartridge ownership.
//! Digital and admitted native transfers commit both owners through durable CAS.
use crate::{
    Runtime, decorated, disk,
    fluid_storage::{self, Resource},
    indicator,
    item_exchange::{Change, ExternalSlots},
    network::{self, Network, Role},
    player_storage,
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy::{self, Access, Target},
    transfer::{self, Endpoint, External, FILTER_SLOTS, Port, Provider, Upgrade},
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    containers::{self, BatchCredit, MixedItemBatch},
    content::{EntitySnapshot, World},
    interaction::{BlockUseResult, PlayerWillDestroy, UseBlock},
    inventory_menu::{Action, Control},
    multi_entity_cas::Participant,
};

const KEY: &str = "refinedstorage_disk_interface";
const MODE: u64 = 1860;
const FILTER_RESOURCE: u64 = 1861;
const SLOTS: usize = crate::release_layouts::DISK_INTERFACE_SLOTS;
const INPUTS: usize = SLOTS / 2;

/// Released processResult: a failed input does not monopolize the ticker.
/// Success (including a full output tray) or partial transfer ends the tick.
enum InputResult<T = ()> {
    Ready,
    Blocked,
    Pending,
    Transfer(Stack, T),
    /// The selected complete multi-row work proved its source exhausted
    /// (or this cartridge full) in the same paid work image.
    TransferComplete(Stack, T),
}

pub struct Interface {
    pub disks: [Option<Stack>; SLOTS],
    pub policy: Port,
    pub extract: bool,
    pub fluid_filters: [Option<Resource>; FILTER_SLOTS],
    /// Vanilla menu actions do not expose the click button. A dedicated
    /// selector replaces the release's alternate (right-click) factory.
    pub(crate) fluid_edit: bool,
}

impl Default for Interface {
    fn default() -> Self {
        Self {
            disks: std::array::from_fn(|_| None),
            policy: Port::defaults(false),
            extract: false,
            fluid_filters: std::array::from_fn(|_| None),
            fluid_edit: false,
        }
    }
}

impl Settings for Interface {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(raw) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(raw) = raw else {
            return None;
        };
        let mut state = Self {
            policy: Port::decode(raw, false)?,
            extract: match raw.get("extract")? {
                Value::Byte(0) => false,
                Value::Byte(1) => true,
                _ => return None,
            },
            ..Self::default()
        };
        if state
            .policy
            .upgrades
            .iter()
            .any(|item| item.id == crate::regulator::ID)
        {
            return None;
        }
        let Value::List(disks) = raw.get("disks")? else {
            return None;
        };
        if disks.len() != SLOTS {
            return None;
        }
        for (slot, entry) in state.disks.iter_mut().zip(disks) {
            let Value::Compound(entry) = entry else {
                return None;
            };
            if !entry.is_empty() {
                let stack = Stack::parse(&fastnbt::to_bytes(entry).ok()?)?;
                disk::load_cartridge(&stack)?;
                *slot = Some(stack);
            }
        }
        if let Some(raw) = raw.get("fluid_edit") {
            state.fluid_edit = match raw {
                Value::Byte(0) => false,
                Value::Byte(1) => true,
                _ => return None,
            };
        }
        if let Some(raw) = raw.get("fluid_filters") {
            let Value::List(entries) = raw else {
                return None;
            };
            if entries.len() != FILTER_SLOTS {
                return None;
            }
            for ((slot, item_filter), entry) in state
                .fluid_filters
                .iter_mut()
                .zip(state.policy.filters.iter())
                .zip(entries)
            {
                let Value::Compound(fields) = entry else {
                    return None;
                };
                if fields.is_empty() {
                    continue;
                }
                if item_filter.is_some() {
                    return None;
                }
                let mut records = fluid_storage::decode_records(&Value::List(vec![entry.clone()]))?;
                let record = records.pop()?;
                if record.amount != fluid_storage::BUCKET {
                    return None;
                }
                *slot = Some(record.resource);
            }
        }
        Some(state)
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut raw = Compound::new();
        self.policy.encode(&mut raw)?;
        raw.insert("extract".into(), Value::Byte(i8::from(self.extract)));
        raw.insert("fluid_edit".into(), Value::Byte(i8::from(self.fluid_edit)));
        let mut fluids = Vec::with_capacity(FILTER_SLOTS);
        for (fluid, item) in self.fluid_filters.iter().zip(self.policy.filters.iter()) {
            let entry = if let Some(resource) = fluid {
                if item.is_some() {
                    return None;
                }
                let Value::List(mut records) =
                    fluid_storage::encode_records(&[fluid_storage::Record {
                        resource: resource.clone(),
                        amount: fluid_storage::BUCKET,
                    }])
                else {
                    return None;
                };
                records.pop()?
            } else {
                Value::Compound(Compound::new())
            };
            fluids.push(entry);
        }
        raw.insert("fluid_filters".into(), Value::List(fluids));
        let mut disks = Vec::with_capacity(SLOTS);
        for slot in &self.disks {
            let entry = if let Some(stack) = slot {
                disk::load_cartridge(stack)?;
                fastnbt::from_bytes::<Compound>(&stack.raw).ok()?
            } else {
                Compound::new()
            };
            disks.push(Value::Compound(entry));
        }
        raw.insert("disks".into(), Value::List(disks));
        root.insert(KEY.into(), Value::Compound(raw));
        Some(())
    }
}

impl Interface {
    fn set_filter(&mut self, index: usize, item: Option<&Stack>) -> bool {
        let Some(slot) = self.fluid_filters.get_mut(index) else {
            return false;
        };
        if let Some(fluid) = item
            .filter(|_| self.fluid_edit)
            .and_then(fluid_storage::from_bucket)
        {
            let changed = slot.as_ref() != Some(&fluid);
            *slot = Some(fluid);
            return self.policy.filters.set(index, None) || changed;
        }
        let fluid_removed = slot.take().is_some();
        self.policy.filters.set(index, item) || fluid_removed
    }

    fn allows_fluid(&self, resource: &Resource) -> bool {
        let found = self.fluid_filters.iter().flatten().any(|filter| {
            if self.policy.fuzzy {
                filter.id == resource.id
            } else {
                filter == resource
            }
        });
        found == self.policy.allowlist
    }

    fn install(&mut self, item: &Stack) -> bool {
        if disk::load_cartridge(item).is_none() {
            return false;
        }
        let Some(slot) = self.disks[..INPUTS].iter_mut().find(|slot| slot.is_none()) else {
            return false;
        };
        *slot = Some(item.clone());
        true
    }

    /// Plan one successful input operation. A failed input may be skipped;
    /// a partial transfer or completion ends the current work cycle.
    fn prepare_work<T>(
        &mut self,
        mut classify: impl FnMut(&Stack, &disk::Disk, &Self) -> InputResult<T>,
    ) -> Option<Option<T>> {
        for input in 0..INPUTS {
            let Some(stack) = &self.disks[input] else {
                continue;
            };
            let disk = disk::load_cartridge(stack)?;
            match classify(stack, &disk, self) {
                InputResult::Blocked => continue,
                InputResult::Pending => return None,
                InputResult::Transfer(replacement, edit) => {
                    // The released insert operation tests its source again
                    // after the paid transfer and moves a finished cartridge
                    // to the first free output in that same work cycle.
                    // Keep other transfer modes on their existing path.
                    let destination = if !self.extract
                        && !disk.tier.fluid()
                        && cartridge_ready(&disk::load_cartridge(&replacement)?, self)
                    {
                        (INPUTS..SLOTS)
                            .find(|&i| self.disks[i].is_none())
                            .unwrap_or(input)
                    } else {
                        input
                    };
                    self.disks[input] = None;
                    self.disks[destination] = Some(replacement);
                    return Some(Some(edit));
                }
                InputResult::TransferComplete(replacement, edit) => {
                    let destination = (INPUTS..SLOTS)
                        .find(|&i| self.disks[i].is_none())
                        .unwrap_or(input);
                    self.disks[input] = None;
                    self.disks[destination] = Some(replacement);
                    return Some(Some(edit));
                }
                InputResult::Ready => {
                    let output = (INPUTS..SLOTS).find(|&i| self.disks[i].is_none())?;
                    self.disks[output] = self.disks[input].take();
                    return Some(None);
                }
            }
        }
        None
    }
}

fn cartridge_ready(disk: &disk::Disk, state: &Interface) -> bool {
    if state.extract {
        !disk.tier.unlimited() && disk.remaining() == 0
    } else {
        !disk
            .items
            .iter()
            .any(|entry| state.policy.allows(&entry.sample))
            && !disk
                .fluids
                .iter()
                .any(|entry| state.allows_fluid(&entry.resource))
    }
}

fn transfer_quota(disk: &disk::Disk, policy: &Port) -> u64 {
    if disk.tier.fluid() {
        if policy.rate() == 64 { 16_000 } else { 1_000 }
    } else {
        u64::from(policy.rate())
    }
}

/// Stage both sides of one resource transfer without writing either owner.
/// A target may accept less than the simulated cartridge quota. Rebuild the
/// cartridge from the original contents for that exact accepted amount.
/// The caller commits both complete preimages together (#541).
fn prepare_pair<T>(
    stack: &Stack,
    disk: &disk::Disk,
    extract: bool,
    wanted: u64,
    mut change: impl FnMut(&mut disk::Disk, u64, bool) -> u64,
    prepare_target: impl FnOnce(u64) -> Option<(T, u64)>,
) -> Option<(Stack, T, u64)> {
    let mut candidate = disk.clone();
    let possible = change(&mut candidate, wanted, extract);
    if possible == 0 || possible > wanted {
        return None;
    }
    let (edit, accepted) = prepare_target(possible)?;
    if accepted == 0 || accepted > possible {
        return None;
    }
    if accepted != possible {
        candidate = disk.clone();
        if change(&mut candidate, accepted, extract) != accepted {
            return None;
        }
    }
    Some((
        disk::replace_cartridge_contents(stack, &candidate)?,
        edit,
        accepted,
    ))
}

type PreparedPair = (Stack, (EntitySnapshot, Vec<u8>), u64);
enum TargetEdit<'w> {
    SavedCell(Pos, EntitySnapshot, Vec<u8>),
    NativeSlot(Change<'w>),
    NativeBatch(NativeStackBatch),
}

struct NativeStackCredit {
    slot: u32,
    expected: Vec<u8>,
    offered: Vec<u8>,
}

struct NativeStackBatch {
    service: MixedItemBatch,
    endpoint: Endpoint,
    state: u32,
    contact: (Pos, EntitySnapshot),
    controller: (Pos, EntitySnapshot),
    occupied: Vec<(u32, Stack)>,
    credits: Vec<NativeStackCredit>,
}

impl NativeStackBatch {
    fn commit(&self, api: Runtime, world: World<'_>, owner: Participant<'_>) -> bool {
        // Re-read the same complete native page immediately before the
        // existing credit journal. Selected slots are fenced by that journal;
        // ordinary fixed serial topology is the bounded admission scope.
        let Some((state, current)) = barrel_stack_page(api, world, self.endpoint) else {
            return false;
        };
        if state != self.state
            || current.len() != self.occupied.len()
            || current
                .iter()
                .zip(&self.occupied)
                .any(|((slot, item), (old_slot, old))| {
                    slot != old_slot || item.count != old.count || !item.same_item(old)
                })
        {
            return false;
        }
        let credits: Vec<_> = self
            .credits
            .iter()
            .map(|credit| BatchCredit {
                slot: credit.slot,
                expected: &credit.expected,
                offered: &credit.offered,
            })
            .collect();
        // The actual contact touches the sided Barrel; the unchanged contact
        // and Controller plus the changed disk owner share the existing journal.
        self.service.credit(
            world,
            self.endpoint.pos,
            self.endpoint.face,
            self.state,
            false,
            &credits,
            &[
                owner,
                Participant {
                    position: self.contact.0,
                    expected: &self.contact.1,
                    replacement: &self.contact.1.nbt,
                },
                Participant {
                    position: self.controller.0,
                    expected: &self.controller.1,
                    replacement: &self.controller.1.nbt,
                },
            ],
        )
    }
}

fn transfer_result<'w>(target: &Target, pair: PreparedPair) -> InputResult<TargetEdit<'w>> {
    let (stack, (before, bytes), _) = pair;
    InputResult::Transfer(stack, TargetEdit::SavedCell(target.site, before, bytes))
}

fn prepare_item_pair(
    world: World<'_>,
    stack: &Stack,
    disk: &disk::Disk,
    extract: bool,
    item: &Stack,
    wanted: u64,
    target: &Target,
) -> Option<PreparedPair> {
    prepare_pair(
        stack,
        disk,
        extract,
        wanted,
        |cell, amount, insert| {
            let amount = u32::try_from(amount).unwrap_or(u32::MAX);
            u64::from(if insert {
                cell.insert(item, amount)
            } else {
                cell.withdraw(item, amount)
            })
        },
        |amount| {
            let (before, bytes, moved) =
                target.prepare_move(world, item, u32::try_from(amount).ok()?, !extract)?;
            Some(((before, bytes), u64::from(moved.accepted)))
        },
    )
}

fn prepare_fluid_pair(
    world: World<'_>,
    stack: &Stack,
    disk: &disk::Disk,
    extract: bool,
    resource: &Resource,
    wanted: u64,
    target: &Target,
) -> Option<PreparedPair> {
    prepare_pair(
        stack,
        disk,
        extract,
        wanted,
        |cell, amount, insert| fluid_storage::change_disk(cell, resource, amount, insert),
        |amount| {
            let (before, bytes, (accepted, _)) =
                target.prepare_fluid_move(world, resource, amount, !extract)?;
            Some(((before, bytes), accepted))
        },
    )
}

/// Admit only an order-independent Stack work: all eligible physical rows
/// fit the same finite quota and the complete destination capacity. Keep
/// the old contested partial-provider paths when any row cannot be paid.
fn stack_work_rows(
    source: &[disk::Record],
    quota: u64,
    capacity: u64,
    mut allows: impl FnMut(&Stack) -> bool,
) -> Option<Vec<&disk::Record>> {
    let mut rows = Vec::new();
    let mut total = 0u64;
    for entry in source {
        if !allows(&entry.sample) {
            continue;
        }
        total = total.checked_add(entry.count)?;
        if entry.count == 0 || total > quota || total > capacity {
            return None;
        }
        if rows
            .iter()
            .any(|prior: &&disk::Record| prior.sample.same_item(&entry.sample))
        {
            return None;
        }
        rows.push(entry);
    }
    (rows.len() > 1).then_some(rows)
}

/// Carry the released Stack quota across the actual resources of one
/// finite owned item bank and this exact cartridge. All rows extend the
/// same pure bank image; publish both original cells only once.
fn classify_owned_stack_work<'w>(
    world: World<'w>,
    stack: &Stack,
    disk: &disk::Disk,
    state: &Interface,
    target: &Target,
) -> Option<InputResult<TargetEdit<'w>>> {
    let (before, bank_contents) = target.stack_work_item_snapshot(world)?;
    let (source, capacity) = if state.extract {
        (&bank_contents.items, disk.remaining())
    } else {
        (&disk.items, bank_contents.remaining())
    };
    let rows = stack_work_rows(
        source,
        transfer_quota(disk, &state.policy),
        capacity,
        |item| state.policy.allows(item) && target.stack_work_allows(item, !state.extract),
    )?;
    let mut bank = before.nbt.clone();
    let mut cartridge = disk.clone();
    for entry in rows {
        let amount = u32::try_from(entry.count).ok()?;
        let (replacement, moved) = target.prepare_stack_work_move(
            world,
            &before,
            &bank,
            &entry.sample,
            amount,
            !state.extract,
        )?;
        if moved.accepted != amount || moved.stored != amount {
            return None;
        }
        let paid = if state.extract {
            cartridge.insert(&entry.sample, amount)
        } else {
            cartridge.withdraw(&entry.sample, amount)
        };
        if paid != amount {
            return None;
        }
        bank = replacement;
    }
    // The released transfer checks its source again after the paid rows.
    // Re-decode this exact staged bank, not the old live preimage. The only
    // newly admitted extraction path can prove inherent full or exhausted
    // eligible stock, so it can move the paid cartridge in the same CAS.
    let complete = if state.extract {
        let staged = disk::decode_block(&fastnbt::from_bytes(&bank).ok()?, bank_contents.tier)?;
        cartridge_ready(&cartridge, state)
            || !staged.items.iter().any(|row| {
                state.policy.allows(&row.sample) && target.stack_work_allows(&row.sample, false)
            })
    } else {
        false
    };
    let replacement = disk::replace_cartridge_contents(stack, &cartridge)?;
    let edit = TargetEdit::SavedCell(target.site, before, bank);
    Some(if complete {
        InputResult::TransferComplete(replacement, edit)
    } else {
        InputResult::Transfer(replacement, edit)
    })
}

/// Read-only transfer preparation. A rejected capacity/filter check does not
/// edit either owner. Unknown external sources are deliberately not treated
/// as empty. A positive plan carries the target's exact preimage and edit.
fn classify<'w>(
    world: World<'w>,
    stack: &Stack,
    disk: &disk::Disk,
    state: &Interface,
    targets: &[Target],
    external: bool,
) -> Option<InputResult<TargetEdit<'w>>> {
    if cartridge_ready(disk, state) {
        return Some(InputResult::Ready);
    }
    if external {
        return Some(InputResult::Pending);
    }
    let policy = &state.policy;
    let quota = transfer_quota(disk, policy);
    if state.extract {
        let mut available = false;
        for target in targets {
            if target.policy.access == Access::Insert {
                continue;
            }
            for entry in target
                .records(world)?
                .into_iter()
                .filter(|_| !disk.tier.fluid())
            {
                if !policy.allows(&entry.sample) {
                    continue;
                }
                available = true;
                if let Some(pair) = prepare_item_pair(
                    world,
                    stack,
                    disk,
                    true,
                    &entry.sample,
                    entry.count.min(quota),
                    target,
                ) {
                    return Some(transfer_result(target, pair));
                }
            }
            for entry in target
                .fluid_records(world)?
                .into_iter()
                .filter(|_| disk.tier.fluid())
            {
                if state.allows_fluid(&entry.resource) {
                    available = true;
                    if let Some(pair) = prepare_fluid_pair(
                        world,
                        stack,
                        disk,
                        true,
                        &entry.resource,
                        entry.amount.min(quota),
                        target,
                    ) {
                        return Some(transfer_result(target, pair));
                    }
                }
            }
        }
        return Some(if available {
            InputResult::Blocked
        } else {
            InputResult::Ready
        });
    }
    for target in targets {
        for entry in &disk.items {
            if policy.allows(&entry.sample)
                && let Some(pair) = prepare_item_pair(
                    world,
                    stack,
                    disk,
                    false,
                    &entry.sample,
                    entry.count.min(quota),
                    target,
                )
            {
                return Some(transfer_result(target, pair));
            }
        }
        for entry in &disk.fluids {
            if state.allows_fluid(&entry.resource)
                && let Some(pair) = prepare_fluid_pair(
                    world,
                    stack,
                    disk,
                    false,
                    &entry.resource,
                    entry.amount.min(quota),
                    target,
                )
            {
                return Some(transfer_result(target, pair));
            }
        }
    }
    Some(InputResult::Blocked)
}

fn is_barrel(api: Runtime, world: World<'_>, endpoint: Endpoint) -> bool {
    let mut block = [moddedmc_api::content::UNLOADED_STATE];
    world.read(&[endpoint.pos], &mut block)
        && api
            .content
            .describe_state(block[0])
            .is_some_and(|name| name.split('[').next() == Some("minecraft:barrel"))
}

/// An ordinary local native Barrel uses the actual sided slot journal.
fn classify_barrel<'w>(
    api: Runtime,
    world: World<'w>,
    endpoint: Endpoint,
    external: &External,
    stack: &Stack,
    disk: &disk::Disk,
    state: &Interface,
) -> Option<InputResult<TargetEdit<'w>>> {
    if cartridge_ready(disk, state) {
        return Some(InputResult::Ready);
    }
    if disk.tier.fluid() {
        return Some(InputResult::Pending);
    }
    if !is_barrel(api, world, endpoint) {
        return Some(InputResult::Pending);
    }
    let slots = ExternalSlots::open(api, world, endpoint)?;
    classify_barrel_slots(&slots, external, stack, disk, state)
}

const ORDINARY_BARREL_SLOTS: u32 = 27;

type NativeStackRoute = ((Pos, EntitySnapshot), (Pos, EntitySnapshot), External);

fn native_stack_route(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    net: &Network,
    endpoint: Endpoint,
) -> Option<NativeStackRoute> {
    let [(contact, face)] = net.external.as_slice() else {
        return None;
    };
    let direct = |pos| (0..6).any(|side| network::neighbor(net.controller, side) == Some(pos));
    if net.nodes.len() != 3
        || !net.drives.is_empty()
        || !net.storage_blocks.is_empty()
        || !net.bridges.is_empty()
        || !net.transmitters.is_empty()
        || !direct(site)
        || !direct(*contact)
        || transfer::endpoint(*contact, *face)? != endpoint
    {
        return None;
    }
    let machine = world.entity_snapshot(site)?;
    if crate::blocks::node(api.content, machine.state)?.role != Role::DiskInterface {
        return None;
    }
    let before = world.entity_snapshot(*contact)?;
    let node = crate::blocks::node(api.content, before.state)?;
    let policy = External::decode(&fastnbt::from_bytes(&before.nbt).ok()?)?;
    let root = world.entity_snapshot(net.controller)?;
    if node.role != Role::External
        || node.face != *face
        || !policy.can_insert
        || policy.redstone != storage_policy::Redstone::Ignore
        || crate::blocks::node(api.content, root.state)?.role != Role::Controller
    {
        return None;
    }
    Some(((*contact, before), (net.controller, root), policy))
}

/// One complete ordinary native page. Missing, truncated or loot-bearing
/// providers cannot authorize the new all-row batch.
fn barrel_stack_page(
    api: Runtime,
    world: World<'_>,
    endpoint: Endpoint,
) -> Option<(u32, Vec<(u32, Stack)>)> {
    let mut live = [moddedmc_api::content::UNLOADED_STATE];
    if !world.read(&[endpoint.pos], &mut live)
        || api.content.describe_state(live[0])?.split('[').next()? != "minecraft:barrel"
        || !containers::require_catalogue_bucket()
            .ok()?
            .can_inspect_native(world, endpoint.pos, live[0])
    {
        return None;
    }
    let container = api.containers.at(world, endpoint.pos, endpoint.face)?;
    if container.slots()? != ORDINARY_BARREL_SLOTS {
        return None;
    }
    let page = container.page(0, ORDINARY_BARREL_SLOTS)?;
    if page.next != ORDINARY_BARREL_SLOTS {
        return None;
    }
    let mut occupied = page
        .stacks
        .into_iter()
        .map(|(slot, raw)| (slot < ORDINARY_BARREL_SLOTS).then_some((slot, Stack::parse(&raw)?)))
        .collect::<Option<Vec<_>>>()?;
    occupied.sort_unstable_by_key(|(slot, _)| *slot);
    // With every physical slot occupied, the chosen pre-existing exact
    // matching stacks are the only possible destinations irrespective of
    // the platform's empty-slot or resource iteration ordering.
    if occupied.len() != ORDINARY_BARREL_SLOTS as usize
        || occupied.windows(2).any(|rows| rows[0].0 == rows[1].0)
    {
        return None;
    }
    Some((live[0], occupied))
}

/// One already matching physical slot has room for this entire row, with
/// no competing partial slot or malformed matching capacity.
fn unique_native_stack_room<'a>(
    occupied: &'a [(u32, Stack)],
    sample: &Stack,
    amount: u32,
) -> Option<&'a (u32, Stack)> {
    if amount == 0 || amount > 64 {
        return None;
    }
    let mut available = None;
    for entry in occupied.iter().filter(|(_, item)| item.same_item(sample)) {
        if entry.1.count > 64 {
            return None;
        }
        if entry.1.count < 64 {
            if available.is_some() || amount > 64 - entry.1.count {
                return None;
            }
            available = Some(entry);
        }
    }
    available
}

/// Admit one exact already matching physical stack per resource. This avoids
/// claiming unverified assignment of competing empty slots or partial merges.
fn native_stack_credit(
    api: Runtime,
    slots: &ExternalSlots<'_>,
    (endpoint, state): (Endpoint, u32),
    occupied: &[(u32, Stack)],
    external: &External,
    entry: &disk::Record,
) -> Option<NativeStackCredit> {
    let amount = u32::try_from(entry.count).ok()?;
    if !external.permits_item(&entry.sample, true)
        || api.stacks.info(&entry.sample.raw)?.max_count != 64
    {
        return None;
    }
    let (slot, old) = unique_native_stack_room(occupied, &entry.sample, amount)?;
    let (_, moved, change) = slots.plan(*slot, external, &entry.sample, amount, true, false)?;
    let Change::Slot {
        endpoint: target,
        state: observed,
        slot: selected,
        expected,
        raw,
        insert: true,
        ..
    } = change
    else {
        return None;
    };
    let prior = Stack::parse(&expected)?;
    let offered = Stack::parse(&raw)?;
    if target != endpoint
        || observed != state
        || selected != *slot
        || moved != amount
        || !prior.same_item(old)
        || prior.count != old.count
        || !offered.same_item(&entry.sample)
        || offered.count != amount
    {
        return None;
    }
    Some(NativeStackCredit {
        slot: selected,
        expected,
        offered: raw,
    })
}

/// All eligible physical disk rows fit this one ordinary provider, with no
/// contention for their matching slots. Preserve existing partial paths.
fn classify_native_stack_insert<'w>(
    api: Runtime,
    world: World<'w>,
    (site, net): (Pos, &Network),
    endpoint: Endpoint,
    stack: &Stack,
    disk: &disk::Disk,
    state: &Interface,
) -> Option<InputResult<TargetEdit<'w>>> {
    if state.extract || disk.tier.fluid() || disk.tier.unlimited() || state.policy.rate() != 64 {
        return None;
    }
    let service = containers::require_mixed_item_batch().ok()?;
    let (contact, controller, external) = native_stack_route(api, world, site, net, endpoint)?;
    let rows = stack_work_rows(
        &disk.items,
        transfer_quota(disk, &state.policy),
        64,
        |item| state.policy.allows(item),
    )?;
    let (native_state, occupied) = barrel_stack_page(api, world, endpoint)?;
    let slots = ExternalSlots::open_readonly(api, world, endpoint)?;
    if slots.size != ORDINARY_BARREL_SLOTS {
        return None;
    }
    let mut cartridge = disk.clone();
    let mut credits = Vec::<NativeStackCredit>::new();
    for entry in rows {
        let credit = native_stack_credit(
            api,
            &slots,
            (endpoint, native_state),
            &occupied,
            &external,
            entry,
        )?;
        let amount = u32::try_from(entry.count).ok()?;
        if credits.iter().any(|prior| prior.slot == credit.slot)
            || cartridge.withdraw(&entry.sample, amount) != amount
        {
            return None;
        }
        credits.push(credit);
    }
    if !cartridge_ready(&cartridge, state) {
        return None;
    }
    let replacement = disk::replace_cartridge_contents(stack, &cartridge)?;
    Some(InputResult::TransferComplete(
        replacement,
        TargetEdit::NativeBatch(NativeStackBatch {
            service,
            endpoint,
            state: native_state,
            contact,
            controller,
            occupied,
            credits,
        }),
    ))
}

fn classify_barrel_slots<'w>(
    slots: &ExternalSlots<'w>,
    external: &External,
    stack: &Stack,
    disk: &disk::Disk,
    state: &Interface,
) -> Option<InputResult<TargetEdit<'w>>> {
    let quota = transfer_quota(disk, &state.policy);
    let mut available = false;
    for slot in 0..slots.size {
        let sample = slots.sample(slot)?;
        if state.extract {
            let Some(item) = sample
                .as_ref()
                .filter(|item| external.permits_item(item, false) && state.policy.allows(item))
            else {
                continue;
            };
            available = true;
            if let Some((next, edit, _)) = prepare_pair(
                stack,
                disk,
                true,
                quota.min(u64::from(item.count)),
                |disk, amount, _| u64::from(disk.insert(item, amount as u32)),
                |amount| {
                    let (_, accepted, plan) =
                        slots.plan(slot, external, item, amount as u32, false, false)?;
                    Some((plan, u64::from(accepted)))
                },
            ) {
                return Some(InputResult::Transfer(next, TargetEdit::NativeSlot(edit)));
            }
        } else {
            for entry in &disk.items {
                let item = &entry.sample;
                if !state.policy.allows(item) {
                    continue;
                }
                if let Some((next, edit, _)) = prepare_pair(
                    stack,
                    disk,
                    false,
                    quota.min(entry.count),
                    |disk, amount, _| u64::from(disk.withdraw(item, amount as u32)),
                    |amount| {
                        let (_, accepted, plan) =
                            slots.plan(slot, external, item, amount as u32, true, false)?;
                        Some((plan, u64::from(accepted)))
                    },
                ) {
                    return Some(InputResult::Transfer(next, TargetEdit::NativeSlot(edit)));
                }
            }
        }
    }
    Some(if state.extract && !available {
        InputResult::Ready
    } else {
        InputResult::Blocked
    })
}

/// An existing exact stock observation admits only a loaded, independent
/// wooden Tank. A grouped shape, packed shell or linked archive must keep the
/// old mixed route pending; do not infer a writable provider from a tank list.
fn local_fluid_tank(api: Runtime, world: World<'_>, endpoint: Endpoint) -> bool {
    use moddedmc_api::{fluid_world, services::item_fluid::Fluid};

    let Some(saved) = world.entity_snapshot(endpoint.pos) else {
        return false;
    };
    if !api.content.describe_state(saved.state).is_some_and(|name| {
        name.split('[').next() == Some("sophisticatedstorage:tank") && !name.contains("form=")
    }) {
        return false;
    }
    let Ok(stock) = fluid_world::require_stock_view() else {
        return false;
    };
    // StockView distinguishes a loaded empty bank from refusal even if this
    // ordinary resource is absent. Only the provider's own read can admit it.
    let water = Fluid {
        id: "minecraft:water".into(),
        components: Vec::new(),
    };
    matches!(
        stock.read(
            world,
            world,
            (endpoint.pos, endpoint.face, saved.state),
            Some(&saved),
            &water,
        ),
        fluid_world::KnownFluidStock::Loaded { bank, .. } if bank == endpoint.pos
    )
}

/// Order a local cartridge's owned banks and one admitted physical provider.
/// Refusal is distinct from emptiness; only the existing exact pair journal
/// can publish a transfer. The mixed fluid scope is one independent Tank.
fn classify_mixed<'w>(
    api: Runtime,
    world: World<'w>,
    stack: &Stack,
    disk: &disk::Disk,
    state: &Interface,
    targets: &[Target],
    external: &[(Endpoint, External)],
) -> Option<InputResult<TargetEdit<'w>>> {
    if cartridge_ready(disk, state) {
        return Some(InputResult::Ready);
    }
    let [(endpoint, _)] = external else {
        return Some(InputResult::Pending);
    };
    let slots = if disk.tier.fluid() {
        if !local_fluid_tank(api, world, *endpoint) {
            return Some(InputResult::Pending);
        }
        None
    } else {
        if !is_barrel(api, world, *endpoint) {
            return Some(InputResult::Pending);
        }
        Some(ExternalSlots::open_readonly(api, world, *endpoint)?)
    };
    let mut blocked = false;
    for provider in transfer::providers(external, targets, !state.extract) {
        let result = match provider {
            Provider::Physical(endpoint, policy) => {
                if let Some(slots) = &slots {
                    classify_barrel_slots(slots, policy, stack, disk, state)?
                } else if state.extract && !policy.can_extract {
                    InputResult::Ready
                } else if !state.extract && !policy.can_insert {
                    InputResult::Blocked
                } else {
                    classify_external_fluid(world, stack, disk, state, endpoint, policy)?
                }
            }
            Provider::Digital(target) => classify(
                world,
                stack,
                disk,
                state,
                std::slice::from_ref(target),
                false,
            )?,
        };
        match result {
            result @ (InputResult::Transfer(..)
            | InputResult::TransferComplete(..)
            | InputResult::Pending) => return Some(result),
            InputResult::Blocked => blocked = true,
            InputResult::Ready => {}
        }
    }
    Some(if blocked || !state.extract {
        InputResult::Blocked
    } else {
        InputResult::Ready
    })
}

/// A single external tank can participate only through its registered,
/// side-qualified provider plan. A read or simulation alone cannot debit a disk.
fn classify_external_fluid<'w>(
    world: World<'w>,
    stack: &Stack,
    disk: &disk::Disk,
    state: &Interface,
    endpoint: Endpoint,
    policy: &External,
) -> Option<InputResult<TargetEdit<'w>>> {
    if cartridge_ready(disk, state) {
        return Some(InputResult::Ready);
    }
    let allowed = if state.extract {
        policy.can_extract
    } else {
        policy.can_insert
    };
    if !disk.tier.fluid() || !allowed {
        return Some(InputResult::Pending);
    }
    let tanks = fluid_storage::external_tanks(world, endpoint)?;
    if tanks.is_empty() {
        return Some(InputResult::Pending);
    }
    let quota = transfer_quota(disk, &state.policy);
    let prepared = |resource: &Resource, available: u64| {
        if !resource.valid()
            || !state.allows_fluid(resource)
            || !policy.permits_fluid(resource, !state.extract)
        {
            return None;
        }
        let (cartridge, (before, bytes), _) = prepare_pair(
            stack,
            disk,
            state.extract,
            available.min(quota),
            |cell, amount, insert| fluid_storage::change_disk(cell, resource, amount, insert),
            |amount| {
                let (before, bytes, accepted) = fluid_storage::prepare_external(
                    world,
                    endpoint,
                    resource,
                    u32::try_from(amount).ok()?,
                    !state.extract,
                )?;
                Some(((before, bytes), accepted))
            },
        )?;
        Some(InputResult::Transfer(
            cartridge,
            TargetEdit::SavedCell(endpoint.pos, before, bytes),
        ))
    };
    if state.extract {
        let mut available = false;
        for tank in tanks {
            let Some(fluid) = tank.fluid.filter(|_| tank.amount > 0) else {
                continue;
            };
            let components = if fluid.components.is_empty() {
                Compound::new()
            } else {
                fastnbt::from_bytes(&fluid.components).ok()?
            };
            let resource = Resource {
                id: fluid.id,
                components,
            };
            if !state.allows_fluid(&resource) || !policy.permits_fluid(&resource, false) {
                continue;
            }
            available = true;
            if let Some(delta) = prepared(&resource, u64::from(tank.amount)) {
                return Some(delta);
            }
        }
        return Some(if available {
            InputResult::Blocked
        } else {
            InputResult::Ready
        });
    }
    for entry in &disk.fluids {
        if let Some(delta) = prepared(&entry.resource, entry.amount) {
            return Some(delta);
        }
    }
    Some(InputResult::Blocked)
}

// Transient live block-entity phase, never persisted with a disk or settings.
#[derive(Clone, Copy)]
pub(super) struct ActiveTick {
    pub(super) state: u32,
    pub(super) incarnation: u64,
    pub(super) phase: i32,
}

impl ActiveTick {
    pub(super) fn due(self, rate: u64) -> bool {
        // Java's signed remainder has the same zero test, including MIN.
        u64::from(self.phase.unsigned_abs()).is_multiple_of(rate)
    }
}

// The fast phase gate needs only the real current Port settings, not a
// decode of every cartridge. Work revalidates the complete admitted image.
pub(super) fn active_policy(snapshot: &EntitySnapshot) -> Option<Port> {
    let root = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
    let Some(raw) = root.get(KEY) else {
        return Some(Port::defaults(false));
    };
    let Value::Compound(raw) = raw else {
        return None;
    };
    Port::decode(raw, false)
}

pub(super) fn work(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    net: &Network,
    active: Option<ActiveTick>,
) {
    let Some((before, replacement, edit)) =
        settings::prepare::<Interface, _>(world, site, |state| {
            if active.is_some_and(|tick| !tick.due(state.policy.work_tick_rate()))
                || !state.policy.enabled(world.has_neighbor_signal(site))
            {
                return None;
            }
            let targets = storage_policy::targets(api, world, net, !state.extract)?;
            let external = if net.external.len() == 1 {
                transfer::external_connections(world, net, !state.extract)
            } else {
                Vec::new()
            };
            let sole_external = match external.as_slice() {
                [(endpoint, policy)] if endpoint.pos != site => Some((*endpoint, policy)),
                _ => None,
            };
            state.prepare_work(|stack, disk, state| {
                if !disk.tier.fluid()
                    && !disk.tier.unlimited()
                    && state.policy.rate() == 64
                    && net.external.is_empty()
                    && net.drives.is_empty()
                    && net.bridges.is_empty()
                    && net.storage_blocks.len() == 1
                    && let [target] = targets.as_slice()
                    && target.stack_work_item_bank()
                    && let Some(planned) =
                        classify_owned_stack_work(world, stack, disk, state, target)
                {
                    return planned;
                }
                if let Some((endpoint, policy)) = sole_external {
                    if targets.is_empty() {
                        if let Some(planned) = classify_native_stack_insert(
                            api,
                            world,
                            (site, net),
                            endpoint,
                            stack,
                            disk,
                            state,
                        ) {
                            return planned;
                        }
                        let planned = if disk.tier.fluid() {
                            classify_external_fluid(world, stack, disk, state, endpoint, policy)
                        } else {
                            classify_barrel(api, world, endpoint, policy, stack, disk, state)
                        };
                        return planned.unwrap_or(InputResult::Pending);
                    }
                    let mixed_fluid = disk.tier.fluid()
                        && state.policy.upgrades.is_empty()
                        && net.drives.is_empty()
                        && net.storage_blocks.len() == 1
                        && targets.len() == 1
                        && targets[0]
                            .fluid_capacity(world)
                            .is_some_and(|capacity| capacity > 0);
                    if net.bridges.is_empty() && (!disk.tier.fluid() || mixed_fluid) {
                        return classify_mixed(api, world, stack, disk, state, &targets, &external)
                            .unwrap_or(InputResult::Pending);
                    }
                }
                classify(
                    world,
                    stack,
                    disk,
                    state,
                    &targets,
                    crate::transfer::has_unplanned_external(world, net),
                )
                .unwrap_or(InputResult::Pending)
            })
        })
    else {
        return;
    };
    if active
        .is_some_and(|tick| tick.state != before.state || tick.incarnation != before.incarnation)
    {
        return;
    }
    let owner = Participant {
        position: site,
        expected: &before,
        replacement: &replacement,
    };
    match edit {
        Some(TargetEdit::NativeSlot(change)) => {
            change.commit(api, world, owner);
        }
        Some(TargetEdit::NativeBatch(batch)) => {
            batch.commit(api, world, owner);
        }
        Some(TargetEdit::SavedCell(target, target_before, target_bytes)) => {
            // Neither replacement is published if either participant changed.
            api.multi_entity_cas.compare(
                world,
                &[
                    owner,
                    Participant {
                        position: target,
                        expected: &target_before,
                        replacement: &target_bytes,
                    },
                ],
            );
        }
        None => {
            world.compare_entity(site, &before, &replacement);
        }
    }
}

pub fn use_block(
    api: Runtime,
    ctx: &mut UseBlock<'_>,
    player: &Player<'_>,
    held: Option<&Stack>,
) -> BlockUseResult {
    if let Some(item) = held {
        let is_disk = disk::Tier::from_item(&item.id).is_some();
        if !is_disk
            && !matches!(
                Upgrade::from_item(&item.id),
                Some(Upgrade::Speed | Upgrade::Stack)
            )
        {
            return BlockUseResult::TryEmptyHand;
        }
        let prepared = settings::prepare::<Interface, _>(ctx.world, ctx.position, |state| {
            (if is_disk {
                state.install(item)
            } else {
                state.policy.install_item(item)
            })
            .then_some(())
        });
        if prepared.is_some_and(|(before, bytes, ())| {
            player_storage::debit_held(api, ctx, item, 1, ctx.position, &before, &bytes)
        }) {
            ctx.action_bar("Disk Interface item installed");
        } else {
            ctx.action_bar("Invalid item, full interface or inventory changed");
        }
        return BlockUseResult::Success;
    }
    let _ = crate::show(player, ctx.world, ctx.position, 0, crate::Opened::AtBlock);
    BlockUseResult::Success
}

pub fn render(
    world: World<'_>,
    site: Pos,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<String> {
    let state = settings::load::<Interface>(world, site)?;
    for (index, stack) in state.disks.iter().enumerate() {
        if let Some(stack) = stack {
            slots[index] = indicator(&stack.id);
            controls.push(Control {
                slot: index as u8,
                tag: crate::EJECT_DISK + index as u64,
            });
        }
    }
    for (index, filter) in state.policy.filters.iter().enumerate() {
        slots[9 + index] = if let Some(fluid) = &state.fluid_filters[index] {
            let label = format!("Fluid: {}", fluid.id);
            Stack::of(
                fluid_storage::bucket_item(fluid)
                    .as_deref()
                    .unwrap_or("minecraft:bucket"),
            )
            .and_then(|item| decorated(&item, Some(&label), &[], false))
        } else {
            filter.as_ref().and_then(|item| item.with_count(1))
        };
        controls.push(Control {
            slot: (9 + index) as u8,
            tag: crate::REMOVE_FILTER + index as u64,
        });
    }
    for (index, upgrade) in state.policy.upgrades.iter().enumerate() {
        slots[18 + index] = Some(upgrade.raw.clone());
        controls.push(Control {
            slot: (18 + index) as u8,
            tag: crate::REMOVE_UPGRADE + index as u64,
        });
    }
    for (slot, tag, icon, label) in [
        (
            45,
            crate::PORT_TOGGLE,
            if state.policy.allowlist {
                "minecraft:lime_dye"
            } else {
                "minecraft:red_dye"
            },
            if state.policy.allowlist {
                "Allowlist"
            } else {
                "Blocklist"
            },
        ),
        (
            47,
            FILTER_RESOURCE,
            "minecraft:bucket",
            if state.fluid_edit {
                "Ghost input: fluid alternative"
            } else {
                "Ghost input: item"
            },
        ),
        (
            49,
            crate::PORT_POWER,
            state.policy.redstone.icon(),
            state.policy.redstone.name(),
        ),
        (
            51,
            crate::PORT_FUZZY,
            "minecraft:gray_dye",
            if state.policy.fuzzy {
                "Fuzzy: On"
            } else {
                "Fuzzy: Off"
            },
        ),
        (
            53,
            MODE,
            "minecraft:hopper",
            if state.extract {
                "Extract from network"
            } else {
                "Insert into network"
            },
        ),
    ] {
        slots[slot] = Stack::of(icon).and_then(|item| decorated(&item, Some(label), &[], false));
        controls.push(Control {
            slot: slot as u8,
            tag,
        });
    }
    Some("Disk Interface".into())
}

pub fn menu_action(api: Runtime, ctx: &Action<'_>, site: Pos) -> bool {
    if (crate::REMOVE_FILTER..crate::REMOVE_FILTER + FILTER_SLOTS as u64).contains(&ctx.tag) {
        let Some(item) = crate::cursor_ghost(&api, ctx) else {
            return false;
        };
        return settings::update::<Interface>(ctx.world, site, |state| {
            state.set_filter((ctx.tag - crate::REMOVE_FILTER) as usize, item.as_ref())
        });
    }
    if matches!(
        ctx.tag,
        MODE | FILTER_RESOURCE | crate::PORT_TOGGLE | crate::PORT_POWER | crate::PORT_FUZZY
    ) {
        return settings::update::<Interface>(ctx.world, site, |state| {
            match ctx.tag {
                MODE => state.extract = !state.extract,
                FILTER_RESOURCE => state.fluid_edit = !state.fluid_edit,
                crate::PORT_TOGGLE => state.policy.allowlist = !state.policy.allowlist,
                crate::PORT_POWER => state.policy.redstone = state.policy.redstone.next(),
                _ => state.policy.fuzzy = !state.policy.fuzzy,
            }
            true
        });
    }
    let removed = settings::prepare::<Interface, _>(ctx.world, site, |state| {
        if (crate::EJECT_DISK..crate::EJECT_DISK + SLOTS as u64).contains(&ctx.tag) {
            state.disks[(ctx.tag - crate::EJECT_DISK) as usize].take()
        } else if (crate::REMOVE_UPGRADE..crate::REMOVE_UPGRADE + 4).contains(&ctx.tag) {
            let index = (ctx.tag - crate::REMOVE_UPGRADE) as usize;
            (index < state.policy.upgrades.len()).then(|| state.policy.upgrades.remove(index))
        } else {
            None
        }
    });
    let Some((before, bytes, item)) = removed else {
        return false;
    };
    if player_storage::receive(
        api,
        &ctx.player,
        ctx.world,
        site,
        &before,
        &bytes,
        &item.raw,
    ) {
        true
    } else {
        ctx.player
            .action_bar("Inventory full or Disk Interface changed");
        false
    }
}

/// The block's normal loot drops the block item. Return installed items separately.
pub fn drop_contents(api: Runtime, ctx: &PlayerWillDestroy<'_>) {
    let Some((before, bytes, items)) =
        settings::prepare::<Interface, _>(ctx.world, ctx.position, |state| {
            let mut items: Vec<_> = std::mem::take(&mut state.policy.upgrades)
                .into_iter()
                .map(|item| (None, item))
                .collect();
            items.extend(
                state
                    .disks
                    .iter_mut()
                    .enumerate()
                    .filter_map(|(slot, item)| item.take().map(|item| (Some(slot), item))),
            );
            (!items.is_empty()).then_some(items)
        })
    else {
        return;
    };
    if !ctx.world.compare_entity(ctx.position, &before, &bytes) {
        return;
    }
    for (slot, item) in items {
        if api
            .stacks
            .spawn(
                ctx.world,
                [
                    f64::from(ctx.position.x) + 0.5,
                    f64::from(ctx.position.y) + 0.5,
                    f64::from(ctx.position.z) + 0.5,
                ],
                [0.0, 0.05, 0.0],
                &item.raw,
            )
            .is_none()
        {
            let restored = settings::update::<Interface>(ctx.world, ctx.position, |state| {
                if let Some(slot) = slot {
                    if state.disks[slot].is_some() {
                        return false;
                    }
                    state.disks[slot] = Some(item.clone());
                    true
                } else {
                    state.policy.install_item(&item)
                }
            });
            if !restored {
                moddedmc_api::error("refinedstorage: Disk Interface item drop failed");
            }
        }
    }
}

#[cfg(test)]
mod completion_tests {
    use super::*;

    #[test]
    fn stack_work_admission_does_not_depend_on_contested_resource_order() -> Result<(), &'static str>
    {
        let iron = Stack::of("minecraft:iron_ingot").ok_or("iron")?;
        let gold = Stack::of("minecraft:gold_ingot").ok_or("gold")?;
        let dirt = Stack::of("minecraft:dirt").ok_or("dirt")?;
        let rows = [
            disk::Record {
                sample: iron.clone(),
                count: 35,
            },
            disk::Record {
                sample: dirt,
                count: 4,
            },
            disk::Record {
                sample: gold,
                count: 29,
            },
        ];
        let admitted = |item: &Stack| item.id != "minecraft:dirt";
        let paid = stack_work_rows(&rows, 64, 64, admitted).ok_or("whole rows")?;
        assert_eq!(paid.len(), 2);
        assert_eq!(paid.iter().map(|row| row.count).sum::<u64>(), 64);
        let reverse = [rows[2].clone(), rows[1].clone(), rows[0].clone()];
        let reversed = stack_work_rows(&reverse, 64, 64, admitted).ok_or("reverse")?;
        assert_eq!(reversed.len(), 2);
        assert_eq!(reversed.iter().map(|row| row.count).sum::<u64>(), 64);
        assert!(reversed[0].sample.same_item(&paid[1].sample));
        assert!(reversed[1].sample.same_item(&paid[0].sample));
        assert!(stack_work_rows(&rows, 63, 64, admitted).is_none());
        assert!(stack_work_rows(&rows, 64, 63, admitted).is_none());
        assert!(stack_work_rows(&rows, 64, 64, |_| true).is_none());
        assert!(stack_work_rows(&rows, 64, 64, |item| item.same_item(&iron)).is_none());
        let duplicate = [
            disk::Record {
                sample: iron.clone(),
                count: 1,
            },
            disk::Record {
                sample: iron,
                count: 1,
            },
        ];
        assert!(stack_work_rows(&duplicate, 64, 64, |_| true).is_none());
        Ok(())
    }

    #[test]
    fn native_stack_room_requires_one_exact_matching_partial_slot() -> Result<(), &'static str> {
        let marked = |mark: i32, count| {
            Stack::parse(
                &fastnbt::to_bytes(&Compound::from([
                    ("id".into(), Value::String("minecraft:diamond".into())),
                    ("count".into(), Value::Int(count)),
                    (
                        "components".into(),
                        Value::Compound(Compound::from([(
                            "minecraft:custom_data".into(),
                            Value::Compound(Compound::from([("mark".into(), Value::Int(mark))])),
                        )])),
                    ),
                ]))
                .ok()?,
            )
        };
        let sample = marked(7, 1).ok_or("sample")?;
        let matching = marked(7, 29).ok_or("matching slot")?;
        let other_mark = marked(8, 2).ok_or("other mark")?;
        let full = marked(7, 64).ok_or("full")?;
        let rows = [(0, other_mark), (1, matching.clone()), (2, full)];
        assert_eq!(
            unique_native_stack_room(&rows, &sample, 35).map(|row| row.0),
            Some(1)
        );
        assert!(unique_native_stack_room(&rows, &sample, 36).is_none());
        assert!(unique_native_stack_room(&rows, &sample, 0).is_none());
        assert!(unique_native_stack_room(&rows, &sample, 65).is_none());
        let competing = [(1, matching.clone()), (3, matching)];
        assert!(unique_native_stack_room(&competing, &sample, 1).is_none());
        let malformed = [(1, marked(7, 65).ok_or("malformed")?)];
        assert!(unique_native_stack_room(&malformed, &sample, 1).is_none());
        Ok(())
    }

    #[test]
    fn complete_owned_stack_extract_ejects_paid_disk_without_losing_full_tray()
    -> Result<(), &'static str> {
        let empty = marked_disk(41, 0).ok_or("empty")?;
        let paid = marked_disk(41, 64).ok_or("paid")?;
        let occupied = marked_disk(42, 1).ok_or("occupied")?;
        let mut state = Interface {
            extract: true,
            ..Interface::default()
        };
        state.disks[0] = Some(empty.clone());
        state.disks[INPUTS] = Some(occupied.clone());
        assert_eq!(
            state.prepare_work(|_, _, _| InputResult::TransferComplete(paid.clone(), 1)),
            Some(Some(1))
        );
        assert!(state.disks[0].is_none());
        assert!(
            state.disks[INPUTS]
                .as_ref()
                .is_some_and(|item| item.raw == occupied.raw)
        );
        assert!(
            state.disks[INPUTS + 1]
                .as_ref()
                .is_some_and(|item| item.raw == paid.raw)
        );
        state.disks[0] = Some(empty);
        for slot in &mut state.disks[INPUTS..] {
            *slot = Some(occupied.clone());
        }
        assert_eq!(
            state.prepare_work(|_, _, _| InputResult::TransferComplete(paid.clone(), 2)),
            Some(Some(2))
        );
        assert!(
            state.disks[0]
                .as_ref()
                .is_some_and(|item| item.raw == paid.raw)
        );
        assert!(
            state.disks[INPUTS..]
                .iter()
                .all(|slot| slot.as_ref().is_some_and(|item| item.raw == occupied.raw))
        );
        state.disks[SLOTS - 1] = None;
        assert_eq!(
            state.prepare_work(|_, _, _| InputResult::<u8>::Ready),
            Some(None)
        );
        assert!(state.disks[0].is_none());
        assert!(
            state.disks[SLOTS - 1]
                .as_ref()
                .is_some_and(|item| item.raw == paid.raw)
        );
        Ok(())
    }

    fn marked_disk(marker: i32, amount: u64) -> Option<Stack> {
        let bytes = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "refinedstorage:1k_storage_disk",
            "count": 1i32,
            "components": {"minecraft:custom_data": {"CompletionDisk": marker}}
        }))
        .ok()?;
        let original = Stack::parse(&bytes)?;
        let mut contents = disk::Disk::empty(disk::Tier::OneK);
        if amount != 0 {
            contents.items.push(disk::Record {
                sample: Stack::of("minecraft:diamond")?,
                count: amount,
            });
        }
        disk::replace_cartridge_contents(&original, &contents)
    }

    #[test]
    fn paid_item_insert_completes_into_first_free_output() -> Result<(), &'static str> {
        let full = marked_disk(1, 2).ok_or("full")?;
        let partial = marked_disk(1, 1).ok_or("partial")?;
        let empty = marked_disk(1, 0).ok_or("empty")?;
        let other = marked_disk(2, 0).ok_or("other")?;
        let mut state = Interface::default();
        state.disks[0] = Some(full);
        state.disks[3] = Some(other.clone());
        let paid = state.prepare_work(|_, _, _| InputResult::Transfer(partial.clone(), 7));
        assert_eq!(paid, Some(Some(7)));
        assert!(
            state.disks[0]
                .as_ref()
                .is_some_and(|stack| stack.raw == partial.raw)
        );
        assert!(state.disks[4].is_none());
        let paid = state.prepare_work(|_, _, _| InputResult::Transfer(empty.clone(), 8));
        assert_eq!(paid, Some(Some(8)));
        assert!(state.disks[0].is_none());
        assert!(
            state.disks[3]
                .as_ref()
                .is_some_and(|stack| stack.raw == other.raw)
        );
        assert!(
            state.disks[4]
                .as_ref()
                .is_some_and(|stack| stack.raw == empty.raw)
        );
        assert!(state.disks[5].is_none());
        Ok(())
    }

    #[test]
    fn paid_item_insert_with_full_tray_keeps_cartridge_until_space() -> Result<(), &'static str> {
        let full = marked_disk(1, 1).ok_or("full")?;
        let empty = marked_disk(1, 0).ok_or("empty")?;
        let mut state = Interface::default();
        state.disks[0] = Some(full);
        for (slot, disk) in state.disks.iter_mut().enumerate().skip(INPUTS) {
            *disk = Some(marked_disk(slot as i32, 0).ok_or("output")?);
        }
        let tray = state.disks[INPUTS..].to_vec();
        let paid = state.prepare_work(|_, _, _| InputResult::Transfer(empty.clone(), 9));
        assert_eq!(paid, Some(Some(9)));
        assert!(
            state.disks[0]
                .as_ref()
                .is_some_and(|stack| stack.raw == empty.raw)
        );
        assert!(
            state.disks[INPUTS..]
                .iter()
                .zip(&tray)
                .all(|(left, right)| {
                    left.as_ref()
                        .zip(right.as_ref())
                        .is_some_and(|(left, right)| left.raw == right.raw)
                })
        );
        state.disks[4] = None;
        assert_eq!(
            state.prepare_work(|_, _, _| InputResult::<u32>::Ready),
            Some(None)
        );
        assert!(state.disks[0].is_none());
        assert!(
            state.disks[4]
                .as_ref()
                .is_some_and(|stack| stack.raw == empty.raw)
        );
        Ok(())
    }
}
