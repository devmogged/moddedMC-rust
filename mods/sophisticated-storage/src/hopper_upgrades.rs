//! Hopper Upgrade transfer cadence and sided native-container transactions.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    containers::{self, Containers, MixedItemTransfer},
    content::{self, Content, ContentEvent, World},
};

use crate::{
    API, automation,
    blocks::Storage,
    double_chests::Container,
    filters,
    inventory::{Compound, Inventory, stack_limit},
    limited, shulkers, stack_upgrades,
};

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
        Self {
            basic: Hopper {
                advanced: false,
                interval: 8,
                limit: 1,
                input_slots: 2,
                output_slots: 2,
            },
            advanced: Hopper {
                advanced: true,
                interval: 2,
                limit: 4,
                input_slots: 4,
                output_slots: 4,
            },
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

pub(crate) fn faces(settings: &Compound, key: &str, default: u8) -> Vec<u8> {
    match settings.get(key) {
        Some(Value::List(directions)) => directions
            .iter()
            .take(6)
            .filter_map(|direction| {
                let Value::Byte(face) = direction else {
                    return None;
                };
                u8::try_from(*face).ok().filter(|face| *face < 6)
            })
            .collect(),
        _ => vec![default],
    }
}

struct Capabilities {
    containers: Containers,
    transfer: MixedItemTransfer,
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

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    configure_transfer();
    content.require_external_nbt_events()?;
    let _ = CAPABILITIES.set(Capabilities {
        containers: containers::require()?,
        transfer: containers::require_mixed_item_transfer()?,
    });
    Ok(())
}

fn installed(stack: &Compound) -> Option<Hopper> {
    let hopper = kind(filters::item_id(stack)?)?;
    let enabled =
        !filters::settings(stack).is_some_and(|data| data.get("enabled") == Some(&Value::Byte(0)));
    enabled.then_some(hopper)
}

pub(crate) fn changed(world: World<'_>, position: Pos) {
    let Some(container) = Container::load(world, position) else {
        remove(world, position);
        return;
    };
    if container.position != position {
        remove(world, position);
    }
    let Some(inventory) = container.inventory() else {
        return;
    };
    let Some(slots) = stack_upgrades::read_slots(
        inventory.entity_data(),
        crate::upgrade_slots::count(container.storage, inventory.entity_data()),
    ) else {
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
    }
}

fn remove(world: World<'_>, position: Pos) {
    if let Ok(mut all) = SITES.lock()
        && let Some(sites) = all.get_mut(&world.id())
    {
        sites.remove(&position);
    }
}

pub(crate) fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    for event in events {
        if crate::blocks::storage(event.state).is_none()
            && crate::blocks::storage(event.previous).is_none()
        {
            continue;
        }
        match event.reason {
            content::UNLOADED => remove(world, event.position),
            content::LOADED
            | content::STATE_CHANGED
            | content::MOVED_STATE_CHANGED
            | content::EXTERNAL_NBT_CHANGED => changed(world, event.position),
            _ => {}
        }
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
    let Some(inventory) = container.inventory() else {
        return false;
    };
    let Some(stack) = stack_upgrades::read_slots(
        inventory.entity_data(),
        crate::upgrade_slots::count(container.storage, inventory.entity_data()),
    )
    .and_then(|slots| slots.into_iter().nth(upgrade.slot).flatten()) else {
        return false;
    };
    if installed(&stack) != Some(upgrade.hopper) {
        return false;
    }
    let Some(direction) = limited::Direction::read(container.snapshot.state) else {
        return false;
    };
    let (bottom, top) = direction.bottom_top();
    let default = Compound::new();
    let settings = filters::settings(&stack).unwrap_or(&default);
    let positions = std::iter::once(position).chain(container.other.as_ref().map(|(pos, _)| *pos));
    for (push, sides, default_face, filter) in [
        (true, PUSH_FACES, bottom, OUTPUT_FILTER),
        (false, PULL_FACES, top, INPUT_FILTER),
    ] {
        let sides = if upgrade.hopper.is_advanced() {
            faces(settings, sides, default_face)
        } else {
            vec![default_face]
        };
        let config = filters::compound(settings, filter);
        for face in sides {
            if positions.clone().any(|position_on_side| {
                adjacent(position_on_side, face).is_some_and(|target| {
                    transfer(
                        world,
                        position,
                        target,
                        face ^ 1,
                        upgrade.hopper,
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

fn transfer(
    world: World<'_>,
    storage: Pos,
    vanilla: Pos,
    face: u8,
    hopper: Hopper,
    push: bool,
    config: Option<&Compound>,
) -> bool {
    let Some(api) = CAPABILITIES.get() else {
        return false;
    };
    let Some(container) = Container::load(world, storage) else {
        return false;
    };
    let Some(inventory) = container.inventory() else {
        return false;
    };
    let Some(target) = api.containers.at(world, vanilla, face) else {
        return false;
    };
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[vanilla], &mut state) || state[0] == content::UNLOADED_STATE {
        return false;
    }
    let Some(transfer) = (if push {
        plan_push(&target, &inventory, hopper, config)
    } else {
        plan_pull(&target, container.storage, &inventory, hopper, config)
    }) else {
        return false;
    };
    automation::persist_inventory(
        world,
        &container,
        transfer.inventory,
        transfer.storage_slot,
        |inventory| {
            container.commit_with(inventory, |participants| {
                api.transfer.compare(
                    &target,
                    transfer.native_slot,
                    state[0],
                    &transfer.expected,
                    &transfer.moved,
                    push,
                    participants,
                )
            })
        },
    ) == Some(true)
}

struct Transfer {
    native_slot: u32,
    storage_slot: usize,
    expected: Vec<u8>,
    moved: Vec<u8>,
    inventory: Inventory,
}

fn plan_push(
    target: &containers::Container<'_>,
    inventory: &Inventory,
    hopper: Hopper,
    config: Option<&Compound>,
) -> Option<Transfer> {
    let stack_api = API.get()?.stacks;
    let slots = target.slots()?;
    for source in inventory.occupied() {
        let (count, template) = inventory.preview(source as usize)?;
        if let Some(config) = config {
            let stack = crate::inventory::decode_stack(&template)?;
            let id = filters::item_id(&stack)?;
            let allowed = if filters::flag(config, "filter_by_storage") {
                (0..slots).any(|slot| {
                    target
                        .stack(slot)
                        .and_then(|item| crate::inventory::decode_stack(&item))
                        .is_some_and(|sample| filters::matches_sample(config, &stack, id, &sample))
                })
            } else {
                filters::matches_filter(
                    hopper.effective_filter_slots(true, config),
                    config,
                    inventory,
                    &stack,
                    id,
                )
            };
            if !allowed {
                continue;
            }
        }
        let offered = count.min(hopper.limit);
        let bytes = limited::remainder(&template, offered as i32)?;
        for slot in 0..slots {
            let Some(remainder) = target.insert(slot, &bytes, true) else {
                continue;
            };
            let left = if remainder.is_empty() {
                0
            } else {
                stack_api.info(&remainder)?.count
            };
            let accepted = offered.checked_sub(left)?;
            if accepted != 0 {
                let mut shadow = inventory.clone();
                let expected = shadow.take(source as usize, accepted, None)?;
                let moved = shadow.take(source as usize, accepted, Some(&expected))?;
                let mut native: Compound = fastnbt::from_bytes(&moved).ok()?;
                // Digital storage omits empty patches. Native transactions compare serialized stacks exactly.
                native
                    .entry("components".into())
                    .or_insert_with(|| Value::Compound(Compound::new()));
                let moved = fastnbt::to_bytes(&native).ok()?;
                return Some(Transfer {
                    native_slot: slot,
                    storage_slot: source as usize,
                    expected: target.stack(slot).unwrap_or_default(),
                    moved,
                    inventory: shadow,
                });
            }
        }
    }
    None
}

fn plan_pull(
    source: &containers::Container<'_>,
    storage: &Storage,
    inventory: &Inventory,
    hopper: Hopper,
    config: Option<&Compound>,
) -> Option<Transfer> {
    let stack_api = API.get()?.stacks;
    let base = stack_upgrades::base_limit(storage, inventory.entity_data());
    for slot in 0..source.slots()? {
        let Some(expected) = source.stack(slot) else {
            continue;
        };
        let Some(offered) = source.extract(slot, hopper.limit, true) else {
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
            if !filters::matches_filter(
                hopper.effective_filter_slots(false, config),
                config,
                inventory,
                &stack,
                id,
            ) {
                continue;
            }
        }
        let max = stack_limit(base, &offered, info.max_count);
        for count in (1..=info.count.min(hopper.limit)).rev() {
            let moved = limited::remainder(&offered, count as i32)?;
            let mut shadow = inventory.clone();
            if let Some(insertion) = crate::voiding::insert(&mut shadow, storage, &moved, max) {
                return Some(Transfer {
                    native_slot: slot,
                    storage_slot: insertion.slot(),
                    expected,
                    moved,
                    inventory: shadow,
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod transfer_config_tests {
    use super::*;

    #[test]
    fn tier_identity_does_not_follow_configured_transfer_quantity() {
        let config = TransferConfig::parse(br#"{"hopperUpgrade":{"transferSpeedTicks":80,"maxTransferStackSize":7},"advancedHopperUpgrade":{"transferSpeedTicks":100,"maxTransferStackSize":1}}"#).unwrap();
        assert_eq!((config.basic.interval, config.basic.limit), (80, 7));
        assert_eq!((config.advanced.interval, config.advanced.limit), (100, 1));
        assert!(!config.basic.is_advanced());
        assert!(config.advanced.is_advanced());
        assert_eq!(config.basic.filter_slots(false), 2);
        assert_eq!(config.advanced.filter_slots(true), 4);
    }

    #[test]
    fn missing_tiers_and_fields_use_independent_release_defaults() {
        let config =
            TransferConfig::parse(br#"{"advancedHopperUpgrade":{"maxTransferStackSize":64}}"#)
                .unwrap();
        assert_eq!((config.basic.interval, config.basic.limit), (8, 1));
        assert_eq!((config.advanced.interval, config.advanced.limit), (2, 64));
        for (key, bad) in [
            ("transferSpeedTicks", "0"),
            ("transferSpeedTicks", "101"),
            ("maxTransferStackSize", "0"),
            ("maxTransferStackSize", "65"),
            ("maxTransferStackSize", "1.5"),
            ("inputFilterSlots", "0"),
            ("outputFilterSlots", "9"),
        ] {
            let bytes = format!(r#"{{"hopperUpgrade":{{"{key}":{bad}}}}}"#);
            assert!(TransferConfig::parse(bytes.as_bytes()).is_none());
        }
    }

    #[test]
    fn input_output_counts_are_independent_and_keep_saved_samples() {
        let config = TransferConfig::parse(br#"{"hopperUpgrade":{"inputFilterSlots":8,"outputFilterSlots":1},"advancedHopperUpgrade":{"inputFilterSlots":1,"outputFilterSlots":7}}"#).unwrap();
        assert_eq!(config.basic.filter_slots(false), 8);
        assert_eq!(config.basic.filter_slots(true), 1);
        assert_eq!(config.advanced.filter_slots(false), 1);
        assert_eq!(config.advanced.filter_slots(true), 7);
        let sample = Compound::from([("id".into(), Value::String("minecraft:diamond".into()))]);
        let saved = Compound::from([(
            "filter_items".into(),
            Value::Compound(Compound::from([
                ("6".into(), Value::Compound(sample.clone())),
                ("19".into(), Value::Compound(sample)),
            ])),
        )]);
        assert_eq!(config.advanced.effective_filter_slots(false, &saved), 7);
        assert_eq!(config.basic.effective_filter_slots(true, &saved), 7);
    }
}
