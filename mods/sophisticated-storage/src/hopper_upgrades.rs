//! Hopper Upgrade transfer cadence and sided native-container transactions.

use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    containers::{self, Containers, MixedItemTransfer},
    content::{self, Content, World},
};
use moddedmc_block_components::stack_images::native_image_from_bytes as native_stack;

use crate::{
    API, automation,
    blocks::Storage,
    compression,
    double_chests::Container,
    filters,
    inventory::{Compound, Inventory, stack_limit},
    limited, release_settings as release, shulkers, stack_upgrades,
};

mod batch_push;
mod peer_storage;

const BASIC: &str = "sophisticatedstorage:hopper_upgrade";
const ADVANCED: &str = "sophisticatedstorage:advanced_hopper_upgrade";
pub(crate) const MAX_FILTER_SLOTS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hopper {
    advanced: bool,
    interval: u64,
    limit: u32,
    input_slots: usize,
    output_slots: usize,
}

#[derive(Clone, Copy)]
struct TransferConfig {
    basic: Hopper,
    advanced: Hopper,
}

impl Default for TransferConfig {
    fn default() -> Self {
        // The two display widths belong to the release's panel. Managed
        // inventories use a fixed nine-column layout in hopper_menu.
        let tier = |advanced, (input_slots, _, output_slots, _, interval, limit)| Hopper {
            advanced,
            interval,
            limit,
            input_slots,
            output_slots,
        };
        Self {
            basic: tier(false, release::HOPPER_UPGRADE),
            advanced: tier(true, release::ADVANCED_HOPPER_UPGRADE),
        }
    }
}

impl TransferConfig {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let object = json.as_object()?;
        let defaults = Self::default();
        let tier = |key: &str, default: Hopper| -> Option<Hopper> {
            let Some(value) = object.get(key) else {
                return Some(default);
            };
            let fields = value.as_object()?;
            let interval = match fields.get("transferSpeedTicks") {
                None => default.interval,
                Some(value) => value.as_u64()?,
            };
            let limit = match fields.get("maxTransferStackSize") {
                None => default.limit,
                Some(value) => u32::try_from(value.as_u64()?).ok()?,
            };
            let slots = |key, fallback| match fields.get(key) {
                None => Some(fallback),
                Some(value) => usize::try_from(value.as_u64()?)
                    .ok()
                    .filter(|count| (1..=MAX_FILTER_SLOTS).contains(count)),
            };
            ((1..=100).contains(&interval) && (1..=64).contains(&limit)).then_some(Hopper {
                advanced: default.advanced,
                interval,
                limit,
                input_slots: slots("inputFilterSlots", default.input_slots)?,
                output_slots: slots("outputFilterSlots", default.output_slots)?,
            })
        };
        Some(Self {
            basic: tier("hopperUpgrade", defaults.basic)?,
            advanced: tier("advancedHopperUpgrade", defaults.advanced)?,
        })
    }
}

static TRANSFER_CONFIG: OnceLock<TransferConfig> = OnceLock::new();

fn configure_transfer() {
    TRANSFER_CONFIG.get_or_init(|| {
        match std::fs::read(moddedmc_api::data_dir().join("hopper.json")) {
            Ok(bytes) => TransferConfig::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid hopper.json; using release transfer defaults");
                TransferConfig::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => TransferConfig::default(),
            Err(_) => {
                moddedmc_api::warn(
                    "Storage: cannot read hopper.json; using release transfer defaults",
                );
                TransferConfig::default()
            }
        }
    });
}

pub(crate) fn kind(id: &str) -> Option<Hopper> {
    let config = TRANSFER_CONFIG.get().copied().unwrap_or_default();
    match id {
        BASIC => Some(config.basic),
        ADVANCED => Some(config.advanced),
        _ => None,
    }
}

impl Hopper {
    pub(crate) fn is_advanced(self) -> bool {
        self.advanced
    }

    pub(crate) fn filter_slots(self, push: bool) -> usize {
        if push {
            self.output_slots
        } else {
            self.input_slots
        }
    }

    pub(crate) fn effective_filter_slots(self, push: bool, settings: &Compound) -> usize {
        filters::item_slots_bounded(self.filter_slots(push), settings, MAX_FILTER_SLOTS)
    }

    pub(crate) fn title(self) -> &'static str {
        if self.is_advanced() {
            "Advanced Hopper Upgrade"
        } else {
            "Hopper Upgrade"
        }
    }
}

pub(crate) const PULL_FACES: &str = "pull_directions";
pub(crate) const PUSH_FACES: &str = "push_directions";
pub(crate) const INPUT_FILTER: &str = "input_filter";
pub(crate) const OUTPUT_FILTER: &str = "output_filter";

fn directions_initialized(settings: &Compound) -> bool {
    settings.contains_key(PULL_FACES) || settings.contains_key(PUSH_FACES)
}

pub(crate) fn write_faces(settings: &mut Compound, key: &str, faces: Vec<u8>) {
    settings.insert(
        key.into(),
        Value::List(
            faces
                .into_iter()
                .map(|face| Value::Byte(face as i8))
                .collect(),
        ),
    );
}

/// The released wrapper fixes its absolute directions on its first tick.
fn initialize_faces(settings: &mut Compound, bottom: u8, top: u8) -> bool {
    if directions_initialized(settings) {
        return false;
    }
    write_faces(settings, PUSH_FACES, vec![bottom]);
    write_faces(settings, PULL_FACES, vec![top]);
    true
}

pub(crate) fn faces(settings: &Compound, key: &str, default: u8) -> Vec<u8> {
    if !directions_initialized(settings) {
        return vec![default];
    }
    let Some(Value::List(directions)) = settings.get(key) else {
        // A saved empty/absent direction set must not turn into a new default.
        return Vec::new();
    };
    let mut faces = Vec::new();
    for direction in directions.iter().take(6) {
        if let Value::Byte(face) = direction
            && let Ok(face) = u8::try_from(*face)
            && face < 6
            && !faces.contains(&face)
        {
            faces.push(face);
        }
    }
    faces
}

struct Capabilities {
    containers: Containers,
    transfer: MixedItemTransfer,
    adjacent: Option<containers::AdjacentItemTransfer>,
    adjacent_archive: Option<containers::AdjacentArchiveTransfer>,
}

static CAPABILITIES: std::sync::OnceLock<Capabilities> = std::sync::OnceLock::new();

#[derive(Clone, Copy)]
struct UpgradeTick {
    slot: usize,
    hopper: Hopper,
    next: u64,
}

struct Site {
    upgrades: Vec<UpgradeTick>,
}

type Sites = HashMap<usize, HashMap<Pos, Site>>;
static SITES: LazyLock<Mutex<Sites>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_SITES: AtomicBool = AtomicBool::new(false);

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    configure_transfer();
    content.require_external_nbt_events()?;
    let _ = CAPABILITIES.set(Capabilities {
        containers: containers::require()?,
        transfer: containers::require_mixed_item_transfer()?,
        adjacent: containers::require_adjacent_item_transfer().ok(),
        adjacent_archive: containers::require_adjacent_archive_transfer().ok(),
    });
    Ok(())
}

pub(crate) fn is_upgrade(stack: &Compound) -> bool {
    matches!(filters::item_id(stack), Some(BASIC | ADVANCED))
}

fn installed(stack: &Compound) -> Option<Hopper> {
    let hopper = kind(filters::item_id(stack)?)?;
    let enabled =
        !filters::settings(stack).is_some_and(|data| data.get("enabled") == Some(&Value::Byte(0)));
    enabled.then_some(hopper)
}

pub(crate) fn changed(world: World<'_>, position: Pos) {
    let container = Container::load(world, position);
    let data = container
        .as_ref()
        .and_then(|c| fastnbt::from_bytes::<Compound>(c.data()).ok());
    let slots = container.as_ref().zip(data.as_ref()).and_then(|(c, data)| {
        stack_upgrades::read_slots(data, crate::upgrade_slots::count(c.storage, data))
    });
    reconcile_loaded(world, position, container.as_ref(), slots.as_deref());
}

pub(crate) fn reconcile_loaded(
    world: World<'_>,
    position: Pos,
    container: Option<&Container>,
    slots: Option<&[Option<Compound>]>,
) {
    let Some(container) = container else {
        remove(world, position);
        return;
    };
    if container.position != position {
        remove(world, position);
    }
    if !container.ticks_hopper_upgrade() {
        remove(world, container.position);
        return;
    }
    let Some(slots) = slots else {
        return;
    };
    let Ok(mut all) = SITES.lock() else { return };
    let sites = all.entry(world.id()).or_default();
    let old = sites.remove(&container.position);
    let upgrades: Vec<_> = slots
        .iter()
        .enumerate()
        .filter_map(|(slot, stack)| {
            let hopper = installed(stack.as_ref()?)?;
            let next = old
                .as_ref()
                .and_then(|site| {
                    site.upgrades
                        .iter()
                        .find(|tick| tick.slot == slot && tick.hopper == hopper)
                })
                .map_or(0, |old| old.next);
            Some(UpgradeTick { slot, hopper, next })
        })
        .collect();
    if !upgrades.is_empty() {
        sites.insert(container.position, Site { upgrades });
        HAS_SITES.store(true, Ordering::Release);
    } else {
        HAS_SITES.store(
            all.values().any(|sites| !sites.is_empty()),
            Ordering::Release,
        );
    }
}

pub(crate) fn remove(world: World<'_>, position: Pos) {
    if !HAS_SITES.load(Ordering::Acquire) {
        return;
    }
    if let Ok(mut all) = SITES.lock() {
        if let Some(sites) = all.get_mut(&world.id()) {
            sites.remove(&position);
        }
        HAS_SITES.store(
            all.values().any(|sites| !sites.is_empty()),
            Ordering::Release,
        );
    }
}

pub(crate) fn tick_scheduled(world: World<'_>, now: u64) {
    if !HAS_SITES.load(Ordering::Acquire) {
        return;
    }
    let due = {
        let Ok(mut all) = SITES.lock() else { return };
        let Some(sites) = all.get_mut(&world.id()) else {
            return;
        };
        let mut due = Vec::new();
        for (&position, site) in sites.iter_mut() {
            for upgrade in &mut site.upgrades {
                if upgrade.next <= now {
                    upgrade.next = now.saturating_add(upgrade.hopper.interval);
                    due.push((position, *upgrade));
                }
            }
        }
        due
    };
    for (position, upgrade) in due {
        if !run(world, position, upgrade) {
            changed(world, position);
        }
    }
}

fn run(world: World<'_>, position: Pos, upgrade: UpgradeTick) -> bool {
    let Some(container) = Container::load(world, position) else {
        return false;
    };
    if !container.ticks_hopper_upgrade() {
        return false;
    }
    let Some(mut inventory) = container.inventory() else {
        return false;
    };
    let Some(mut upgrades) = stack_upgrades::read_slots(
        inventory.entity_data(),
        crate::upgrade_slots::count(container.storage, inventory.entity_data()),
    ) else {
        return false;
    };
    let Some(stack) = upgrades.get_mut(upgrade.slot).and_then(Option::as_mut) else {
        return false;
    };
    if installed(stack) != Some(upgrade.hopper) {
        return false;
    }
    let Some(direction) = limited::Direction::read(container.snapshot.state) else {
        return false;
    };
    let (bottom, top) = direction.bottom_top();
    let Some(settings) = filters::settings_mut(stack) else {
        return false;
    };
    let initialized = initialize_faces(settings, bottom, top);
    let settings = settings.clone();
    let wrapper = stack.clone();
    if initialized {
        // Pay no stock here. Persist the real installed wrapper against the
        // exact owning snapshot/archive before using the new directions.
        stack_upgrades::write_slots(inventory.entity_data_mut(), upgrades);
        if !container.commit(world, inventory) {
            return false;
        }
        crate::pages::schedule_refresh(world, container.position);
    }
    let positions = std::iter::once(position).chain(container.other.as_ref().map(|(pos, _)| *pos));
    for (push, sides, default_face, filter) in [
        (true, PUSH_FACES, bottom, OUTPUT_FILTER),
        (false, PULL_FACES, top, INPUT_FILTER),
    ] {
        let sides = faces(&settings, sides, default_face);
        let config = filters::compound(&settings, filter);
        for face in sides {
            if positions.clone().any(|position_on_side| {
                adjacent(position_on_side, face).is_some_and(|target| {
                    transfer(
                        world,
                        position,
                        target,
                        face ^ 1,
                        (upgrade, &wrapper),
                        push,
                        config,
                    )
                })
            }) {
                break;
            }
        }
    }
    true
}

fn adjacent(pos: Pos, face: u8) -> Option<Pos> {
    let [x, y, z] = *[
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(face))?;
    Some(Pos {
        x: pos.x.checked_add(x)?,
        y: pos.y.checked_add(y)?,
        z: pos.z.checked_add(z)?,
    })
}

// Keep potentially side-effecting endpoint resolution after source admission and
// the passive batch preflight. A handled peer or batch result (even false)
// is terminal; only an unhandled route may resolve the ordinary endpoint.
enum PreparedTransfer<S, T> {
    Finished(bool),
    Ready(S, u32, T),
}

fn prepare_transfer<S, T>(
    source: impl FnOnce() -> Option<S>,
    read_state: impl FnOnce() -> Option<u32>,
    peer: impl FnOnce(&S, u32) -> Option<bool>,
    batch: impl FnOnce(&S, u32) -> Option<bool>,
    endpoint: impl FnOnce(&S) -> Option<T>,
) -> PreparedTransfer<S, T> {
    let Some(source) = source() else {
        return PreparedTransfer::Finished(false);
    };
    let Some(state) = read_state() else {
        return PreparedTransfer::Finished(false);
    };
    if let Some(result) = peer(&source, state) {
        return PreparedTransfer::Finished(result);
    }
    if let Some(result) = batch(&source, state) {
        return PreparedTransfer::Finished(result);
    }
    match endpoint(&source) {
        Some(target) => PreparedTransfer::Ready(source, state, target),
        None => PreparedTransfer::Finished(false),
    }
}

fn transfer(
    world: World<'_>,
    storage: Pos,
    vanilla: Pos,
    face: u8,
    owner: (UpgradeTick, &Compound),
    push: bool,
    config: Option<&Compound>,
) -> bool {
    let hopper = owner.0.hopper;
    let Some(api) = CAPABILITIES.get() else {
        return false;
    };
    let ((container, inventory), state, target) = match prepare_transfer(
        || {
            let container = Container::load(world, storage)?;
            let inventory = container.inventory()?;
            if compression::has_mode(inventory.entity_data())
                && !compression::admits_view(&container, &inventory)
            {
                return None;
            }
            Some((container, inventory))
        },
        || {
            let mut state = [content::UNLOADED_STATE];
            if !world.read(&[vanilla], &mut state) || state[0] == content::UNLOADED_STATE {
                return None;
            }
            Some(state[0])
        },
        |(container, inventory), state| {
            // Same-owner registered Storage must never fall through to
            // a foreign handler or intersecting vehicle.
            crate::blocks::storage(state).map(|_| {
                peer_storage::transfer(
                    world,
                    container,
                    inventory,
                    (vanilla, state),
                    owner,
                    push,
                    config,
                )
            })
        },
        |(container, inventory), state| {
            if push
                && container.shared_bank_id().is_none()
                && !compression::has_mode(inventory.entity_data())
            {
                batch_push::try_push(
                    world,
                    container,
                    inventory,
                    (vanilla, face, state),
                    hopper,
                    config,
                )
            } else {
                None
            }
        },
        |(container, _)| {
            if let Some(block) = api.containers.at(world, vanilla, face) {
                // A full/empty block handler still wins over an intersecting vehicle.
                Some(Endpoint::Block(block))
            } else {
                if container.shared_bank_id().is_some() && api.adjacent_archive.is_none() {
                    return None;
                }
                api.adjacent
                    .and_then(|api| api.at(world, vanilla, face))
                    .map(Endpoint::Vehicle)
            }
        },
    ) {
        PreparedTransfer::Ready(source, state, target) => (source, [state], target),
        PreparedTransfer::Finished(result) => return result,
    };
    let Some(transfer) = (if push {
        plan_push(
            world,
            &target,
            container.storage,
            &inventory,
            hopper,
            config,
        )
    } else {
        plan_pull(
            world,
            &target,
            container.storage,
            &inventory,
            hopper,
            config,
        )
    }) else {
        return false;
    };
    automation::persist_inventory(
        world,
        &container,
        transfer.inventory,
        transfer.storage_slot,
        |inventory| {
            if let Some(bank) = container.shared_bank() {
                if !container.ticks_hopper_upgrade() {
                    return false;
                }
                let movement = crate::linked_storage::NativeMove {
                    position: vanilla,
                    face,
                    slot: transfer.native_slot,
                    state: state[0],
                    expected: &transfer.expected,
                    moved: &transfer.moved,
                    insert: push,
                };
                if transfer.voided {
                    return match &target {
                        Endpoint::Block(_) => bank.commit_native_debit(world, &container, movement),
                        Endpoint::Vehicle(vehicle) => {
                            bank.commit_adjacent_debit(&container, vehicle, movement)
                        }
                    };
                }
                return match &target {
                    Endpoint::Block(_) => {
                        container.commit_shared_native(world, inventory, movement)
                    }
                    Endpoint::Vehicle(vehicle) => api.adjacent_archive.is_some_and(|api| {
                        bank.commit_adjacent_inventory(
                            world, &container, inventory, api, vehicle, movement,
                        ) == Some(true)
                    }),
                };
            }
            container.commit_with(inventory, |participants| match &target {
                Endpoint::Block(block) if transfer.voided => {
                    containers::require_guarded_item_debit().is_ok_and(|debit| {
                        debit.compare(
                            block,
                            transfer.native_slot,
                            state[0],
                            &transfer.expected,
                            &transfer.moved,
                            false,
                            participants,
                        )
                    })
                }
                Endpoint::Block(block) => api.transfer.compare(
                    block,
                    transfer.native_slot,
                    state[0],
                    &transfer.expected,
                    &transfer.moved,
                    push,
                    participants,
                ),
                Endpoint::Vehicle(vehicle) => {
                    !transfer.voided
                        && vehicle.compare(
                            transfer.native_slot,
                            &transfer.expected,
                            &transfer.moved,
                            push,
                            participants,
                        )
                }
            })
        },
    ) == Some(true)
}

enum Endpoint<'a> {
    Block(containers::Container<'a>),
    Vehicle(containers::AdjacentInventory<'a>),
}

impl Endpoint<'_> {
    fn slots(&self) -> Option<u32> {
        match self {
            Self::Block(block) => block.slots(),
            Self::Vehicle(vehicle) => Some(vehicle.slots()),
        }
    }

    fn stack(&self, slot: u32) -> Option<Vec<u8>> {
        match self {
            Self::Block(block) => block.stack(slot),
            Self::Vehicle(vehicle) => vehicle.stack(slot).map(<[u8]>::to_vec),
        }
    }

    fn accepts(&self, slot: u32, bytes: &[u8], offered: u32) -> Option<u32> {
        match self {
            Self::Block(block) => {
                let remainder = block.insert(slot, bytes, true)?;
                let left = if remainder.is_empty() {
                    0
                } else {
                    API.get()?.stacks.info(&remainder)?.count
                };
                offered.checked_sub(left)
            }
            Self::Vehicle(vehicle) => Some(vehicle.accepts(slot, bytes)),
        }
    }

    fn offered(&self, slot: u32, expected: &[u8], limit: u32) -> Option<Vec<u8>> {
        match self {
            Self::Block(block) => block.extract(slot, limit, true),
            Self::Vehicle(_) => {
                let count = API.get()?.stacks.info(expected)?.count.min(limit);
                limited::remainder(expected, count as i32)
            }
        }
    }
}

struct Transfer {
    native_slot: u32,
    storage_slot: usize,
    expected: Vec<u8>,
    moved: Vec<u8>,
    inventory: Inventory,
    voided: bool,
}

fn push_matches(
    target: &Endpoint<'_>,
    slots: u32,
    inventory: &Inventory,
    hopper: Hopper,
    config: Option<&Compound>,
    template: &[u8],
) -> Option<bool> {
    let Some(config) = config else {
        return Some(true);
    };
    let stack = crate::inventory::decode_stack(template)?;
    let id = filters::item_id(&stack)?;
    let policy = filters::FilterKind::Contents.resolve(config);
    Some(if policy.list == filters::ListMode::Storage {
        (0..slots).any(|slot| {
            target
                .stack(slot)
                .and_then(|item| crate::inventory::decode_stack(&item))
                .is_some_and(|sample| filters::matches_sample(config, &stack, id, &sample))
        })
    } else {
        policy.matches_filter(
            hopper.effective_filter_slots(true, config),
            config,
            inventory,
            &stack,
            id,
        )
    })
}

/// Native vehicle quotes and payment both require the exact stack encoding;
/// digital inventory and recipe projections omit an empty component patch.
fn plan_push(
    world: World<'_>,
    target: &Endpoint<'_>,
    storage: &Storage,
    inventory: &Inventory,
    hopper: Hopper,
    config: Option<&Compound>,
) -> Option<Transfer> {
    let slots = target.slots()?;
    let base = stack_upgrades::base_limit(storage, inventory.entity_data());
    let projected = if compression::has_mode(inventory.entity_data()) {
        Some(compression::projection(
            world,
            inventory,
            base,
            0..inventory.capacity(),
            false,
        )?)
    } else {
        None
    };
    for source in 0..inventory.capacity() {
        let (count, template) = match &projected {
            Some(stacks) => {
                let Some(template) = stacks[source].as_ref() else {
                    continue;
                };
                (API.get()?.stacks.info(template)?.count, template.clone())
            }
            None => {
                let Some(batch) = inventory.preview(source) else {
                    continue;
                };
                batch
            }
        };
        if !push_matches(target, slots, inventory, hopper, config, &template)? {
            continue;
        }
        let offered = count.min(hopper.limit);
        let bytes = native_stack(&limited::remainder(&template, offered as i32)?)?;
        for slot in 0..slots {
            let Some(accepted) = target.accepts(slot, &bytes, offered) else {
                continue;
            };
            if (1..=offered).contains(&accepted) {
                let mut shadow = inventory.clone();
                let moved = if projected.is_some() && compression::protected(inventory, source) {
                    let accepted = limited::remainder(&bytes, accepted as i32)?;
                    let Some(paid) = compression::quote_transfer_take(
                        world,
                        &mut shadow,
                        base,
                        source,
                        &accepted,
                    ) else {
                        continue;
                    };
                    paid
                } else {
                    let expected = shadow.take(source, accepted, None)?;
                    shadow.take(source, accepted, Some(&expected))?
                };
                let moved = native_stack(&moved)?;
                return Some(Transfer {
                    native_slot: slot,
                    storage_slot: source,
                    expected: target.stack(slot).unwrap_or_default(),
                    moved,
                    inventory: shadow,
                    voided: false,
                });
            }
        }
    }
    None
}

fn plan_pull(
    world: World<'_>,
    source: &Endpoint<'_>,
    storage: &Storage,
    inventory: &Inventory,
    hopper: Hopper,
    config: Option<&Compound>,
) -> Option<Transfer> {
    let stack_api = API.get()?.stacks;
    let base = stack_upgrades::base_limit(storage, inventory.entity_data());
    let compressed = compression::has_mode(inventory.entity_data());
    for slot in 0..source.slots()? {
        let Some(expected) = source.stack(slot) else {
            continue;
        };
        let Some(offered) = source.offered(slot, &expected, hopper.limit) else {
            continue;
        };
        let Some(info) = stack_api.info(&offered) else {
            continue;
        };
        if !shulkers::accepts(storage, &offered) {
            continue;
        }
        if let Some(config) = config {
            let stack = crate::inventory::decode_stack(&offered)?;
            let id = filters::item_id(&stack)?;
            if !filters::FilterKind::Contents
                .resolve(config)
                .matches_filter(
                    hopper.effective_filter_slots(false, config),
                    config,
                    inventory,
                    &stack,
                    id,
                )
            {
                continue;
            }
        }
        let limit = info.count.min(hopper.limit);
        if compressed && crate::voiding::installed(inventory) {
            let mut shadow = inventory.clone();
            let bounded = limited::remainder(&offered, limit as i32)?;
            let Some(quote) =
                compression::offer_processed(world, storage, &mut shadow, &bounded, |_| true)
            else {
                continue;
            };
            let remaining = if quote.remainder.is_empty() {
                0
            } else {
                stack_api.info(&quote.remainder)?.count
            };
            let moved = limit.checked_sub(remaining)?;
            if moved == 0 {
                continue;
            }
            return Some(Transfer {
                native_slot: slot,
                storage_slot: quote.stored.unwrap_or(0),
                expected,
                moved: limited::remainder(&offered, moved as i32)?,
                inventory: shadow,
                voided: quote.stored.is_none(),
            });
        }
        if compressed {
            let mut shadow = inventory.clone();
            let bounded = limited::remainder(&offered, limit as i32)?;
            if let Some((storage_slot, paid)) =
                compression::quote_transfer_offer(world, &mut shadow, base, &bounded)
            {
                // Compare against the original native image, not a synthesized
                // denomination stack (which omits the native empty patch).
                let count = stack_api.info(&paid)?.count;
                return Some(Transfer {
                    native_slot: slot,
                    storage_slot,
                    expected,
                    moved: limited::remainder(&offered, count as i32)?,
                    inventory: shadow,
                    voided: false,
                });
            }
        }
        let max = stack_limit(base, &offered, info.max_count);
        for count in (1..=limit).rev() {
            let moved = limited::remainder(&offered, count as i32)?;
            let mut shadow = inventory.clone();
            let insertion = if compressed {
                compression::insert_ordinary(&mut shadow, &moved, max)
                    .map(crate::voiding::Insertion::Stored)
            } else {
                crate::voiding::insert(&mut shadow, storage, &moved, max)
            };
            if let Some(insertion) = insertion {
                return Some(Transfer {
                    native_slot: slot,
                    storage_slot: insertion.slot(),
                    expected,
                    moved,
                    inventory: shadow,
                    voided: matches!(insertion, crate::voiding::Insertion::Voided),
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod direction_tests {
    use super::*;

    #[test]
    fn transfer_preparation_stops_before_endpoint_on_refused_or_handled_routes() {
        use std::cell::RefCell;

        for (source, state, peer, batch, endpoint, expected, order) in [
            (false, true, None, None, true, Err(false), &["source"][..]),
            (
                true,
                false,
                None,
                None,
                true,
                Err(false),
                &["source", "state"],
            ),
            (
                true,
                true,
                Some(true),
                None,
                true,
                Err(true),
                &["source", "state", "peer"],
            ),
            (
                true,
                true,
                Some(false),
                None,
                true,
                Err(false),
                &["source", "state", "peer"],
            ),
            (
                true,
                true,
                None,
                Some(true),
                true,
                Err(true),
                &["source", "state", "peer", "batch"],
            ),
            (
                true,
                true,
                None,
                Some(false),
                true,
                Err(false),
                &["source", "state", "peer", "batch"],
            ),
            (
                true,
                true,
                None,
                None,
                false,
                Err(false),
                &["source", "state", "peer", "batch", "endpoint"],
            ),
            (
                true,
                true,
                None,
                None,
                true,
                Ok(("source", 7, "endpoint")),
                &["source", "state", "peer", "batch", "endpoint"],
            ),
        ] {
            let calls = RefCell::new(Vec::new());
            let prepared = prepare_transfer(
                || {
                    calls.borrow_mut().push("source");
                    source.then_some("source")
                },
                || {
                    calls.borrow_mut().push("state");
                    state.then_some(7)
                },
                |source, state| {
                    assert_eq!((*source, state), ("source", 7));
                    calls.borrow_mut().push("peer");
                    peer
                },
                |source, state| {
                    assert_eq!((*source, state), ("source", 7));
                    calls.borrow_mut().push("batch");
                    batch
                },
                |source| {
                    assert_eq!(*source, "source");
                    calls.borrow_mut().push("endpoint");
                    endpoint.then_some("endpoint")
                },
            );
            let result = match prepared {
                PreparedTransfer::Finished(result) => Err(result),
                PreparedTransfer::Ready(source, state, endpoint) => Ok((source, state, endpoint)),
            };
            assert_eq!(result, expected);
            assert_eq!(calls.into_inner().as_slice(), order);
        }
    }

    #[test]
    fn first_physical_orientation_persists_and_partial_saved_sets_do_not_default() {
        let mut settings = Compound::new();
        settings.insert("enabled".into(), Value::Byte(1));
        assert_eq!(faces(&settings, PULL_FACES, 1), [1]);
        assert!(initialize_faces(&mut settings, 0, 1));
        assert!(!initialize_faces(&mut settings, 2, 3));
        assert_eq!(faces(&settings, PULL_FACES, 3), [1]);
        assert_eq!(faces(&settings, PUSH_FACES, 2), [0]);
        assert_eq!(settings.get("enabled"), Some(&Value::Byte(1)));

        let mut saved = Compound::new();
        saved.insert(
            PUSH_FACES.into(),
            Value::List(vec![Value::Byte(5), Value::Byte(5), Value::Byte(-1)]),
        );
        let before = saved.clone();
        assert!(!initialize_faces(&mut saved, 0, 1));
        assert_eq!(saved, before);
        assert_eq!(faces(&saved, PUSH_FACES, 0), [5]);
        assert!(faces(&saved, PULL_FACES, 1).is_empty());
    }
}
