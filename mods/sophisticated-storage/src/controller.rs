use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{LazyLock, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::ENTITY_SNEAKING,
    content::{Block, BlockMaterial, Content, State, World, WorldExtension},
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
    // shortcut: adjacent storage has one controller per network until automatic ownership is persisted.
    let mut seen = HashSet::from([origin]);
    let mut queue = neighbors(origin).collect::<VecDeque<_>>();
    let members = links::members(saved);
    queue.extend(links::seeds(world, origin, &members));
    let mut stores = Vec::new();
    let explicit: HashSet<_> = members.into_iter().collect();
    while let Some((pos, walk)) = queue.pop_front() {
        if !in_range(origin, pos) || !seen.insert(pos) {
            continue;
        }
        let Some(snapshot) = world.entity_snapshot(pos) else {
            continue;
        };
        if connectors::is_connector(snapshot.state) {
            if walk {
                queue.extend(neighbors(pos));
            }
            continue;
        }
        if crate::tanks::is_state(snapshot.state) {
            if !crate::packing::is_packed_bytes(&snapshot.nbt) {
                let bound = links::controller_of(&snapshot.nbt);
                if bound.is_none_or(|root| root == origin && explicit.contains(&pos)) {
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
        if current_link
            .is_some_and(|root| root != origin || !explicit.contains(&container.position))
        {
            continue;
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
                deposit(event.world, player, slot, &network);
            }
        } else if event.with_item {
            deposit(event.world, player, hand, &network);
        }
        Some(BlockUseResult::Success)
    };
    result().unwrap_or(BlockUseResult::Pass)
}

fn recent(now: i64, previous: i64) -> bool {
    (0..DOUBLE_CLICK_TICKS).contains(&now.saturating_sub(previous))
}

fn deposit(
    world: World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    slot: u32,
    network: &[Pos],
) -> Option<()> {
    let mut stack = player.player_inventory_stack(slot)?;
    let offered: Compound = fastnbt::from_bytes(&stack).ok()?;
    let Value::String(item) = offered.get("id")? else {
        return None;
    };
    let stacks = API.get()?.stacks;
    let tx = multi_entity_cas::require_player().ok()?;
    for existing_only in [true, false] {
        for &position in network {
            while let Some((container, mut inventory, target, replacement, stored)) =
                plan(world, position, stacks, item, &stack, existing_only)
            {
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
                        container.commit_with(inventory, |participants| {
                            tx.compare_player(
                                world,
                                player,
                                std::slice::from_ref(&edit),
                                participants,
                                None,
                            )
                        })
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
            }
        }
    }
    None
}

fn plan(
    world: World<'_>,
    position: Pos,
    stacks: ItemStacks,
    item: &str,
    stack: &[u8],
    existing_only: bool,
) -> Option<(Container, crate::inventory::Inventory, usize, Vec<u8>, bool)> {
    let container = Container::load(world, position)?;
    if crate::compression::blocks_fallback(&container.snapshot.nbt)
        || !shulkers::accepts(container.storage, stack)
    {
        return None;
    }
    let mut inventory = container.inventory()?;
    let known = inventory.has_item(item);
    if (!known && (existing_only || !filters::has_input_filter(&inventory)))
        || !filters::allows(&inventory, stack, Transfer::Input)
    {
        return None;
    }
    let info = stacks.info(stack)?;
    let base_limit = crate::stack_upgrades::base_limit(container.storage, inventory.entity_data());
    let limit = stack_limit(base_limit, stack, info.max_count);
    let (target, remaining, stored) = if known {
        (0..container.slots()).find_map(|target| {
            crate::voiding::insert_slot(
                &mut inventory,
                container.storage,
                target,
                stack,
                limit,
                existing_only,
            )
            .map(|(remaining, stored)| (target, remaining, stored))
        })?
    } else {
        // A live input filter can admit a new resource, but only through
        // physical storage in that same container. A void-only receipt is
        // neither a retained stack nor evidence that this bank admits it.
        let (target, remaining, trial) = (0..container.slots()).find_map(|target| {
            if !inventory.empty_slot(target) {
                return None;
            }
            let mut trial = inventory.clone();
            let (remaining, stored) = crate::voiding::insert_slot(
                &mut trial,
                container.storage,
                target,
                stack,
                limit,
                false,
            )?;
            let accepted = info.count.checked_sub(u32::try_from(remaining).ok()?)?;
            let (retained, _) = trial.preview(target)?;
            (stored && accepted != 0 && retained == accepted).then_some((target, remaining, trial))
        })?;
        inventory = trial;
        (target, remaining, true)
    };
    let replacement = if remaining == 0 {
        Vec::new()
    } else {
        let mut remainder: Compound = fastnbt::from_bytes(stack).ok()?;
        remainder.insert("count".into(), Value::Int(remaining));
        fastnbt::to_bytes(&remainder).ok()?
    };
    Some((container, inventory, target, replacement, stored))
}
