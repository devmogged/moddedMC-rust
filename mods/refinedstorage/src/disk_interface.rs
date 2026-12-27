//! Six disk slots, persistent settings and exact cartridge ownership.
//! Digital and admitted native transfers commit both owners through durable CAS.
use crate::{
    Runtime, decorated, disk,
    fluid_storage::{self, Resource},
    indicator,
    item_exchange::{Change, ExternalSlots, ordinary_credit},
    network::{self, Network, Role},
    player_storage,
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy::{self, Access, Redstone, Target},
    transfer::{self, Endpoint, External, FILTER_SLOTS, Port, Provider, Upgrade},
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    containers::{self, ItemSnapshotCell, SnapshotCapacity},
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
    FencedReady(T),
    Blocked,
    Pending,
    Transfer(Stack, T),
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
                    self.disks[input] = Some(replacement);
                    return Some(Some(edit));
                }
                ready @ (InputResult::Ready | InputResult::FencedReady(_)) => {
                    let output = (INPUTS..SLOTS).find(|&i| self.disks[i].is_none())?;
                    self.disks[output] = self.disks[input].take();
                    return Some(match ready {
                        InputResult::FencedReady(edit) => Some(edit),
                        _ => None,
                    });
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
    RegisteredRoute(RegisteredRouteEdit),
}

struct RouteCell {
    site: Pos,
    before: EntitySnapshot,
    replacement: Vec<u8>,
}

struct RegisteredRouteEdit {
    provider: Pos,
    cells: Vec<RouteCell>,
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
/// A deliberately direct ordinary wooden Barrel, with a single exact saved
/// provider image. The existing vanilla Barrel and fluid paths are unchanged.
fn registered_barrel_snapshot(
    api: Runtime,
    world: World<'_>,
    endpoint: Endpoint,
) -> Option<EntitySnapshot> {
    let before = world.entity_snapshot(endpoint.pos)?;
    (api.content.describe_state(before.state)?.split('[').next()?
        == "sophisticatedstorage:barrel")
        .then_some(before)
}

fn direct_registered_guards(
    (api, world): (Runtime, World<'_>),
    (site, net): (Pos, &Network),
    endpoint: Endpoint,
    before: &EntitySnapshot,
    targets: &[Target],
    state: &Interface,
) -> Option<(External, Vec<(Pos, EntitySnapshot)>)> {
    if !state.policy.upgrades.is_empty()
        || state.policy.fuzzy
        || state.policy.fluid_filters.iter().any(Option::is_some)
        || !net.drives.is_empty()
        || !net.bridges.is_empty()
        || !net.transmitters.is_empty()
        || net.storage_blocks.len() > 1
        || net.storage_blocks.len() != targets.len()
    {
        return None;
    }
    let adjacent = |a, b| (0..6).any(|face| network::neighbor(a, face) == Some(b));
    let [(station, face)] = net.external.as_slice() else {
        return None;
    };
    if transfer::endpoint(*station, *face)? != endpoint
        || net.nodes.get(&site)?.role != Role::DiskInterface
        || net.nodes.values().filter(|node| node.role == Role::DiskInterface).count() != 1
        || net.nodes.iter().any(|(&at, node)| {
            !matches!(
                node.role,
                Role::Controller | Role::Grid | Role::DiskInterface | Role::External | Role::Storage
            ) || (at != net.controller && !adjacent(net.controller, at))
        })
    {
        return None;
    }
    let controller = world.entity_snapshot(net.controller)?;
    if crate::blocks::node(api.content, controller.state)?.role != Role::Controller {
        return None;
    }
    let station_before = world.entity_snapshot(*station)?;
    let node = crate::blocks::node(api.content, station_before.state)?;
    let policy = External::decode(&fastnbt::from_bytes(&station_before.nbt).ok()?)?;
    if node.role != Role::External
        || node.face != *face
        || policy.redstone != Redstone::Ignore
        || policy.fuzzy
    {
        return None;
    }
    let mut guards = vec![
        (net.controller, controller),
        (*station, station_before),
        (endpoint.pos, before.clone()),
    ];
    for target in targets {
        let saved = world.entity_snapshot(target.site)?;
        if !target.matches(&saved)
            || target.is_interface()
            || target.policy.redstone != Redstone::Ignore
            || target.policy.void_excess
            || (state.extract && target.policy.access == Access::Insert)
            || api.content.describe_state(saved.state)?.split('[').next()?
                != "refinedstorage:1k_storage_block"
        {
            return None;
        }
        guards.push((target.site, saved));
    }
    if guards.iter().enumerate().any(|(i, (at, _))|
        *at == site || guards[..i].iter().any(|(prior, _)| prior == at)
    ) {
        return None;
    }
    Some((policy, guards))
}

fn registered_route_edit<'w>(
    provider: Pos,
    guards: &[(Pos, EntitySnapshot)],
    changed: Option<TargetEdit<'w>>,
) -> Option<TargetEdit<'w>> {
    let mut cells = guards.iter().map(|(site, before)| RouteCell {
        site: *site,
        before: before.clone(),
        replacement: before.nbt.clone(),
    }).collect::<Vec<_>>();
    if let Some(change) = changed {
        let TargetEdit::SavedCell(site, before, replacement) = change else {
            return None;
        };
        let cell = cells.iter_mut().find(|cell| cell.site == site)?;
        if cell.before.state != before.state
            || cell.before.incarnation != before.incarnation
            || cell.before.nbt != before.nbt
            || !crate::item_exchange::changed_image(&before.nbt, &replacement)
        {
            return None;
        }
        cell.replacement = replacement;
    }
    Some(TargetEdit::RegisteredRoute(RegisteredRouteEdit { provider, cells }))
}

/// The registered owner supplies the actual complete sided row view and a
/// pure one-item postimage. Unknown is never evidence of empty or full room.
fn classify_registered_barrel<'w>(
    world: World<'w>,
    (endpoint, policy, before): (Endpoint, &External, &EntitySnapshot),
    stack: &Stack,
    disk: &disk::Disk,
    state: &Interface,
) -> Option<InputResult<TargetEdit<'w>>> {
    let plans = containers::require_snapshot_item_plans().ok()?;
    let capacity = containers::require_snapshot_item_capacity().ok()?;
    let cell = ItemSnapshotCell {
        world,
        position: endpoint.pos,
        face: endpoint.face,
        before,
    };
    let rows = plans.view(cell)?;
    if !(1..=256).contains(&rows.slots) {
        return None;
    }
    if state.extract {
        let mut visible = false;
        for (slot, raw) in rows.occupied {
            let item = Stack::parse(&raw)?;
            if !state.policy.allows(&item) {
                continue;
            }
            visible = true;
            if !policy.can_extract {
                continue;
            }
            let mut next = disk.clone();
            if next.insert(&item, 1) != 1 {
                continue;
            }
            let one = crate::mixed_export::native_stack(&item, 1)?;
            if capacity.capacity(cell, &one) == SnapshotCapacity::Unknown {
                return None;
            }
            let quote = plans.extract(cell, slot, 1)?;
            let paid = Stack::parse(&quote.stack)?;
            if paid.count != 1 || !paid.same_item(&item)
                || ordinary_credit(&quote.entity, &before.nbt, &paid) != Some(Some(1))
            {
                return None;
            }
            return Some(InputResult::Transfer(
                disk::replace_cartridge_contents(stack, &next)?,
                TargetEdit::SavedCell(endpoint.pos, before.clone(), quote.entity),
            ));
        }
        return Some(if visible { InputResult::Blocked } else { InputResult::Ready });
    }
    for entry in &disk.items {
        let item = &entry.sample;
        if !state.policy.allows(item) || !policy.permits_item(item, true) {
            continue;
        }
        let raw = crate::mixed_export::native_stack(item, 1)?;
        match capacity.capacity(cell, &raw) {
            SnapshotCapacity::Full => continue,
            SnapshotCapacity::Unknown => return None,
            SnapshotCapacity::AcceptsOne => {}
        }
        let replacement = plans.insert(cell, &raw)?;
        if ordinary_credit(&before.nbt, &replacement, item) != Some(Some(1)) {
            return None;
        }
        let mut next = disk.clone();
        if next.withdraw(item, 1) != 1 {
            return None;
        }
        return Some(InputResult::Transfer(
            disk::replace_cartridge_contents(stack, &next)?,
            TargetEdit::SavedCell(endpoint.pos, before.clone(), replacement),
        ));
    }
    Some(InputResult::Blocked)
}

/// Preserve the existing signed provider order. Even when a known full
/// higher provider permits lower stock to pay, every direct preimage is
/// fenced in the same existing journal, including a ready cartridge ejection.
fn classify_registered_route<'w>(
    (api, world): (Runtime, World<'w>),
    (site, net): (Pos, &Network),
    (stack, disk): (&Stack, &disk::Disk),
    (endpoint, before): (Endpoint, EntitySnapshot),
    targets: &[Target],
    state: &Interface,
) -> Option<InputResult<TargetEdit<'w>>> {
    let (policy, guards) =
        direct_registered_guards((api, world), (site, net), endpoint, &before, targets, state)?;
    let external = [(endpoint, policy)];
    let mut blocked = false;
    for provider in transfer::providers(&external, targets, !state.extract) {
        let result = match provider {
            Provider::Physical(at, policy) => classify_registered_barrel(
                world, (at, policy, &before), stack, disk, state,
            )?,
            Provider::Digital(target) => classify(
                world, stack, disk, state, std::slice::from_ref(target), false,
            )?,
        };
        match result {
            InputResult::Transfer(replacement, edit) => return Some(InputResult::Transfer(
                replacement,
                registered_route_edit(endpoint.pos, &guards, Some(edit))?,
            )),
            InputResult::Pending | InputResult::FencedReady(_) => return None,
            InputResult::Blocked => blocked = true,
            InputResult::Ready => {}
        }
    }
    Some(if blocked || !state.extract {
        InputResult::Blocked
    } else {
        InputResult::FencedReady(registered_route_edit(endpoint.pos, &guards, None)?)
    })
}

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
            result @ (InputResult::Transfer(..) | InputResult::Pending | InputResult::FencedReady(_)) => return Some(result),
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

pub fn work(api: Runtime, world: World<'_>, site: Pos, net: &Network) {
    let Some((before, replacement, edit)) =
        settings::prepare::<Interface, _>(world, site, |state| {
            if !state.policy.enabled(world.has_neighbor_signal(site)) {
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
                if let Some((endpoint, policy)) = sole_external {
                    if !disk.tier.fluid()
                        && let Some(before) = registered_barrel_snapshot(api, world, endpoint)
                    {
                        if cartridge_ready(disk, state) {
                            return InputResult::Ready;
                        }
                        return classify_registered_route(
                            (api, world), (site, net), (stack, disk), (endpoint, before),
                            &targets, state,
                        ).unwrap_or(InputResult::Pending);
                    }
                    if targets.is_empty() {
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
    let owner = Participant {
        position: site,
        expected: &before,
        replacement: &replacement,
    };
    match edit {
        Some(TargetEdit::NativeSlot(change)) => {
            change.commit(api, world, owner);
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
        Some(TargetEdit::RegisteredRoute(route)) => {
            let mut participants = vec![owner];
            participants.extend(route.cells.iter().map(|cell| Participant {
                position: cell.site,
                expected: &cell.before,
                replacement: &cell.replacement,
            }));
            if api.multi_entity_cas.compare(world, &participants)
                && route.cells.iter().any(|cell| {
                    cell.site == route.provider && cell.before.nbt != cell.replacement
                })
            {
                world.update_comparator_output(route.provider);
            }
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
mod registered_route_tests {
    use super::*;

    fn snapshot(state: u32, incarnation: u64, count: i32) -> Result<EntitySnapshot, &'static str> {
        Ok(EntitySnapshot {
            state,
            incarnation,
            nbt: fastnbt::to_bytes(&fastnbt::nbt!({"id":"fixture:cell","Count":count}))
                .map_err(|_| "snapshot bytes")?,
        })
    }

    #[test]
    fn registered_route_keeps_exact_guards_for_payment_and_ejection() -> Result<(), &'static str> {
        let at = |x| Pos { x, y: 0, z: 0 };
        let guards = vec![(at(0), snapshot(1, 1, 3)?), (at(1), snapshot(2, 2, 5)?)];
        let TargetEdit::RegisteredRoute(ready) =
            registered_route_edit(at(0), &guards, None).ok_or("ready")?
        else {
            return Err("ready route");
        };
        assert_eq!(ready.cells.len(), 2);
        assert!(ready.cells.iter().all(|cell| cell.before.nbt == cell.replacement));

        let after = snapshot(1, 1, 2)?.nbt;
        let TargetEdit::RegisteredRoute(paid) = registered_route_edit(
            at(0), &guards, Some(TargetEdit::SavedCell(at(0), guards[0].1.clone(), after.clone())),
        ).ok_or("paid")?
        else {
            return Err("paid route");
        };
        assert_eq!(paid.cells[0].replacement, after);
        assert_eq!(paid.cells[1].replacement, guards[1].1.nbt);
        assert!(registered_route_edit(
            at(0), &guards,
            Some(TargetEdit::SavedCell(at(0), snapshot(1, 9, 3)?, snapshot(1, 9, 2)?.nbt)),
        ).is_none());
        assert!(registered_route_edit(
            at(0), &guards,
            Some(TargetEdit::SavedCell(at(0), guards[0].1.clone(), guards[0].1.nbt.clone())),
        ).is_none());
        Ok(())
    }
}
