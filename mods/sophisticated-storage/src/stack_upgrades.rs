use std::{collections::HashSet, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::{EntitySnapshot, World},
    interaction::{BlockUseResult, UseBlock},
    items::{self, Item},
    multi_entity_cas,
    player_transactions::SlotEdit,
};

use crate::{
    API, View,
    blocks::Storage,
    double_chests::Container,
    filters,
    inventory::{Compound, Inventory, decode_stack, normalize, stack_limit},
    limited::Direction,
};

const INSTALLED: &str = "UpgradeItems";
const OMEGA_ITEM: &str = "sophisticatedstorage:stack_upgrade_omega_tier";
const STACK_PREFIX: &str = "sophisticatedstorage:stack_upgrade_";

/// Absent configuration preserves the release's vanilla bundle and shulker
/// exclusions. A configured list replaces those defaults, as in Core.
#[derive(Default)]
struct StackConfig {
    excluded: Option<HashSet<String>>,
}

impl StackConfig {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let Some(entries) = json.as_object()?.get("nonStackableItems") else {
            return Some(Self::default());
        };
        let entries = entries.as_array()?;
        if entries.is_empty() {
            return None;
        }
        let mut excluded = HashSet::new();
        for entry in entries {
            let id = entry.as_str()?;
            let (namespace, path) = id.split_once(':')?;
            let valid = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b);
            if namespace.is_empty()
                || path.is_empty()
                || !namespace.bytes().all(valid)
                || !path.bytes().all(|b| valid(b) || b == b'/')
            {
                return None;
            }
            excluded.insert(id.to_owned());
        }
        Some(Self {
            excluded: Some(excluded),
        })
    }

    fn excludes(&self, id: &str) -> bool {
        self.excluded
            .as_ref()
            .map_or_else(|| default_excluded(id), |excluded| excluded.contains(id))
    }
}

fn default_excluded(id: &str) -> bool {
    matches!(id, "minecraft:bundle" | "minecraft:shulker_box")
        || id
            .strip_prefix("minecraft:")
            .and_then(|path| path.strip_suffix("_shulker_box"))
            .is_some_and(|color| crate::shulkers::COLORS.contains(&color))
}

static CONFIG: OnceLock<StackConfig> = OnceLock::new();

pub(crate) fn configure() {
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("stack.json")) {
            Ok(bytes) => StackConfig::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid stack.json; using release defaults");
                StackConfig::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => StackConfig::default(),
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read stack.json; using release defaults");
                StackConfig::default()
            }
        },
    );
}

pub(crate) fn excluded(id: &str) -> bool {
    CONFIG
        .get()
        .map_or_else(|| default_excluded(id), |config| config.excludes(id))
}

type Upgrade = (&'static str, &'static str, &'static str, f64);
const STACK_TIERS: &[Upgrade] = &[
    (
        "tier_1",
        "Stack Upgrade Tier 1",
        "minecraft:item/stick",
        2.0,
    ),
    (
        "tier_1_plus",
        "Stack Upgrade Tier 1+",
        "minecraft:item/copper_ingot",
        3.0,
    ),
    (
        "tier_2",
        "Stack Upgrade Tier 2",
        "minecraft:item/iron_ingot",
        4.0,
    ),
    (
        "tier_3",
        "Stack Upgrade Tier 3",
        "minecraft:item/gold_ingot",
        8.0,
    ),
    (
        "tier_4",
        "Stack Upgrade Tier 4",
        "minecraft:item/diamond",
        16.0,
    ),
    (
        "tier_5",
        "Stack Upgrade Tier 5",
        "minecraft:item/netherite_ingot",
        32.0,
    ),
];
const DOWNGRADES: &[Upgrade] = &[
    (
        "stack_downgrade_tier_1",
        "Stack Downgrade Tier 1",
        "minecraft:item/flint",
        0.125,
    ),
    (
        "stack_downgrade_tier_2",
        "Stack Downgrade Tier 2",
        "minecraft:item/flint",
        0.0625,
    ),
    (
        "stack_downgrade_tier_3",
        "Stack Downgrade Tier 3",
        "minecraft:item/flint",
        0.03125,
    ),
];

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let base = fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(16),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        reg,
        &Item {
            id: "sophisticatedstorage:upgrade_base",
            display_name: "Upgrade Base",
            carrier: "minecraft:paper",
            model: "minecraft:item/paper",
        },
        &base,
    )?;
    items.add_item(
        reg,
        &Item {
            id: OMEGA_ITEM,
            display_name: "Stack Upgrade Omega Tier",
            carrier: "minecraft:paper",
            model: "minecraft:item/nether_star",
        },
    )?;
    for &(id, display_name, model, _) in DOWNGRADES {
        items.add_item(
            reg,
            &Item {
                id: &format!("sophisticatedstorage:{id}"),
                display_name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
    }
    for (index, &(tier, display_name, model, _)) in STACK_TIERS.iter().enumerate() {
        items.add_item(
            reg,
            &Item {
                id: &format!("{STACK_PREFIX}{tier}"),
                display_name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
        for &(target, target_name, target_model, _) in &STACK_TIERS[index + 1..] {
            items.add_item(
                reg,
                &Item {
                    id: &format!("{STACK_PREFIX}{tier}_to_{target}_conversion"),
                    display_name: &format!(
                        "{display_name} to {} Conversion",
                        target_name.trim_start_matches("Stack Upgrade ")
                    ),
                    carrier: "minecraft:paper",
                    model: target_model,
                },
            )?;
        }
    }
    Ok(())
}

fn item_id(stack: &Compound) -> Option<&str> {
    match stack.get("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

pub(crate) fn factor(stack: &Compound) -> Option<f64> {
    let id = item_id(stack)?;
    if id == OMEGA_ITEM {
        return Some(f64::from(i32::MAX));
    }
    let (tiers, path) = id.strip_prefix(STACK_PREFIX).map_or_else(
        || Some((DOWNGRADES, id.strip_prefix("sophisticatedstorage:")?)),
        |path| Some((STACK_TIERS, path)),
    )?;
    tiers
        .iter()
        .find_map(|&(name, _, _, factor)| (path == name).then_some(factor))
}

pub(crate) fn convert(context: &[u8], slot: u8, old: &[u8], token: &[u8]) -> Option<Vec<u8>> {
    if !View::decode(context)?
        .upgrade_range()
        .contains(&usize::from(slot))
    {
        return None;
    }
    let old = decode_stack(old)?;
    let token = decode_stack(token)?;
    let (source, target) = item_id(&token)?
        .strip_prefix(STACK_PREFIX)?
        .strip_suffix("_conversion")?
        .split_once("_to_")?;
    if item_id(&old)?.strip_prefix(STACK_PREFIX)? != source {
        return None;
    }
    let index = STACK_TIERS.iter().position(|&(id, ..)| id == source)?;
    if !STACK_TIERS[index + 1..]
        .iter()
        .any(|&(id, ..)| id == target)
    {
        return None;
    }
    fastnbt::to_bytes(&Compound::from([
        (
            "id".into(),
            Value::String(format!("{STACK_PREFIX}{target}")),
        ),
        ("count".into(), Value::Int(1)),
    ]))
    .ok()
}

pub(crate) fn installed(data: &Compound) -> &[Value] {
    match data.get(INSTALLED) {
        Some(Value::List(upgrades)) => upgrades,
        _ => &[],
    }
}

/// A moved shelf must be an actual list of singleton upgrade stacks. Unlike a
/// display reader, enrollment must not treat an unrecognized shelf as empty.
pub(crate) fn movable_slots(data: &Compound, size: usize) -> Option<Vec<Option<Compound>>> {
    if !matches!(data.get(INSTALLED), None | Some(Value::List(_))) {
        return None;
    }
    let slots = read_slots(data, size)?;
    slots
        .iter()
        .flatten()
        .all(|stack| matches!(stack.get("count"), Some(Value::Int(1))))
        .then_some(slots)
}

/// Move only the real paid upgrades; keep the physical shell's tier/slot count.
pub(crate) fn clear_installed(data: &mut Compound) {
    data.remove(INSTALLED);
}

pub(crate) fn read_slots(data: &Compound, size: usize) -> Option<Vec<Option<Compound>>> {
    let mut result = vec![None; size];
    for (index, value) in installed(data).iter().enumerate() {
        let Value::Compound(mut stack) = value.clone() else {
            return None;
        };
        let slot = match stack.remove("Slot") {
            Some(Value::Byte(slot)) => usize::from(slot.cast_unsigned()),
            None => index,
            _ => return None,
        };
        normalize(&mut stack);
        if result.get_mut(slot)?.replace(stack).is_some() {
            return None;
        }
    }
    Some(result)
}

pub(crate) fn write_slots(data: &mut Compound, slots: Vec<Option<Compound>>) {
    let stacks = slots
        .into_iter()
        .enumerate()
        .filter_map(|(slot, stack)| {
            let mut stack = stack?;
            stack.insert("Slot".into(), Value::Byte(slot as i8));
            Some(Value::Compound(stack))
        })
        .collect();
    data.insert(INSTALLED.into(), Value::List(stacks));
}

fn capacity(storage: &Storage, factors: impl Iterator<Item = f64>) -> u32 {
    let combined = factors.fold(
        f64::from(crate::limited_config::multiplier(storage)),
        |base, factor| base * factor,
    );
    (combined * 64.0).clamp(1.0, f64::from(i32::MAX)) as u32
}

pub(crate) fn proposed_limit(storage: &Storage, slots: &[Option<Compound>]) -> u32 {
    capacity(storage, slots.iter().flatten().filter_map(factor))
}

pub(crate) fn base_limit(storage: &Storage, data: &Compound) -> u32 {
    let factors = installed(data).iter().filter_map(|upgrade| match upgrade {
        Value::Compound(stack) => factor(stack),
        _ => None,
    });
    capacity(storage, factors)
}

pub(crate) fn fits(inventory: &Inventory, base_limit: u32) -> bool {
    let Some(api) = API.get() else { return false };
    inventory.batches().all(|(count, stack)| {
        api.stacks
            .info(&stack)
            .is_some_and(|info| count <= stack_limit(base_limit, &stack, info.max_count))
    })
}

pub(crate) fn supports_ordinary(stack: &Compound) -> bool {
    factor(stack).is_some()
        || item_id(stack).is_some_and(|id| {
            filters::slot_count(id).is_some()
                || crate::hopper_upgrades::kind(id).is_some()
                || crate::cooking::kind(id).is_some()
                || crate::jukebox::Tier::of(id).is_some()
                || crate::workstation::Kind::of(id).is_some()
                || crate::alchemy::slots(id).is_some()
        })
}

fn supported_menu(stack: &Compound) -> bool {
    supports_ordinary(stack) || crate::compression::is_upgrade(stack)
}

pub(crate) fn accepts(view: View, bytes: &[u8]) -> bool {
    decode_stack(bytes).as_ref().is_some_and(|stack| {
        if view.compression {
            crate::compression::accepts_beside_partition(stack)
                || crate::compression::accepts_placed_auxiliary(view, stack)
                || crate::compression::accepts(view, stack)
        } else {
            supports_ordinary(stack) || crate::compression::accepts(view, stack)
        }
    })
}

pub(crate) fn has_installed(data: &Compound) -> bool {
    !installed(data).is_empty()
}

pub(crate) fn move_installed(from: &mut Compound, to: &mut Compound) {
    if let Some(upgrades) = from.remove(INSTALLED) {
        to.insert(INSTALLED.into(), upgrades);
    }
}

pub(crate) fn menu_stacks(data: &Compound, output: &mut [Option<Vec<u8>>]) -> Option<()> {
    let upgrades = read_slots(data, output.len())?;
    for (slot, stack) in output.iter_mut().zip(upgrades) {
        *slot = match stack {
            Some(stack) => Some(fastnbt::to_bytes(&stack).ok()?),
            None => None,
        };
    }
    Some(())
}

pub(crate) fn decode_slots<'a>(
    slots: impl Iterator<Item = Option<&'a [u8]>>,
) -> Option<Vec<Option<Compound>>> {
    slots
        .map(|stack| match stack {
            Some(bytes) => decode_stack(bytes).map(Some),
            None => Some(None),
        })
        .collect()
}

pub(crate) fn checked_slots<'a>(
    storage_type: &str,
    installed: &[Option<Compound>],
    before: impl Iterator<Item = Option<&'a [u8]>>,
    after: impl Iterator<Item = Option<&'a [u8]>>,
    accepts: fn(&Compound) -> bool,
) -> Option<Vec<Option<Compound>>> {
    let before = decode_slots(before)?;
    if before != installed {
        return None;
    }
    let after = decode_slots(after)?;
    if after == before {
        return Some(after);
    }
    if after.len() != before.len()
        || after
            .iter()
            .flatten()
            .any(|stack| stack.get("count") != Some(&Value::Int(1)) || !accepts(stack))
        || !crate::upgrade_limits::allows_transition(storage_type, &before, &after)
    {
        return None;
    }
    Some(after)
}

pub(crate) fn change_menu<'a>(
    world: World<'_>,
    container: &Container,
    inventory: &mut Inventory,
    before: impl Iterator<Item = Option<&'a [u8]>>,
    after: impl Iterator<Item = Option<&'a [u8]>>,
) -> Option<()> {
    let storage = container.storage;
    let data = inventory.entity_data();
    let installed = read_slots(data, crate::upgrade_slots::count(storage, data))?;
    let after = checked_slots(
        crate::upgrade_limits::Kind::of(storage).name(),
        &installed,
        before,
        after,
        supported_menu,
    )?;
    if after == installed {
        return Some(());
    }
    if after.iter().flatten().any(crate::compression::is_upgrade) {
        crate::compression::install_menu(world, container, inventory, &installed, &after)?;
    } else if !fits(inventory, proposed_limit(storage, &after)) {
        return None;
    }
    crate::upgrade_slots::remember(storage, inventory.entity_data_mut());
    write_slots(inventory.entity_data_mut(), after);
    Some(())
}

pub(crate) fn apply(
    event: &UseBlock<'_>,
    storage: &Storage,
    snapshot: &EntitySnapshot,
) -> Option<BlockUseResult> {
    if !event.with_item || event.face != Direction::read(event.state)?.front {
        return None;
    }
    let hand = event.stack.read()?;
    let mut stack: Compound = fastnbt::from_bytes(&hand).ok()?;
    if !supports_ordinary(&stack) {
        return None;
    }
    let container = Container::from_snapshot(event.world, event.position, snapshot.clone())?;
    let held_factor = factor(&stack);
    let count = match stack.get("count") {
        Some(Value::Int(count)) if *count > 0 => *count,
        _ => return None,
    };
    stack.insert("count".into(), Value::Int(1));
    let success = || {
        let mut inventory = container.inventory()?;
        let compressed = crate::compression::has_mode(inventory.entity_data());
        if compressed
            && (held_factor.is_none() || !crate::compression::admits_view(&container, &inventory))
        {
            return None;
        }
        let old_limit = base_limit(container.storage, inventory.entity_data());
        let mut upgrades = read_slots(
            inventory.entity_data(),
            crate::upgrade_slots::count(storage, inventory.entity_data()),
        )?;
        let available = upgrades.iter().filter(|slot| slot.is_none()).count();
        let available = available.min(crate::upgrade_limits::remaining(
            crate::upgrade_limits::Kind::of(storage).name(),
            &stack,
            &upgrades,
        ));
        let max_add = if event.sneaking {
            available.min(count as usize)
        } else {
            available.min(1)
        };
        let mut applied = 0;
        for slot in 0..upgrades.len() {
            if applied == max_add {
                break;
            }
            if upgrades[slot].is_some() {
                continue;
            }
            upgrades[slot] = Some(stack.clone());
            if held_factor.is_some_and(|factor| factor < 1.0)
                && !fits(&inventory, proposed_limit(storage, &upgrades))
            {
                upgrades[slot] = None;
                break;
            }
            applied += 1;
        }
        if applied == 0 {
            return Some(false);
        }
        if compressed {
            if !crate::compression::feeding_pair_allowed(upgrades.iter().flatten())
                || !crate::compression::alchemy_pair_allowed(upgrades.iter().flatten())
            {
                return Some(false);
            }
            let limit = proposed_limit(container.storage, &upgrades);
            crate::compression::resize(event.world, &mut inventory, old_limit, limit)?;
        }
        let consume = applied as i32;
        crate::upgrade_slots::remember(storage, inventory.entity_data_mut());
        write_slots(inventory.entity_data_mut(), upgrades);
        let remainder = crate::limited::remainder(&hand, count - consume)?;
        if container.other.is_none() {
            return Some(event.compare_hand_block(
                &hand,
                &remainder,
                snapshot,
                &inventory.encode()?,
            ));
        }
        let player = event.player?;
        let slot = if event.main_hand {
            player.player_selected_slot()?
        } else {
            40
        };
        let transaction = multi_entity_cas::require_player().ok()?;
        Some(container.commit_with(inventory, |participants| {
            transaction.compare_player(
                event.world,
                player,
                &[SlotEdit {
                    slot,
                    expected: &hand,
                    replacement: &remainder,
                }],
                participants,
                None,
            )
        }))
    };
    Some(if success() == Some(true) {
        crate::hopper_upgrades::changed(event.world, container.position);
        crate::magnets::changed(event.world, container.position);
        crate::feeding::changed(event.world, container.position);
        crate::alchemy::changed(event.world, container.position);
        crate::cooking::changed(event.world, container.position);
        container.update_comparators(event.world);
        crate::pages::schedule_refresh(event.world, container.position);
        if storage.is_limited() {
            crate::limited_visual::changed(event.world, event.position);
        }
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) fn drop_installed(
    world: World<'_>,
    origin: [f64; 3],
    storage: &Storage,
    inventory: &Inventory,
) {
    let Some(api) = API.get() else { return };
    let Some(upgrades) = read_slots(
        inventory.entity_data(),
        crate::upgrade_slots::count(storage, inventory.entity_data()),
    ) else {
        return;
    };
    // An unknown wrapper cannot execute, but a validated later layout still owns
    // the real items in UpgradeItems. Drop these exact stacks, never its virtual quotes.
    let paid_compression = crate::compression::active_inventory(storage, inventory)
        || crate::compression::floor::access(storage, inventory.entity_data())
            == crate::compression::floor::Access::ReadOnly;
    for stack in upgrades.iter().flatten() {
        if (supports_ordinary(stack)
            || (paid_compression && crate::compression::is_upgrade(stack))
            || (crate::infinity::is_upgrade(stack)
                && matches!(stack.get("count"), Some(Value::Int(1)))))
            && let Ok(bytes) = fastnbt::to_bytes(stack)
            && api
                .stacks
                .spawn(world, origin, [0.0, 0.15, 0.0], &bytes)
                .is_none()
        {
            moddedmc_api::error("sophisticated-storage: failed to drop an installed upgrade");
        }
    }
}
