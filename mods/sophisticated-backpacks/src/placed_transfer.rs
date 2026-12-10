//! Physical backpack transitions through the shared archive/player/cell journal.
//! Call only from a validated player action outside native held-slot locks.
use super::*;
use moddedmc_api::{
    Pos,
    content::EntitySnapshot,
    player_transactions::{ArchiveEdit, CellEdit, InventorySnapshot, StackEdit},
};

const ENTITY_ID: &str = "sophisticatedbackpacks:placed_backpack";
const PICKUP_COOLDOWN: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Session {
    pub position: [i32; 3],
    pub state: u32,
    pub incarnation: u64,
}

impl Session {
    fn pos(self) -> Pos {
        let [x, y, z] = self.position;
        Pos { x, y, z }
    }
}

fn session_matches(
    store: &Store,
    dimension: &str,
    id: u64,
    tier: u8,
    cell: Session,
    observed: &EntitySnapshot,
) -> bool {
    store.placed.get(&id).is_some_and(|p| {
        p.dimension == dimension
            && p.position == cell.position
            && single_bag(&p.stack) == Some((id, tier))
            && cell.incarnation != 0
            && observed.incarnation == cell.incarnation
            && observed.state == cell.state
            && matches_entity(p, &observed.nbt)
            && !store.nested(id)
            && store.bags.get(&store.canonical(id)).is_some_and(Bag::valid)
    })
}

pub(super) fn authorize(
    world: World<'_>,
    player: Entity<'_>,
    id: u64,
    tier: u8,
    cell: Session,
) -> bool {
    if !within_reach(player, cell.pos()) {
        return false;
    }
    let Some(store) = read(world) else {
        return false;
    };
    live_session(world, &store, id, tier, cell)
        && !carries_id(player, id)
        && no_foreign_carrier(world, Some(player.id()), id)
}

pub(super) fn live_session(
    world: World<'_>,
    store: &Store,
    id: u64,
    tier: u8,
    cell: Session,
) -> bool {
    live_carrier_snapshot(world, store, id, tier, cell.position).is_some_and(|observed| {
        observed.state == cell.state && observed.incarnation == cell.incarnation
    })
}

pub(super) fn loaded_placement(world: World<'_>, placement: &PlacedCarrier) -> bool {
    let Some(expected) = (|| {
        let (_, tier) = single_bag(&placement.stack)?;
        let selector = state_selector(tier, placement.facing, placement.waterlogged)?;
        content::require().ok()?.state(&selector)
    })() else {
        return false;
    };
    let [x, y, z] = placement.position;
    let mut actual = [content::UNLOADED_STATE];
    world.read(&[Pos { x, y, z }], &mut actual) && actual[0] == expected
}

pub(super) fn live_carrier_snapshot(
    world: World<'_>,
    store: &Store,
    id: u64,
    tier: u8,
    position: [i32; 3],
) -> Option<EntitySnapshot> {
    let dimension = world.dimension_id()?;
    let [x, y, z] = position;
    let observed = world.entity_snapshot(Pos { x, y, z })?;
    let cell = Session {
        position,
        state: observed.state,
        incarnation: observed.incarnation,
    };
    if !session_matches(store, dimension, id, tier, cell, &observed) {
        return None;
    }
    let content = content::require().ok()?;
    let p = &store.placed[&id];
    (content.state(&state_selector(tier, p.facing, p.waterlogged)?) == Some(cell.state))
        .then_some(observed)
}

/// Reap closed, disconnected, out-of-reach and unloaded views without holding
/// STORE_LOCK or ACTIVE while querying native menus. Retire only the exact
/// sampled session; a replacement view can never be removed by a stale sweep.
pub(super) fn retire_sessions(world: World<'_>, events: &[content::ContentEvent]) {
    let (Some(host), Some(&kind)) = (HOST.get(), KIND.get()) else {
        return;
    };
    let sessions: Vec<_> = match ACTIVE.try_lock() {
        Ok(views) => views
            .values()
            .filter_map(|v| v.context.placed.map(|cell| (v.context, cell)))
            .collect(),
        Err(_) => return,
    };
    for (ctx, cell) in sessions {
        // UUID lookup spans dimensions, so a tick in another dimension must
        // not accidentally revoke an otherwise valid session.
        let live = host
            .entities
            .with_entity_uuid(world, ctx.owner.uuid, |actual, entity| {
                if actual.id() != world.id() {
                    return true;
                }
                let unloaded = events.iter().any(|ev| {
                    ev.position == cell.pos() && ev.reason == moddedmc_api::abi::UNLOADED
                });
                !unloaded
                    && ctx.owner.matches(entity)
                    && authorized_context(actual, entity, ctx)
                    && entity.as_player().is_some_and(|player| {
                        (!ctx.admin || host.menus.gamemaster(&player))
                            && host.cursor.get(&player, kind, ctx.menu).is_some()
                    })
            })
            .unwrap_or(false);
        if !live
            && let Ok(mut views) = ACTIVE.try_lock()
            && views.get(&ctx.root().0).is_some_and(|v| v.context == ctx)
        {
            views.remove(&ctx.root().0);
        }
    }
}

const SHAPE: &[content::ShapeBox] = &[content::ShapeBox {
    min: [2, 0, 2],
    max: [14, 13, 14],
}];

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = |_| RegistrationError::InvalidDefinition;
    let content = content::require().map_err(invalid)?;
    moddedmc_api::block_output::require()
        .map_err(invalid)?
        .protect_with_context(reg, protected_break)?;
    for (name, display, _, _) in TIERS {
        let id = format!("{NS}{name}_block");
        let properties: Vec<_> = ["north", "east", "south", "west"]
            .into_iter()
            .flat_map(|f| [false, true].map(move |w| format!("facing={f},waterlogged={w}")))
            .collect();
        let states: Vec<_> = properties
            .iter()
            .map(|p| content::State {
                properties: p,
                physical: if p.ends_with("true") {
                    "minecraft:oak_slab[type=bottom,waterlogged=true]"
                } else {
                    "minecraft:oak_slab[type=bottom,waterlogged=false]"
                },
                model: "minecraft:block/barrel",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: SHAPE,
            })
            .collect();
        content.add_block(
            reg,
            &content::Block {
                id: &id,
                display_name: display,
                entity: ENTITY_ID,
                item_model: "minecraft:item/bundle",
                states: &states,
            },
            None,
        )?;
        content.allow_sneak_use(reg, &id)?;
    }
    let interaction = interaction::require().map_err(invalid)?;
    interaction.on_use_block(reg, block_click)
}

fn within_reach(player: Entity<'_>, pos: Pos) -> bool {
    player.view().is_some_and(|v| {
        let eye = [
            v.position[0],
            v.position[1] + player.eye_height().unwrap_or(1.62),
            v.position[2],
        ];
        eye.into_iter()
            .zip([pos.x, pos.y, pos.z])
            .map(|(a, b)| (a - f64::from(b) - 0.5).powi(2))
            .sum::<f64>()
            <= 36.0
    })
}

fn placement_facing(yaw: f32) -> HorizontalFacing {
    // Vanilla Direction.fromYRot rounds ties toward positive infinity.
    match ((f64::from(yaw) / 90.0 + 0.5).floor() as i32).rem_euclid(4) {
        0 => HorizontalFacing::North,
        1 => HorizontalFacing::East,
        2 => HorizontalFacing::South,
        _ => HorizontalFacing::West,
    }
}

fn clear_placement(player: Entity<'_>, position: Pos) -> bool {
    let origin = [position.x, position.y, position.z].map(f64::from);
    let min = std::array::from_fn(|i| origin[i] + f64::from(SHAPE[0].min[i]) / 16.0);
    let max = std::array::from_fn(|i| origin[i] + f64::from(SHAPE[0].max[i]) / 16.0);
    let center = origin.map(|v| v + 0.5);
    player.collision_box_clear(center, min, max) == Some(true)
}

pub(super) fn placement_click(event: &mut interaction::UseOnBlock<'_>) -> UseResult {
    if tier(event.item).is_none() || !event.sneaking {
        return UseResult::Pass;
    }
    let Some(player) = event.player else {
        return UseResult::Fail;
    };
    if !player.player_item_ready(event.item, 0) {
        return UseResult::Fail;
    }
    let (Some(owner), Some(raw), Some(view)) =
        (Owner::capture(player), event.stack.read(), player.view())
    else {
        return UseResult::Fail;
    };
    let Some(offset) = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(event.face)) else {
        return UseResult::Fail;
    };
    let (Some(x), Some(y), Some(z)) = (
        event.position.x.checked_add(offset[0]),
        event.position.y.checked_add(offset[1]),
        event.position.z.checked_add(offset[2]),
    ) else {
        return UseResult::Fail;
    };
    let adjacent = Pos { x, y, z };
    let Ok(content) = content::require() else {
        return UseResult::Fail;
    };
    let mut state = [0];
    let replaceable = |position| replaceable_cell(event.world, position);
    if !event.world.read(&[event.position], &mut state) {
        return UseResult::Fail;
    }
    let position = if replaceable(event.position) {
        event.position
    } else {
        if !event.world.read(&[adjacent], &mut state) || !replaceable(adjacent) {
            return UseResult::Fail;
        }
        adjacent
    };
    let waterlogged = empty_state(content, true) == Some(state[0]);
    if !within_reach(player, position) || !player.may_build() || !clear_placement(player, position)
    {
        return UseResult::Fail;
    }
    let facing = placement_facing(view.yaw);
    queue(
        event.world,
        owner,
        OpenRequest::Place {
            position,
            raw,
            facing,
            waterlogged,
            expected_state: state[0],
            creative: event.creative,
        },
    );
    UseResult::Success
}

#[allow(clippy::too_many_arguments)]
pub(super) fn place_held(
    world: World<'_>,
    player: Entity<'_>,
    position: Pos,
    raw: &[u8],
    facing: HorizontalFacing,
    waterlogged: bool,
    expected_state: u32,
    creative: bool,
) -> bool {
    if !within_reach(player, position) || !player.may_build() || !clear_placement(player, position)
    {
        return false;
    }
    let Some(snapshot) = HOST.get().and_then(|h| h.transfers.snapshot(player)) else {
        return false;
    };
    let selected = usize::from(snapshot.selected);
    let matches = |slot: usize| {
        snapshot
            .slots
            .get(slot)
            .is_some_and(|s| same_stack(&Some(s.clone()), &Some(raw.to_vec())))
    };
    let slot = match (matches(selected), matches(40)) {
        (true, false) => selected,
        (false, true) => 40,
        _ => return false,
    };
    place(
        world,
        player,
        position,
        slot,
        raw,
        facing,
        waterlogged,
        expected_state,
        creative,
    ) == Some(true)
}

fn block_click(event: &mut interaction::UseBlock<'_>) -> interaction::BlockUseResult {
    use interaction::BlockUseResult;
    let (Some(player), Some(observed)) =
        (event.player, event.world.entity_snapshot(event.position))
    else {
        return BlockUseResult::Fail;
    };
    if event.sneaking && (!event.main_hand || event.with_item && event.stack.count() != 0) {
        return BlockUseResult::Pass;
    }
    if !event.main_hand || !within_reach(player, event.position) {
        return BlockUseResult::Fail;
    }
    let Some(owner) = Owner::capture(player) else {
        return BlockUseResult::Fail;
    };
    if event.sneaking {
        if !player.may_build() {
            return BlockUseResult::Fail;
        }
        let Some(selected) = player
            .player_selected_slot()
            .and_then(|slot| u8::try_from(slot).ok())
            .filter(|&slot| slot < 9)
        else {
            return BlockUseResult::Fail;
        };
        if observed.incarnation == 0 || observed.state != event.state {
            return BlockUseResult::Fail;
        }
        queue(
            event.world,
            owner,
            OpenRequest::Pickup {
                position: event.position,
                state: observed.state,
                incarnation: observed.incarnation,
                selected,
            },
        );
        BlockUseResult::Success
    } else {
        let Some(store) = read(event.world) else {
            return BlockUseResult::Fail;
        };
        let Some(dimension) = event.world.dimension_id() else {
            return BlockUseResult::Fail;
        };
        let cell = Session {
            position: [event.position.x, event.position.y, event.position.z],
            state: observed.state,
            incarnation: observed.incarnation,
        };
        let Some((bag, tier)) = store.placed.values().find_map(|p| {
            let (id, tier) = single_bag(&p.stack)?;
            session_matches(&store, dimension, id, tier, cell, &observed).then_some((id, tier))
        }) else {
            return BlockUseResult::Fail;
        };
        queue(event.world, owner, OpenRequest::Placed { bag, tier, cell });
        BlockUseResult::Success
    }
}

pub(super) fn pickup_observed(
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    state: u32,
    incarnation: u64,
    selected: u8,
) -> bool {
    if !within_reach(player, pos) || !player.may_build() {
        return false;
    }
    let Some(observed) = world.entity_snapshot(pos) else {
        return false;
    };
    if observed.state != state || observed.incarnation != incarnation {
        return false;
    }
    let admin = HOST
        .get()
        .zip(player.as_player())
        .is_some_and(|(h, p)| h.menus.gamemaster(&p));
    take(world, player, pos, &observed, selected, admin) == Some(true)
}

fn pickup_hand(snapshot: &InventorySnapshot, clicked_slot: u8) -> Option<usize> {
    let selected = usize::from(snapshot.selected);
    (snapshot.selected == clicked_slot && selected < 9 && snapshot.slots.get(selected)?.is_empty())
        .then_some(selected)
}

struct BreakPlan {
    id: u64,
    replacement_state: u32,
    archive: Vec<u8>,
    stack: Vec<u8>,
}

#[derive(Clone, Copy, Default)]
struct BreakPolicy {
    natural: bool,
    admin: bool,
}

/// Prepare both postimages from the same exact cell and archive preimages.
/// Nothing is published until the host commits the cell, archive and output.
fn plan_protected_break(
    mut store: Store,
    dimension: &str,
    pos: Pos,
    state: u32,
    observed: &EntitySnapshot,
    policy: BreakPolicy,
    resolve: impl Fn(&str) -> Option<u32>,
) -> Option<BreakPlan> {
    let (&id, placed) = store
        .placed
        .iter()
        .find(|(_, p)| p.dimension == dimension && p.position == [pos.x, pos.y, pos.z])?;
    let placed = placed.clone();
    let (_, tier) = single_bag(&placed.stack)?;
    if observed.state != state
        || observed.incarnation == 0
        || !matches_entity(&placed, &observed.nbt)
        || resolve(&state_selector(tier, placed.facing, placed.waterlogged)?)? != state
    {
        return None;
    }
    if (store.bags.get(&store.canonical(id))?.infinity() == 2 && !policy.admin)
        || (policy.natural && everlasting_upgrade(&store, id))
    {
        return None;
    }
    let replacement_state = resolve(if placed.waterlogged {
        "minecraft:water[level=0]"
    } else {
        "minecraft:air"
    })?;
    let stack = store.plan_break(&placed)?;
    Some(BreakPlan {
        id,
        replacement_state,
        archive: store.encode()?,
        stack,
    })
}

fn protected_break(event: moddedmc_api::block_output::BreakContext<'_>) -> bool {
    use moddedmc_api::block_output::{self, ArchiveEdit, CellEdit};
    let (world, pos, state) = (event.world, event.position, event.state);
    (|| {
        let _lock = STORE_LOCK.try_lock().ok()?;
        let mut views = ACTIVE.try_lock().ok()?;
        let host = HOST.get()?;
        let key = *KEY.get()?;
        let before = host.transfers.read(world, key)??;
        let observed = world.entity_snapshot(pos)?;
        let content = content::require().ok()?;
        let store = Store::decode(&before)?;
        let policy = BreakPolicy {
            natural: event.player.is_none(),
            admin: event
                .player
                .as_ref()
                .is_some_and(|player| host.menus.gamemaster(player)),
        };
        if let Some(player) = &event.player
            && !policy.admin
            && store.placed.iter().any(|(&id, placement)| {
                placement.position == [pos.x, pos.y, pos.z]
                    && world.dimension_id() == Some(placement.dimension.as_str())
                    && store
                        .bags
                        .get(&store.canonical(id))
                        .is_some_and(|bag| bag.infinity() == 2)
            })
        {
            player.action_bar(
                "Only administrators can break backpacks with an admin infinity upgrade.",
            );
            return Some(false);
        }
        let plan = plan_protected_break(
            store,
            world.dimension_id()?,
            pos,
            state,
            &observed,
            policy,
            |selector| content.state(selector),
        )?;
        let archive = ArchiveEdit {
            key,
            expected: Some(&before),
            replacement: &plan.archive,
        };
        let committed = if event.drop_items {
            block_output::require().ok()?.item(
                world,
                CellEdit {
                    position: pos,
                    state,
                    incarnation: observed.incarnation,
                    expected: Some(&observed.nbt),
                    replacement_state: plan.replacement_state,
                    replacement: None,
                },
                Some(archive),
                &plan.stack,
            )
        } else {
            world.compare_replace_entity_archive(
                pos,
                &observed,
                plan.replacement_state,
                None,
                archive,
            )
        };
        // Retire the menu only after the archive and cell have settled.
        if committed {
            views.retain(|_, view| {
                view.context.root().0 != plan.id || view.context.placed.is_none()
            });
        }
        Some(committed)
    })() == Some(true)
}

impl HorizontalFacing {
    fn property(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::East => "east",
            Self::South => "south",
            Self::West => "west",
        }
    }
}

fn state_selector(tier: u8, facing: HorizontalFacing, waterlogged: bool) -> Option<String> {
    let name = TIERS.get(usize::from(tier))?.0;
    Some(format!(
        "{NS}{name}_block[facing={},waterlogged={waterlogged}]",
        facing.property()
    ))
}

fn entity_fields(placed: &PlacedCarrier) -> HashMap<String, Value> {
    let [x, y, z] = placed.position;
    HashMap::from([
        ("id".into(), Value::String(ENTITY_ID.into())),
        ("x".into(), Value::Int(x)),
        ("y".into(), Value::Int(y)),
        ("z".into(), Value::Int(z)),
        (
            "carrier".into(),
            Value::ByteArray(fastnbt::ByteArray::new(
                placed.stack.iter().map(|byte| *byte as i8).collect(),
            )),
        ),
    ])
}

fn matches_entity(placed: &PlacedCarrier, raw: &[u8]) -> bool {
    fastnbt::from_bytes::<HashMap<String, Value>>(raw)
        .is_ok_and(|fields| fields == entity_fields(placed))
}

/// A structure rotation/mirror may change the facing without changing the
/// carrier. Never adopt a copied block at a different position.
fn orientation_change(
    placement: &PlacedCarrier,
    observed: &EntitySnapshot,
    resolve: impl Fn(&str) -> Option<u32>,
) -> Option<(HorizontalFacing, bool)> {
    let (_, tier) = single_bag(&placement.stack)?;
    if observed.incarnation == 0 || !matches_entity(placement, &observed.nbt) {
        return None;
    }
    let current = (placement.facing, placement.waterlogged);
    if resolve(&state_selector(tier, current.0, current.1)?)? == observed.state {
        return None;
    }
    for facing in [
        HorizontalFacing::North,
        HorizontalFacing::East,
        HorizontalFacing::South,
        HorizontalFacing::West,
    ] {
        for waterlogged in [false, true] {
            if resolve(&state_selector(tier, facing, waterlogged)?) == Some(observed.state) {
                return Some((facing, waterlogged));
            }
        }
    }
    None
}

/// Reconcile rotations of exact same-position carriers, including one
/// observed after restart. The physical cell guards the archive transition.
pub(super) fn reconcile_orientation(world: World<'_>, now: u64, events: &[content::ContentEvent]) {
    let periodic = now.is_multiple_of(20);
    if !periodic
        && !events.iter().any(|event| {
            matches!(
                event.reason,
                moddedmc_api::abi::STATE_CHANGED
                    | moddedmc_api::abi::MOVED_STATE_CHANGED
                    | moddedmc_api::abi::LOADED
            )
        })
    {
        return;
    }
    if !super::store_summary(world).1 {
        return;
    }
    let (Some(host), Some(&key), Some(dimension), Ok(content)) = (
        HOST.get(),
        KEY.get(),
        world.dimension_id(),
        content::require(),
    ) else {
        return;
    };
    let Ok(_guard) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(Some(mut before)) = host.transfers.read(world, key) else {
        return;
    };
    let Some(mut store) = Store::decode(&before) else {
        return;
    };
    for (id, placement) in store.placed.clone() {
        let [x, y, z] = placement.position;
        let pos = Pos { x, y, z };
        if placement.dimension != dimension
            || (!periodic && !events.iter().any(|event| event.position == pos))
            || loaded_placement(world, &placement)
        {
            continue;
        }
        let Some(observed) = world.entity_snapshot(pos) else {
            continue;
        };
        let Some((facing, waterlogged)) =
            orientation_change(&placement, &observed, |s| content.state(s))
        else {
            continue;
        };
        let Some(entry) = store.placed.get_mut(&id) else {
            continue;
        };
        entry.facing = facing;
        entry.waterlogged = waterlogged;
        let Some(after) = store.encode() else { return };
        if !world.compare_entity_archive(
            pos,
            &observed,
            &observed.nbt,
            moddedmc_api::block_output::ArchiveEdit {
                key,
                expected: Some(&before),
                replacement: &after,
            },
        ) {
            return;
        }
        before = after;
        if let Ok(mut views) = ACTIVE.try_lock() {
            views.retain(|_, view| view.context.root().0 != id || view.context.placed.is_none());
        }
    }
}

fn available(store: &Store, id: u64, views: &HashMap<u64, ActiveView>) -> bool {
    let root = store.canonical(id);
    !views.keys().any(|other| store.canonical(*other) == root)
}

#[allow(clippy::too_many_arguments)]
fn commit(
    world: World<'_>,
    player: Entity<'_>,
    key: Key,
    before: Option<&[u8]>,
    store: &Store,
    snapshot: &InventorySnapshot,
    after: &[Vec<u8>],
    cell: CellEdit<'_>,
    placement: bool,
) -> Option<bool> {
    if snapshot.slots.len() != 41 || after.len() != 41 || !store.placements_valid() {
        return None;
    }
    let replacement = serde_json::to_vec(store).ok()?;
    let slots: Vec<_> = snapshot
        .slots
        .iter()
        .zip(after)
        .enumerate()
        .map(|(slot, (expected, replacement))| SlotEdit {
            slot: slot as u32,
            expected,
            replacement,
        })
        .collect();
    let edit = ArchiveEdit {
        key,
        expected: before,
        replacement: &replacement,
        slots: &slots,
        selected: Some(snapshot.selected),
        selected_after: None,
        cursor: Some(StackEdit {
            expected: &snapshot.cursor,
            replacement: &snapshot.cursor,
        }),
        item: None,
    };
    Some(if placement {
        player_transactions::require_archive_placement_transfers()
            .ok()?
            .place(world, player, edit, cell)
    } else {
        player_transactions::require_archive_cell_transfers()
            .ok()?
            .compare(world, player, edit, cell)
    })
}

fn empty_state(content: content::Content, waterlogged: bool) -> Option<u32> {
    content.state(if waterlogged {
        "minecraft:water[level=0]"
    } else {
        "minecraft:air"
    })
}

fn replaceable_cell(world: World<'_>, position: Pos) -> bool {
    world
        .block_movement_properties(position)
        .is_some_and(|properties| properties.replaceable && !properties.has_block_entity)
}

/// Reserve, move, or clone exactly one held carrier into the observed replaceable
/// cell. The ledger and physical entity receive the same immutable stack.
#[allow(clippy::too_many_arguments)]
pub(super) fn place(
    world: World<'_>,
    player: Entity<'_>,
    position: Pos,
    slot: usize,
    expected_stack: &[u8],
    facing: HorizontalFacing,
    waterlogged: bool,
    expected: u32,
    creative: bool,
) -> Option<bool> {
    let _lock = STORE_LOCK.try_lock().ok()?;
    let views = ACTIVE.try_lock().ok()?;
    let host = HOST.get()?;
    if (host.mobs.game_mode(player)? == 1) != creative || !replaceable_cell(world, position) {
        return None;
    }
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)?;
    let mut store = match before.as_deref() {
        Some(bytes) => Store::decode(bytes)?,
        None => Store::default(),
    };
    let snapshot = host.transfers.snapshot(player)?;
    if slot != usize::from(snapshot.selected) && slot != 40 {
        return None;
    }
    let stack = snapshot.slots.get(slot)?.clone();
    if !same_stack(&Some(stack.clone()), &Some(expected_stack.to_vec())) {
        return None;
    }
    let (tier, identity) = carrier(&stack)?;
    if let Identity::Existing(id) = identity
        && (!available(&store, id, &views) || !no_foreign_carrier(world, Some(player.id()), id))
    {
        return None;
    }
    let content = content::require().ok()?;
    let replacement_state = content.state(&state_selector(tier, facing, waterlogged)?)?;
    if world.can_survive(position, replacement_state) != Some(true) {
        return None;
    }
    let placement = PlacedCarrier {
        dimension: world.dimension_id()?.into(),
        position: [position.x, position.y, position.z],
        facing,
        waterlogged,
        stack,
    };
    let (id, after) =
        store.plan_placement_mode(placement, &snapshot.slots, slot, &snapshot.cursor, creative)?;
    let nbt = fastnbt::to_bytes(&entity_fields(store.placed.get(&id)?)).ok()?;
    let committed = commit(
        world,
        player,
        key,
        before.as_deref(),
        &store,
        &snapshot,
        &after,
        CellEdit {
            position,
            state: expected,
            incarnation: 0,
            expected: None,
            replacement_state,
            replacement: Some(&nbt),
        },
        true,
    )?;
    if committed {
        host.effects.play_sound(
            world,
            [position.x, position.y, position.z].map(|v| f64::from(v) + 0.5),
            "minecraft:block.wool.place",
            moddedmc_api::effects::SOUND_BLOCKS,
            1.0,
            0.8,
        );
    }
    Some(committed)
}

/// Restore the exact carrier to the empty selected hand, restoring source
/// water if needed. A mismatching or replaced entity cannot release the bag.
pub(super) fn take(
    world: World<'_>,
    player: Entity<'_>,
    position: Pos,
    observed: &EntitySnapshot,
    clicked_slot: u8,
    admin: bool,
) -> Option<bool> {
    let _lock = STORE_LOCK.try_lock().ok()?;
    let views = ACTIVE.try_lock().ok()?;
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    let dimension = world.dimension_id()?;
    let coordinates = [position.x, position.y, position.z];
    let (&id, placed) = store
        .placed
        .iter()
        .find(|(_, placed)| placed.dimension == dimension && placed.position == coordinates)?;
    let placed = placed.clone();
    let (_, tier) = single_bag(&placed.stack)?;
    let content = content::require().ok()?;
    let expected_state =
        content.state(&state_selector(tier, placed.facing, placed.waterlogged)?)?;
    if observed.incarnation == 0
        || observed.state != expected_state
        || !matches_entity(&placed, &observed.nbt)
    {
        return None;
    }
    let snapshot = host.transfers.snapshot(player)?;
    let selected = pickup_hand(&snapshot, clicked_slot)?;
    if store.bags.get(&store.canonical(id))?.infinity() == 2 && !admin {
        if let Some(player) = player.as_player() {
            player.action_bar(
                "Only administrators can pick up backpacks with an admin infinity upgrade.",
            );
        }
        return None;
    }
    let after = store.plan_pickup(&placed, &snapshot.slots, selected, &snapshot.cursor, admin)?;
    if !no_foreign_carrier(world, Some(player.id()), id) {
        return None;
    }
    let item = item_id(&placed.stack)?;
    drop(views);
    let committed = commit(
        world,
        player,
        key,
        Some(&before),
        &store,
        &snapshot,
        &after,
        CellEdit {
            position,
            state: observed.state,
            incarnation: observed.incarnation,
            expected: Some(&observed.nbt),
            replacement_state: empty_state(content, placed.waterlogged)?,
            replacement: None,
        },
        false,
    )?;
    if committed {
        if let Ok(mut views) = ACTIVE.try_lock() {
            views.retain(|_, view| view.context.root().0 != id || view.context.placed.is_none());
        }
        if let Ok(interaction) = interaction::require() {
            interaction.refresh_cooldown(player, &item, PICKUP_COOLDOWN);
        }
        host.effects.play_sound(
            world,
            [
                f64::from(position.x) + 0.5,
                f64::from(position.y) + 0.5,
                f64::from(position.z) + 0.5,
            ],
            "minecraft:block.wool.break",
            moddedmc_api::effects::SOUND_BLOCKS,
            1.0,
            0.8,
        );
    }
    Some(committed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_faces_opposite_player_at_wrapped_yaw_boundaries() {
        for (yaw, expected) in [
            (-135.01, HorizontalFacing::South),
            (-135.0, HorizontalFacing::West),
            (-45.01, HorizontalFacing::West),
            (-45.0, HorizontalFacing::North),
            (315.0, HorizontalFacing::North),
            (45.0, HorizontalFacing::East),
            (135.0, HorizontalFacing::South),
        ] {
            assert_eq!(placement_facing(yaw), expected, "yaw {yaw}");
        }
    }

    #[test]
    fn protected_break_prepares_exact_drop_and_archive_for_every_tier() {
        for (index, (name, _, _, _)) in TIERS.iter().enumerate() {
            let tier = index as u8;
            for waterlogged in [false, true] {
                let mut store = Store::default();
                let mut bag = Bag::new(tier);
                bag.items[0] = marker("minecraft:diamond");
                bag.upgrades[0] = marker("sophisticatedbackpacks:pickup_upgrade");
                let original = serde_json::to_value(&bag).unwrap();
                store.bags.insert(17, bag);
                let stack =
                    with_new_identity(&marker(&format!("{NS}{name}")).unwrap(), 17).unwrap();
                let placed = PlacedCarrier {
                    dimension: "minecraft:overworld".into(),
                    position: [1, 64, -1],
                    facing: HorizontalFacing::East,
                    waterlogged,
                    stack,
                };
                store.placed.insert(17, placed.clone());
                let before = store.encode().unwrap();
                let pos = Pos { x: 1, y: 64, z: -1 };
                let mut observed = EntitySnapshot {
                    state: 123,
                    incarnation: 42,
                    nbt: fastnbt::to_bytes(&entity_fields(&placed)).unwrap(),
                };
                let selector = state_selector(tier, placed.facing, waterlogged).unwrap();
                let resolve = |s: &str| match s {
                    "minecraft:air" => Some(0),
                    "minecraft:water[level=0]" => Some(1),
                    s if s == selector => Some(123),
                    _ => None,
                };
                let prepare = |bytes: &[u8], dimension, state, observed: &EntitySnapshot| {
                    plan_protected_break(
                        Store::decode(bytes).unwrap(),
                        dimension,
                        pos,
                        state,
                        observed,
                        BreakPolicy::default(),
                        resolve,
                    )
                };
                let plan = prepare(&before, &placed.dimension, 123, &observed).unwrap();
                assert_eq!(plan.id, 17);
                assert_eq!(plan.stack, placed.stack);
                assert_eq!(plan.replacement_state, u32::from(waterlogged));
                let after = Store::decode(&plan.archive).unwrap();
                assert!(after.placed.is_empty());
                assert_eq!(serde_json::to_value(&after.bags[&17]).unwrap(), original);
                assert!(prepare(&plan.archive, &placed.dimension, 123, &observed).is_none());
                // Rejected publication leaves the same archive preimage retryable.
                assert_eq!(
                    prepare(&before, &placed.dimension, 123, &observed)
                        .unwrap()
                        .archive,
                    plan.archive
                );
                assert!(prepare(&before, "minecraft:the_nether", 123, &observed).is_none());
                assert!(prepare(&before, &placed.dimension, 124, &observed).is_none());
                observed.incarnation = 0;
                assert!(prepare(&before, &placed.dimension, 123, &observed).is_none());
                observed.incarnation = 42;
                observed.state = 124;
                assert!(prepare(&before, &placed.dimension, 124, &observed).is_none());
                observed.state = 123;
                let mut wrong = placed.clone();
                wrong.stack =
                    with_new_identity(&marker(&format!("{NS}{name}")).unwrap(), 18).unwrap();
                observed.nbt = fastnbt::to_bytes(&entity_fields(&wrong)).unwrap();
                assert!(prepare(&before, &placed.dimension, 123, &observed).is_none());
            }
        }
    }

    #[test]
    fn protected_break_respects_admin_permission_and_natural_immunity() {
        let placed = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [1, 64, -1],
            facing: HorizontalFacing::North,
            waterlogged: false,
            stack: with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 17)
                .unwrap(),
        };
        let observed = EntitySnapshot {
            state: 123,
            incarnation: 42,
            nbt: fastnbt::to_bytes(&entity_fields(&placed)).unwrap(),
        };
        for (upgrade, natural, admin, allowed) in [
            ("survival_infinity_upgrade", false, false, true),
            ("infinity_upgrade", false, false, false),
            ("infinity_upgrade", false, true, true),
            ("everlasting_upgrade", true, false, false),
            ("everlasting_upgrade", false, false, true),
        ] {
            let mut store = Store::default();
            let mut bag = Bag::new(0);
            bag.upgrades[0] = marker(&format!("{NS}{upgrade}"));
            store.bags.insert(17, bag);
            store.placed.insert(17, placed.clone());
            assert_eq!(
                plan_protected_break(
                    store,
                    &placed.dimension,
                    Pos { x: 1, y: 64, z: -1 },
                    123,
                    &observed,
                    BreakPolicy { natural, admin },
                    |s| (s == "minecraft:air").then_some(0).or(Some(123)),
                )
                .is_some(),
                allowed
            );
        }
    }

    #[test]
    fn pickup_requires_the_same_empty_selected_slot() {
        let mut snapshot = InventorySnapshot {
            slots: vec![Vec::new(); 41],
            selected: 2,
            cursor: Vec::new(),
        };
        assert_eq!(pickup_hand(&snapshot, 2), Some(2));
        snapshot.slots[40] = marker("minecraft:torch").unwrap();
        assert_eq!(pickup_hand(&snapshot, 2), Some(2));
        snapshot.selected = 3;
        assert_eq!(pickup_hand(&snapshot, 2), None);
        snapshot.selected = 2;
        snapshot.slots[2] = marker("minecraft:stone").unwrap();
        assert_eq!(pickup_hand(&snapshot, 2), None);
        snapshot.selected = 40;
        assert_eq!(pickup_hand(&snapshot, 40), None);
    }

    #[test]
    fn orientation_reconciliation_requires_the_exact_same_carrier_and_tier() {
        let placed = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [1, 64, -1],
            facing: HorizontalFacing::North,
            waterlogged: false,
            stack: with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 17)
                .unwrap(),
        };
        let resolve = |state: &str| {
            let (facing, waterlogged) =
                state.split_once("facing=")?.1.split_once(",waterlogged=")?;
            Some(
                match facing {
                    "north" => 10,
                    "east" => 12,
                    "south" => 14,
                    "west" => 16,
                    _ => return None,
                } + u32::from(waterlogged == "true]"),
            )
        };
        let mut observed = EntitySnapshot {
            state: 15,
            incarnation: 42,
            nbt: fastnbt::to_bytes(&entity_fields(&placed)).unwrap(),
        };
        assert_eq!(
            orientation_change(&placed, &observed, resolve),
            Some((HorizontalFacing::South, true))
        );
        observed.state = 10;
        assert_eq!(orientation_change(&placed, &observed, resolve), None);
        observed.state = 12;
        let copied = PlacedCarrier {
            position: [2, 64, -1],
            ..placed.clone()
        };
        observed.nbt = fastnbt::to_bytes(&entity_fields(&copied)).unwrap();
        assert_eq!(orientation_change(&placed, &observed, resolve), None);
        observed.nbt = fastnbt::to_bytes(&entity_fields(&placed)).unwrap();
        observed.state = 999;
        assert_eq!(orientation_change(&placed, &observed, resolve), None);
        observed.state = 12;
        observed.incarnation = 0;
        assert_eq!(orientation_change(&placed, &observed, resolve), None);
    }

    #[test]
    fn placed_session_rejects_stale_incarnation_dimension_and_carrier_after_restart() {
        let raw = marker("sophisticatedbackpacks:backpack").unwrap();
        let placed = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [1, 64, -1],
            facing: HorizontalFacing::North,
            waterlogged: false,
            stack: with_new_identity(&raw, 17).unwrap(),
        };
        let mut store = Store::default();
        store.bags.insert(17, Bag::new(0));
        store.placed.insert(17, placed.clone());
        let store = Store::decode(&serde_json::to_vec(&store).unwrap()).unwrap();
        let cell = Session {
            position: placed.position,
            state: 123,
            incarnation: 42,
        };
        let mut observed = EntitySnapshot {
            state: cell.state,
            incarnation: cell.incarnation,
            nbt: fastnbt::to_bytes(&entity_fields(&placed)).unwrap(),
        };
        assert!(session_matches(
            &store,
            &placed.dimension,
            17,
            0,
            cell,
            &observed
        ));
        assert!(!session_matches(
            &store,
            "minecraft:the_nether",
            17,
            0,
            cell,
            &observed
        ));
        observed.incarnation += 1;
        assert!(!session_matches(
            &store,
            &placed.dimension,
            17,
            0,
            cell,
            &observed
        ));
        observed.incarnation = cell.incarnation;
        observed.state += 1;
        assert!(!session_matches(
            &store,
            &placed.dimension,
            17,
            0,
            cell,
            &observed
        ));
        observed.state = cell.state;
        let valid_nbt = std::mem::take(&mut observed.nbt);
        let mut replacement = placed.clone();
        replacement.stack = with_new_identity(&raw, 18).unwrap();
        observed.nbt = fastnbt::to_bytes(&entity_fields(&replacement)).unwrap();
        assert!(!session_matches(
            &store,
            &placed.dimension,
            17,
            0,
            cell,
            &observed
        ));
        observed.nbt = valid_nbt;
        let mut store = store;
        assert_eq!(store.plan_break(&placed), Some(placed.stack.clone()));
        assert_eq!(store.plan_break(&placed), None);
        assert!(!session_matches(
            &store,
            &placed.dimension,
            17,
            0,
            cell,
            &observed
        ));
        assert!(store.bags.get(&17).is_some_and(Bag::valid));
    }

    #[test]
    fn entity_image_binds_exact_carrier_and_coordinates() {
        let raw = marker("sophisticatedbackpacks:backpack").unwrap();
        let mut placed = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [-4, 64, 9],
            facing: HorizontalFacing::West,
            waterlogged: true,
            stack: with_new_identity(&raw, 17).unwrap(),
        };
        let bytes = fastnbt::to_bytes(&entity_fields(&placed)).unwrap();
        assert!(matches_entity(&placed, &bytes));
        placed.position[0] += 1;
        assert!(!matches_entity(&placed, &bytes));
        placed.position[0] -= 1;
        placed.stack = with_new_identity(&raw, 18).unwrap();
        assert!(!matches_entity(&placed, &bytes));
        assert_eq!(
            state_selector(0, placed.facing, placed.waterlogged).as_deref(),
            Some("sophisticatedbackpacks:backpack_block[facing=west,waterlogged=true]")
        );
    }
}
