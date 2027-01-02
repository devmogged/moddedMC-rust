pub(crate) mod automatic;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{LazyLock, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::ENTITY_SNEAKING,
    content::{Block, BlockMaterial, Content, EntitySnapshot, State, World, WorldExtension},
    entities::{self, EntitiesExtension},
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas,
    player_transactions::SlotEdit,
    stacks::ItemStacks,
};

use crate::{
    API, automation, connectors,
    double_chests::Container,
    filters::{self, Transfer},
    inventory::{Compound, stack_limit},
    links, shulkers,
};

pub(crate) const ID: &str = "sophisticatedstorage:controller";
const DOUBLE_CLICK_TICKS: i64 = 10;
const OFF_HAND_SLOT: u32 = 40;
const DIRECTIONS: [(i32, i32, i32); 6] = [
    (0, -1, 0),
    (0, 1, 0),
    (0, 0, -1),
    (0, 0, 1),
    (-1, 0, 0),
    (1, 0, 0),
];

type Deposits = HashMap<(usize, Pos, u64), i64>;
static LAST_DEPOSIT: LazyLock<Mutex<Deposits>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    content.require_sneak_use()?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    multi_entity_cas::require_player().map(|_| ())
}

pub(crate) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    const MODEL: &str = "sophisticatedstorage:block/controller";
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Storage Controller",
            entity: ID,
            item_model: MODEL,
            states: &[State {
                properties: "opaque=true",
                physical: "minecraft:lodestone",
                model: MODEL,
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            }],
        },
        None,
    )?;
    content.allow_sneak_use(reg, ID)?;
    content.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:lodestone",
            hardness: Some(3.0),
            map_color: None,
        },
    )
}

pub(crate) fn is_controller(state: u32) -> bool {
    API.get().and_then(|api| {
        api.content
            .state("sophisticatedstorage:controller[opaque=true]")
    }) == Some(state)
}

pub(crate) fn relative(center: Pos, direction: usize) -> Pos {
    let (dx, dy, dz) = DIRECTIONS[direction];
    Pos {
        x: center.x + dx,
        y: center.y + dy,
        z: center.z + dz,
    }
}

pub(crate) fn in_range(origin: Pos, pos: Pos) -> bool {
    let range = crate::general_config::get().controller_range;
    pos.x.abs_diff(origin.x) <= range
        && pos.y.abs_diff(origin.y) <= range
        && pos.z.abs_diff(origin.z) <= range
}

fn neighbors(center: Pos) -> impl Iterator<Item = (Pos, bool)> {
    (0..DIRECTIONS.len()).map(move |direction| (relative(center, direction), true))
}

pub(crate) fn network(world: World<'_>, origin: Pos, saved: &[u8]) -> Vec<Pos> {
    walk_network(world, origin, saved, |_, _| {})
}

fn walk_network(
    world: World<'_>,
    origin: Pos,
    saved: &[u8],
    mut visit: impl FnMut(Pos, &EntitySnapshot),
) -> Vec<Pos> {
    let mut seen = HashSet::from([origin]);
    let mut queue = neighbors(origin).collect::<VecDeque<_>>();
    queue.extend(links::seeds(world, origin, saved));
    let mut stores = Vec::new();
    while let Some((pos, walk)) = queue.pop_front() {
        if !in_range(origin, pos) || !seen.insert(pos) {
            continue;
        }
        let Some(snapshot) = world.entity_snapshot(pos) else {
            continue;
        };
        if !automatic::admits(world, &snapshot.nbt, origin) {
            continue;
        }
        if connectors::is_connector(snapshot.state) {
            visit(pos, &snapshot);
            if walk {
                queue.extend(neighbors(pos));
            }
            continue;
        }
        if crate::storage_io::is_port(snapshot.state) {
            visit(pos, &snapshot);
            continue;
        }
        if crate::tanks::is_state(snapshot.state) {
            if !crate::packing::is_packed_bytes(&snapshot.nbt) {
                let bound = links::controller_of(&snapshot.nbt);
                if bound.is_none_or(|root| root == origin) {
                    visit(pos, &snapshot);
                    stores.push(pos);
                    if walk && bound.is_none() {
                        queue.extend(neighbors(pos));
                    }
                }
            }
            continue;
        }
        let Some(container) = Container::from_snapshot(world, pos, snapshot) else {
            continue;
        };
        let current_link = links::controller_of(&container.snapshot.nbt);
        if current_link.is_some_and(|root| root != origin)
            || !automatic::admits(world, &container.snapshot.nbt, origin)
            || container
                .other
                .as_ref()
                .is_some_and(|(_, cell)| !automatic::admits(world, &cell.nbt, origin))
        {
            continue;
        }
        visit(container.position, &container.snapshot);
        if let Some((position, snapshot)) = &container.other {
            visit(*position, snapshot);
        }
        let other = if pos != container.position {
            Some(container.position)
        } else {
            container.other.as_ref().map(|(other, _)| *other)
        };
        let traverse = walk && current_link.is_none();
        if traverse {
            queue.extend(neighbors(pos));
        }
        if let Some(other) = other
            && seen.insert(other)
            && traverse
        {
            queue.extend(neighbors(other));
        }
        stores.push(container.position);
    }
    stores
}

pub(crate) fn use_block(event: &UseBlock<'_>) -> BlockUseResult {
    let result = || {
        if !is_controller(event.state) {
            return None;
        }
        let player = event.player?;
        let snapshot = event.world.entity_snapshot(event.position)?;
        // The native opt-in admits occupied crouch clicks to this callback.
        // Only the material brush owns those clicks; other items keep vanilla
        // fall-through, with no controller debounce or deposit side effects.
        if player.flags() & ENTITY_SNEAKING != 0 {
            let active = player.player_selected_slot()?;
            let occupied = event.with_item
                || player.player_inventory_stack(active).is_some()
                || player.player_inventory_stack(OFF_HAND_SLOT).is_some();
            if occupied {
                return crate::barrel_material_brush::apply(event, &snapshot, true)
                    .or(Some(BlockUseResult::Pass));
            }
        }
        if let Some(result) = crate::tiers::controller(event, &snapshot) {
            return Some(result);
        }
        if let Some(result) = crate::paintbrush::apply_network(event, &snapshot) {
            return Some(result);
        }
        let time = event.world.game_time()?;
        let double = {
            let mut last = LAST_DEPOSIT.lock().ok()?;
            // The recent-use window belongs to the controller, as in the release.
            last.retain(|(world, _, _), tick| *world != event.world.id() || recent(time, *tick));
            last.insert(
                (event.world.id(), event.position, snapshot.incarnation),
                time,
            )
            .is_some()
        };
        let hand = if event.main_hand {
            player.player_selected_slot()?
        } else {
            OFF_HAND_SLOT
        };
        let network = network(event.world, event.position, &snapshot.nbt);
        if double {
            for slot in 0..36 {
                deposit(event.world, player, slot, event.position, &network, false);
            }
        } else if event.with_item {
            deposit(
                event.world,
                player,
                hand,
                event.position,
                &network,
                event.main_hand,
            );
        }
        Some(BlockUseResult::Success)
    };
    result().unwrap_or(BlockUseResult::Pass)
}

fn recent(now: i64, previous: i64) -> bool {
    (0..DOUBLE_CLICK_TICKS).contains(&now.saturating_sub(previous))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Route {
    ExactStock,
    ExactMemory,
    ItemStock,
    ItemMemory,
    IntrinsicFilter,
    InputFilter,
    Any,
}

impl Route {
    // Keep the established arrival order for all existing priorities.
    pub(crate) fn sort_key(self, origin: Pos, pos: Pos) -> (Self, Option<FilteredDistance>) {
        (
            self,
            (self == Self::InputFilter).then(|| filtered_distance(origin, pos)),
        )
    }
}

pub(crate) type FilteredDistance = (u128, i32, i32, i32);

/// The release's empty-filter members use squared distance, then Y, Z and X.
fn filtered_distance(origin: Pos, pos: Pos) -> FilteredDistance {
    let squared = [
        pos.x.abs_diff(origin.x),
        pos.y.abs_diff(origin.y),
        pos.z.abs_diff(origin.z),
    ]
    .into_iter()
    .map(|difference| u128::from(difference).pow(2))
    .sum();
    (squared, pos.y, pos.z, pos.x)
}

pub(crate) fn has_empty_slot(inventory: &crate::inventory::Inventory) -> bool {
    (0..inventory.capacity()).any(|index| inventory.empty_slot(index))
}

pub(crate) fn rank(
    inventory: &crate::inventory::Inventory,
    raw: &[u8],
    offered: &Compound,
    item: &str,
) -> Route {
    if inventory.has_stack(raw) {
        return Route::ExactStock;
    }
    let (exact, item_only) = crate::memory::scan_matches(inventory, offered);
    if exact {
        Route::ExactMemory
    } else if inventory.has_item(item) {
        Route::ItemStock
    } else if item_only {
        Route::ItemMemory
    } else {
        Route::Any
    }
}

fn deposit(
    world: World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    slot: u32,
    origin: Pos,
    network: &[Pos],
    single_main_hand: bool,
) -> Option<()> {
    let mut stack = player.player_inventory_stack(slot)?;
    let offered: Compound = fastnbt::from_bytes(&stack).ok()?;
    let Value::String(item) = offered.get("id")? else {
        return None;
    };
    let stacks = API.get()?.stacks;
    let tx = multi_entity_cas::require_player().ok()?;
    type Loaded = (Container, crate::inventory::Inventory);
    let mut pending: Vec<(Pos, Loaded)> = Vec::new();
    for route in [
        Route::ExactStock,
        Route::ExactMemory,
        Route::ItemStock,
        Route::ItemMemory,
        Route::IntrinsicFilter,
        Route::InputFilter,
    ] {
        // Core orders otherwise-empty filtered members by actual distance from
        // the Controller, not by the order its neighbor walk discovered them.
        if route == Route::InputFilter {
            pending.sort_by_key(|(pos, _)| filtered_distance(origin, *pos));
        }
        let earlier = std::mem::take(&mut pending)
            .into_iter()
            .map(|(pos, loaded)| (pos, Some(loaded)));
        let first = network
            .iter()
            .copied()
            .filter(|_| route == Route::ExactStock)
            .map(|pos| (pos, None));
        for (position, cached) in earlier.chain(first) {
            let mut reused = cached.is_some();
            let mut next = cached.or_else(|| load_offer(world, position, &stack));
            while let Some((container, mut inventory)) = next {
                let known = if route == Route::IntrinsicFilter {
                    intrinsic_scope(&container, &inventory, single_main_hand)
                } else {
                    eligible(&inventory, item, &offered, &stack, route)
                };
                let projected_stock = !known
                    && matches!(route, Route::ExactStock | Route::ItemStock)
                    && crate::compression::has_mode(inventory.entity_data())
                    && crate::compression::has_projected_stock(
                        world,
                        &inventory,
                        crate::stack_upgrades::base_limit(
                            container.storage,
                            inventory.entity_data(),
                        ),
                        &stack,
                    );
                if !known && !projected_stock {
                    if route != Route::InputFilter {
                        pending.push((position, (container, inventory)));
                    }
                    break;
                }
                if reused && !container.unchanged(world) {
                    reused = false;
                    next = load_offer(world, position, &stack);
                    continue;
                }
                let Some((target, replacement, stored)) = plan(
                    world,
                    &container,
                    &mut inventory,
                    stacks,
                    &stack,
                    &offered,
                    HandRoute {
                        rank: route,
                        single_main_hand,
                    },
                ) else {
                    if route != Route::InputFilter {
                        pending.push((position, (container, inventory)));
                    }
                    break;
                };
                let compacted = stored
                    && crate::compacting::on_insert(
                        world,
                        container.storage,
                        &mut inventory,
                        &stack,
                        false,
                    );
                let edit = SlotEdit {
                    slot,
                    expected: &stack,
                    replacement: &replacement,
                };
                if !automation::persist_inventory(
                    world,
                    &container,
                    inventory,
                    target,
                    |inventory| {
                        if let Some(bank) = container.shared_bank() {
                            bank.commit_controller_deposit(
                                world,
                                player,
                                &container,
                                inventory,
                                std::slice::from_ref(&edit),
                            )
                            .unwrap_or(false)
                        } else {
                            container.commit_with(inventory, |participants| {
                                tx.compare_player(
                                    world,
                                    player,
                                    std::slice::from_ref(&edit),
                                    participants,
                                    None,
                                )
                            })
                        }
                    },
                )? {
                    return None;
                }
                if compacted {
                    crate::pages::schedule_refresh(world, container.position);
                }
                if replacement.is_empty() {
                    return Some(());
                }
                stack = replacement;
                reused = false;
                next = load_offer(world, position, &stack);
            }
        }
    }
    None
}

fn load_offer(
    world: World<'_>,
    position: Pos,
    stack: &[u8],
) -> Option<(Container, crate::inventory::Inventory)> {
    let container = Container::load(world, position)?;
    if !shulkers::accepts(container.storage, stack) {
        return None;
    }
    let inventory = container.inventory()?;
    if crate::compression::has_mode(inventory.entity_data())
        && !crate::compression::admits_view(&container, &inventory)
    {
        return None;
    }
    filters::allows(&inventory, stack, Transfer::Input).then_some((container, inventory))
}

fn eligible(
    inv: &crate::inventory::Inventory,
    item: &str,
    offered: &Compound,
    raw: &[u8],
    route: Route,
) -> bool {
    match route {
        Route::ExactStock | Route::ItemStock => inv.has_item(item),
        Route::ExactMemory => crate::memory::preferred_slot(inv, offered, true).is_some(),
        Route::ItemMemory => crate::memory::preferred_slot(inv, offered, false).is_some(),
        Route::InputFilter => {
            has_empty_slot(inv)
                && filters::admission(inv, raw, Transfer::Input) == filters::Admission::Filtered
        }
        Route::IntrinsicFilter | Route::Any => false,
    }
}

// A loaded ordinary linked primary keeps the canonical partition's intrinsic
// filter membership. The secondary may read the same bank, but this narrow
// Controller grant does not add a second routing position or a new lease.
fn linked_primary_intrinsic(
    container: &Container,
    inventory: &crate::inventory::Inventory,
) -> bool {
    let Some(bank) = container.shared_bank() else {
        return false;
    };
    let Ok(shell) = fastnbt::from_bytes::<Compound>(&container.snapshot.nbt) else {
        return false;
    };
    bank.is_primary()
        && container.storage.id == "sophisticatedstorage:copper_barrel"
        && crate::blocks::storage(container.snapshot.state)
            .is_some_and(|physical| physical.id == container.storage.id)
        && matches!(shell.get("locked"), None | Some(Value::Byte(0)))
        && matches!(
            shell.get(crate::packing::PACKED),
            None | Some(Value::Byte(0))
        )
        && single_intrinsic_wrapper(container.storage, inventory.entity_data())
}

fn single_intrinsic_wrapper(storage: &crate::blocks::Storage, data: &Compound) -> bool {
    let Some(Value::List(upgrades)) = data.get("UpgradeItems") else {
        return false;
    };
    let [Value::Compound(upgrade)] = upgrades.as_slice() else {
        return false;
    };
    if !crate::compression::is_upgrade(upgrade)
        || upgrade.get("count") != Some(&Value::Int(1))
        || !matches!(upgrade.get("Slot"), Some(Value::Byte(slot)) if *slot >= 0)
    {
        return false;
    }
    crate::upgrade_slots::declared_upgrade_count(storage, data)
        .and_then(|bound| crate::stack_upgrades::read_slots(data, bound))
        .is_some_and(|slots| slots.iter().flatten().count() == 1)
}

fn intrinsic_scope(
    container: &Container,
    inventory: &crate::inventory::Inventory,
    single_main_hand: bool,
) -> bool {
    container.other.is_none()
        && (container.shared_bank().is_none()
            || single_main_hand && linked_primary_intrinsic(container, inventory))
        && !container.storage.is_limited()
        && !crate::locking::is_locked(inventory.entity_data())
        && !crate::locking::reserves_slots(inventory.entity_data())
        && !crate::voiding::installed(inventory)
        && crate::compression::has_mode(inventory.entity_data())
        && crate::compression::admits_view(container, inventory)
}

/// Only a real ordinary unshared Compression family may promote a zero
/// denomination; its paid quote cannot fall back to a different slot.
pub(crate) fn quote_intrinsic(
    world: World<'_>,
    container: &Container,
    inventory: &crate::inventory::Inventory,
    base_limit: u32,
    raw: &[u8],
) -> Option<(crate::inventory::Inventory, usize, Vec<u8>)> {
    quote_intrinsic_for(world, container, inventory, base_limit, raw, false)
}

fn quote_intrinsic_for(
    world: World<'_>,
    container: &Container,
    inventory: &crate::inventory::Inventory,
    base_limit: u32,
    raw: &[u8],
    single_main_hand: bool,
) -> Option<(crate::inventory::Inventory, usize, Vec<u8>)> {
    if !intrinsic_scope(container, inventory, single_main_hand)
        || !shulkers::accepts(container.storage, raw)
        || !filters::allows(inventory, raw, Transfer::Input)
    {
        return None;
    }
    crate::compression::quote_intrinsic_offer(world, inventory, base_limit, raw)
}

struct HandRoute {
    rank: Route,
    single_main_hand: bool,
}

fn plan(
    world: World<'_>,
    container: &Container,
    inventory: &mut crate::inventory::Inventory,
    stacks: ItemStacks,
    stack: &[u8],
    offered: &Compound,
    selection: HandRoute,
) -> Option<(usize, Vec<u8>, bool)> {
    let HandRoute {
        rank: route,
        single_main_hand,
    } = selection;
    let info = stacks.info(stack)?;
    let base_limit = crate::stack_upgrades::base_limit(container.storage, inventory.entity_data());
    let compressed = crate::compression::has_mode(inventory.entity_data());
    if route == Route::IntrinsicFilter {
        let (trial, slot, remainder) = quote_intrinsic_for(
            world,
            container,
            inventory,
            base_limit,
            stack,
            single_main_hand,
        )?;
        *inventory = trial;
        return Some((slot, remainder, true));
    }
    if compressed && crate::voiding::installed(inventory) {
        let admitted: Vec<_> = (0..container.slots())
            .map(|target| match route {
                Route::ExactStock => inventory.stack_matches(target, offered),
                Route::ItemStock | Route::InputFilter => true,
                Route::ExactMemory | Route::ItemMemory => crate::memory::route_slot(
                    inventory,
                    target,
                    offered,
                    route == Route::ExactMemory,
                ),
                Route::IntrinsicFilter | Route::Any => false,
            })
            .collect();
        let quote = crate::compression::offer_processed(
            world,
            container.storage,
            inventory,
            stack,
            |target| admitted.get(target).copied().unwrap_or(false),
        )?;
        if quote.remainder.len() == stack.len() && quote.remainder == stack {
            return None;
        }
        return Some((
            quote.stored.unwrap_or(0),
            quote.remainder,
            quote.stored.is_some(),
        ));
    }
    if compressed
        && let Some((slot, remainder)) =
            crate::compression::quote_controller_offer(world, inventory, base_limit, stack)
    {
        return Some((slot, remainder, true));
    }
    let limit = stack_limit(base_limit, stack, info.max_count);
    let (target, remaining, stored) = (0..container.slots()).find_map(|target| {
        if compressed && crate::compression::protected(inventory, target) {
            return None;
        }
        let existing_only = match route {
            Route::ExactStock => true,
            Route::ItemStock | Route::InputFilter => false,
            Route::ExactMemory | Route::ItemMemory
                if crate::memory::route_slot(
                    inventory,
                    target,
                    offered,
                    route == Route::ExactMemory,
                ) =>
            {
                false
            }
            _ => return None,
        };
        crate::voiding::insert_slot(
            inventory,
            container.storage,
            target,
            stack,
            limit,
            existing_only,
        )
        .map(|(remaining, stored)| (target, remaining, stored))
    })?;
    let replacement = if remaining == 0 {
        Vec::new()
    } else {
        let mut remainder: Compound = fastnbt::from_bytes(stack).ok()?;
        remainder.insert("count".into(), Value::Int(remaining));
        fastnbt::to_bytes(&remainder).ok()?
    };
    Some((target, replacement, stored))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_primary_intrinsic_requires_one_exact_paid_wrapper() {
        let storage = crate::blocks::STORAGE
            .iter()
            .find(|storage| storage.id == "sophisticatedstorage:copper_barrel")
            .unwrap();
        let upgrade = Compound::from([
            ("Slot".into(), Value::Byte(0)),
            (
                "id".into(),
                Value::String("sophisticatedstorage:compression_upgrade".into()),
            ),
            ("count".into(), Value::Int(1)),
        ]);
        let make = |upgrades| Compound::from([("UpgradeItems".into(), Value::List(upgrades))]);
        assert!(single_intrinsic_wrapper(
            storage,
            &make(vec![Value::Compound(upgrade.clone())])
        ));
        assert!(!single_intrinsic_wrapper(storage, &make(vec![])));
        assert!(!single_intrinsic_wrapper(
            storage,
            &make(vec![
                Value::Compound(upgrade.clone()),
                Value::Compound(upgrade.clone()),
            ])
        ));
        for (key, value) in [
            ("Slot", Value::Byte(-1)),
            ("Slot", Value::Int(0)),
            ("count", Value::Int(2)),
            (
                "id",
                Value::String("sophisticatedstorage:filter_upgrade".into()),
            ),
        ] {
            let mut invalid = upgrade.clone();
            invalid.insert(key.into(), value);
            assert!(!single_intrinsic_wrapper(
                storage,
                &make(vec![Value::Compound(invalid)])
            ));
        }
    }

    #[test]
    fn intrinsic_filter_rank_is_between_memory_and_installed_input_filters() {
        assert!(Route::ItemMemory < Route::IntrinsicFilter);
        assert!(Route::IntrinsicFilter < Route::InputFilter);
        assert!(Route::InputFilter < Route::Any);
        let origin = Pos { x: 0, y: 0, z: 0 };
        let near = Pos { x: 1, y: 0, z: 0 };
        let far = Pos { x: 4, y: 0, z: 0 };
        assert!(
            Route::IntrinsicFilter.sort_key(origin, far)
                < Route::InputFilter.sort_key(origin, near)
        );
        assert!(
            Route::InputFilter.sort_key(origin, near) < Route::InputFilter.sort_key(origin, far)
        );
        assert!(
            Route::ItemMemory.sort_key(origin, far) < Route::IntrinsicFilter.sort_key(origin, near)
        );
    }
}
