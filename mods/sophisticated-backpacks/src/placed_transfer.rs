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
    pub(super) fn pos(self) -> Pos {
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
    let Some(store) = read_shared(world) else {
        return false;
    };
    live_session(world, &store, id, tier, cell)
        && !carries_id(world, player, id)
        && no_foreign_carrier(world, Some(player), id)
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
    if !ACTIVE.has_entries() {
        return;
    }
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

pub(super) fn within_reach(player: Entity<'_>, pos: Pos) -> bool {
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

pub(super) fn placement_facing(yaw: f32) -> HorizontalFacing {
    let index = crate::release_placement::PLACED_BAG
        .project(yaw, 0.0)
        .map_or(0, |f| f.horizontal());
    [
        HorizontalFacing::North,
        HorizontalFacing::East,
        HorizontalFacing::South,
        HorizontalFacing::West,
    ][index]
}

pub(super) fn aimed_block(
    world: World<'_>,
    player: Entity<'_>,
    range: f64,
) -> Option<([f64; 3], moddedmc_api::abi::OutlineHit)> {
    let view = player.view()?;
    let mut from = view.position;
    from[1] += player.eye_height()?;
    let yaw = f64::from(view.yaw).to_radians();
    let pitch = f64::from(view.pitch).to_radians();
    let range = range.clamp(0.0, 64.0);
    let to = [
        from[0] - yaw.sin() * pitch.cos() * range,
        from[1] - pitch.sin() * range,
        from[2] + yaw.cos() * pitch.cos() * range,
    ];
    let hit = world.outline(from, to).filter(|hit| hit.hit)?;
    Some((from, hit))
}

pub(super) fn adjacent(position: Pos, face: u8) -> Option<Pos> {
    let offset = match face {
        0 => [0, -1, 0],
        1 => [0, 1, 0],
        2 => [0, 0, -1],
        3 => [0, 0, 1],
        4 => [-1, 0, 0],
        5 => [1, 0, 0],
        _ => return None,
    };
    Some(Pos {
        x: position.x.checked_add(offset[0])?,
        y: position.y.checked_add(offset[1])?,
        z: position.z.checked_add(offset[2])?,
    })
}

pub(super) fn clear_placement(player: Entity<'_>, position: Pos) -> bool {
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
    let Some(adjacent) = adjacent(event.position, event.face) else {
        return UseResult::Fail;
    };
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
    if sleeping::is_bed(event.state) {
        return sleeping::use_bed(event, player);
    }
    if event.with_item
        && let Some(raw) = event.stack.read()
        && item_id(&raw).as_deref() == Some(linked::LINKER)
    {
        let Some(owner) = Owner::capture(player) else {
            return BlockUseResult::Fail;
        };
        let slot = if event.main_hand {
            let Some(slot) = player
                .player_selected_slot()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|&n| n < 9)
            else {
                return BlockUseResult::Fail;
            };
            slot
        } else {
            40
        };
        if !player.may_build()
            || !event.block_use_allowed(false)
            || !within_reach(player, event.position)
        {
            return BlockUseResult::Fail;
        }
        let cell = Session {
            position: [event.position.x, event.position.y, event.position.z],
            state: observed.state,
            incarnation: observed.incarnation,
        };
        if let Some(result) = maybe_drop_linker(event, player, owner, cell, slot, &raw) {
            return result;
        }
        queue(
            event.world,
            owner,
            OpenRequest::LinkPlaced { cell, slot, raw },
        );
        return BlockUseResult::Success;
    }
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

struct PlacedLink {
    before: Vec<u8>,
    store: Store,
    observed: content::EntitySnapshot,
    hand: linked::HeldLink,
}

// Presentation only. Both callers have already published the paid transfer.
fn placed_link_success(host: &Host, world: World<'_>, player: moddedmc_api::Player<'_>, pos: Pos) {
    let center = [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5);
    host.effects.play_sound(
        world,
        center,
        "minecraft:entity.enderman.teleport",
        moddedmc_api::effects::SOUND_PLAYERS,
        0.5,
        1.15,
    );
    host.effects
        .particles(world, "minecraft:witch", center, [0.2, 0.25, 0.2], 0.01, 8);
    player.action_bar("Backpack link updated.");
}

fn placed_link_refusal(
    host: &Host,
    world: World<'_>,
    player: moddedmc_api::Player<'_>,
    reason: &str,
) {
    let pos = player.position();
    host.effects.play_sound(
        world,
        [pos.x, pos.y, pos.z],
        "minecraft:block.note_block.bass",
        moddedmc_api::effects::SOUND_PLAYERS,
        1.0,
        0.7,
    );
    player.action_bar(reason);
}

fn plan_placed_link(
    world: World<'_>,
    actor: Entity<'_>,
    owner: Owner,
    cell: Session,
    raw: &[u8],
    views: &HashMap<u64, ActiveView>,
) -> Option<PlacedLink> {
    let player = actor.as_player()?;
    let pos = cell.pos();
    if !actor.may_build() || !within_reach(actor, pos) {
        return None;
    }
    let host = HOST.get()?;
    let before = host.transfers.read(world, *KEY.get()?)??;
    let mut store = Store::decode(&before)?;
    let dim = world.dimension_id()?;
    let (id, tier) = store.placed.values().find_map(|placed| {
        (placed.dimension == dim && placed.position == cell.position)
            .then(|| single_bag(&placed.stack))
            .flatten()
    })?;
    let observed = live_carrier_snapshot(world, &store, id, tier, cell.position)?;
    if observed.state != cell.state
        || observed.incarnation != cell.incarnation
        || carries_id(world, actor, id)
        || !no_foreign_carrier(world, Some(actor), id)
    {
        return None;
    }
    if !available(&store, id, views)
        || linked::held_target(raw)
            .and_then(|group| store.groups.get(&group))
            .is_some_and(|group| !available(&store, group.primary(), views))
    {
        placed_link_refusal(
            host,
            world,
            player,
            "Close the linked backpack before editing its link.",
        );
        return None;
    }
    // Binding another blank to an existing group pays a real hand unit even
    // when membership stays fixed. Keep the existing archive comparison in
    // that transfer; an identical archive edit is not a commit participant.
    let revision = store.transfer_revision.checked_add(1)?;
    match store.enroll_held(id, owner.uuid, raw) {
        Ok(hand) => {
            store.transfer_revision = revision;
            Some(PlacedLink {
                before,
                store,
                observed,
                hand,
            })
        }
        Err(reason) => {
            placed_link_refusal(host, world, player, reason);
            None
        }
    }
}

fn linker_destination(
    host: &Host,
    selected: u8,
    paid: u8,
    output: &[u8],
    at: impl Fn(usize) -> Vec<u8>,
) -> Option<(usize, Vec<u8>)> {
    let max = host.stacks.info(output)?.max_count;
    let selected = usize::from(selected);
    let paid = usize::from(paid);
    // Vanilla adds to a matching selected, offhand or ordinary stack before
    // selecting the first empty ordinary inventory slot.
    [selected, 40]
        .into_iter()
        .chain(0..36)
        .filter(|&slot| slot != paid)
        .find_map(|slot| {
            let current = at(slot);
            let count = transfers::amount(&current)?;
            if count >= max || !transfers::equal_resource(&current, output, &host.stacks) {
                return None;
            }
            Some((slot, transfers::counted(output, count + 1)?))
        })
        .or_else(|| {
            (0..36)
                .filter(|&slot| slot != paid)
                .find(|&slot| at(slot).is_empty())
                .map(|slot| (slot, output.to_vec()))
        })
}

// The existing held-output transaction can compare the actual click hand,
// the loaded placed endpoint and the archive while publishing the native
// remainder entity once. Do not separately change the hand or spawn it.
fn maybe_drop_linker(
    event: &mut interaction::UseBlock<'_>,
    actor: Entity<'_>,
    owner: Owner,
    cell: Session,
    paid: u8,
    raw: &[u8],
) -> Option<interaction::BlockUseResult> {
    use interaction::BlockUseResult::{Fail, Success};
    if !linked::splits_blank(raw) {
        return None;
    }
    let mut attempt = || {
        let _lock = STORE_LOCK.try_lock().ok()?;
        let views = ACTIVE.try_lock().ok()?;
        let plan = plan_placed_link(event.world, actor, owner, cell, raw, &views)?;
        let linked = plan.hand.extra.as_deref()?;
        let host = HOST.get()?;
        let selected = u8::try_from(actor.player_selected_slot()?).ok()?;
        if linker_destination(host, selected, paid, linked, |slot| {
            actor
                .player_inventory_stack(u32::try_from(slot).unwrap_or(u32::MAX))
                .unwrap_or_default()
        })
        .is_some()
        {
            return Some(None);
        }
        let player = actor.as_player()?;
        let p = player.position();
        let archive = plan.store.encode()?;
        let delivered = moddedmc_api::block_output::require_held_archive_drops()
            .ok()?
            .spawn(
                event.world,
                [p.x, p.y + 0.35, p.z],
                &[linked],
                moddedmc_api::block_output::ArchiveEdit {
                    key: *KEY.get()?,
                    expected: Some(&plan.before),
                    replacement: &archive,
                },
                (cell.pos(), &plan.observed),
                moddedmc_api::block_output::HeldEdit {
                    player: actor,
                    stack: &mut event.stack,
                    expected: raw,
                    replacement: &plan.hand.hand,
                },
            );
        if delivered {
            placed_link_success(host, event.world, player, cell.pos());
        }
        Some(Some(if delivered { Success } else { Fail }))
    };
    attempt().unwrap_or(Some(Fail))
}

pub(super) fn link_placed(
    world: World<'_>,
    actor: Entity<'_>,
    owner: Owner,
    cell: Session,
    slot: u8,
    raw: &[u8],
) -> Option<bool> {
    let player = actor.as_player()?;
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let _lock = STORE_LOCK.try_lock().ok()?;
    let snapshot = host.transfers.snapshot(actor)?;
    let index = usize::from(slot);
    if (slot != 40 && slot != snapshot.selected)
        || !same_stack(
            &Some(snapshot.slots.get(index)?.clone()),
            &Some(raw.to_vec()),
        )
    {
        return None;
    }
    let views = ACTIVE.try_lock().ok()?;
    let plan = plan_placed_link(world, actor, owner, cell, raw, &views)?;
    let mut after = snapshot.slots.clone();
    after[index] = plan.hand.hand;
    if let Some(linked) = plan.hand.extra {
        let Some((dest, stack)) =
            linker_destination(host, snapshot.selected, slot, &linked, |slot| {
                after.get(slot).cloned().unwrap_or_default()
            })
        else {
            // The inventory changed after a room-available click. No debit or
            // archive change has happened: retry against the actual held hand.
            player.action_bar("Inventory changed. Use the Ender Linker again.");
            return Some(false);
        };
        after[dest] = stack;
    }
    let committed = commit(
        world,
        actor,
        key,
        Some(&plan.before),
        &plan.store,
        &snapshot,
        &after,
        CellEdit {
            position: cell.pos(),
            state: plan.observed.state,
            incarnation: plan.observed.incarnation,
            expected: Some(&plan.observed.nbt),
            replacement_state: plan.observed.state,
            replacement: Some(&plan.observed.nbt),
        },
        false,
    )?;
    if committed {
        placed_link_success(host, world, player, cell.pos());
    }
    Some(committed)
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
        let mut store = Store::decode(&before)?;
        if sleeping::is_bed(state) {
            return sleeping::break_bed(world, &mut store, &before, pos, state, &observed);
        }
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
        let halves = sleeping::remove_with_carrier(world, &mut store, pos)?;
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
        let carrier = CellEdit {
            position: pos,
            state,
            incarnation: observed.incarnation,
            expected: Some(&observed.nbt),
            replacement_state: plan.replacement_state,
            replacement: None,
        };
        let committed = if !halves.is_empty() {
            let mut cells = vec![carrier];
            cells.extend(sleeping::removals(&halves)?);
            let drops = [plan.stack.as_slice()];
            block_output::require().ok()?.break_cells(
                world,
                &cells,
                0,
                if event.drop_items { &drops } else { &[] },
                Some(archive),
            )
        } else if event.drop_items {
            block_output::require()
                .ok()?
                .item(world, carrier, Some(archive), &plan.stack)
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
    pub(super) fn property(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::East => "east",
            Self::South => "south",
            Self::West => "west",
        }
    }
}

pub(super) fn state_selector(
    tier: u8,
    facing: HorizontalFacing,
    waterlogged: bool,
) -> Option<String> {
    let name = TIERS.get(usize::from(tier))?.0;
    Some(format!(
        "{NS}{name}_block[facing={},waterlogged={waterlogged}]",
        facing.property()
    ))
}

pub(super) fn entity_fields(placed: &PlacedCarrier) -> HashMap<String, Value> {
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
pub(super) fn reconcile_orientation(
    world: World<'_>,
    now: u64,
    events: &[content::ContentEvent],
    has_placed: bool,
) {
    if !has_placed {
        return;
    }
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

pub(super) fn inventory_edits<'a>(
    snapshot: &'a InventorySnapshot,
    after: &'a [Vec<u8>],
) -> Vec<SlotEdit<'a>> {
    snapshot
        .slots
        .iter()
        .zip(after)
        .enumerate()
        .map(|(slot, (expected, replacement))| SlotEdit {
            slot: slot as u32,
            expected,
            replacement,
        })
        .collect()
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
    let slots = inventory_edits(snapshot, after);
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

pub(super) fn replaceable_cell(world: World<'_>, position: Pos) -> bool {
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
        && (!available(&store, id, &views)
            || !worn::unique(world, player, &snapshot.slots, id, tier)
            || !no_foreign_carrier(world, Some(player), id))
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
        pickup_return: None,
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

// The normal backpack chest component is unrestricted. A saved carrier may
// instead contain a removed/replaced or restricted component, or the defaults
// may have changed across restart. Do not prefer a chest slot that the existing
// equipment settlement would refuse; the unchanged hand fallback stays safe.
fn chest_return_allowed(raw: &[u8]) -> bool {
    let Some(Value::Compound(equippable)) =
        stack_fields(raw).and_then(|mut fields| fields.remove("value"))
    else {
        return false;
    };
    matches!(equippable.get("slot"), Some(Value::String(slot)) if slot == "chest")
        && match equippable.get("allowed_entities") {
            None => true,
            Some(Value::List(ids)) => ids.iter().any(|id| {
                matches!(id, Value::String(name) if name == "minecraft:player" || name == "player")
            }),
            // Do not infer membership for a custom entity-type tag.
            _ => false,
        }
}

fn return_picker(host: &Host, player: Entity<'_>, placed: &PlacedCarrier) -> Option<[u8; 16]> {
    let uuid = host.mobs.uuid(player)?;
    if placed
        .pickup_return
        .is_some_and(|source| source.owner == uuid && source.slot == 38)
        && !host
            .stacks
            .component(&placed.stack, "minecraft:equippable")
            .is_some_and(|raw| chest_return_allowed(&raw))
    {
        return None;
    }
    Some(uuid)
}

/// Restore the exact carrier via the empty selected hand, preferring a valid
/// remembered source slot. A mismatching or replaced entity cannot release it.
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
    if carries_id(world, player, id) || !no_foreign_carrier(world, Some(player), id) {
        return None;
    }
    let parts = sleeping::remove_with_carrier(world, &mut store, position)?;
    let after = store.plan_pickup(
        &placed,
        &snapshot.slots,
        selected,
        &snapshot.cursor,
        admin,
        return_picker(host, player, &placed),
    )?;
    let item = item_id(&placed.stack)?;
    drop(views);
    let replacement_state = empty_state(content, placed.waterlogged)?;
    let committed = if parts.is_empty() {
        commit(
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
                replacement_state,
                replacement: None,
            },
            false,
        )?
    } else {
        // The bed, carrier and exact item return share a single decision. A
        // contention failure must leave the whole deployment available.
        if !snapshot.cursor.is_empty() || player.player_selected_slot()? != u32::from(clicked_slot)
        {
            return None;
        }
        let slots = inventory_edits(&snapshot, &after);
        let mut cells = sleeping::removals(&parts)?;
        cells.push(moddedmc_api::block_output::CellEdit {
            position,
            state: observed.state,
            incarnation: observed.incarnation,
            expected: Some(&observed.nbt),
            replacement_state,
            replacement: None,
        });
        moddedmc_api::multi_entity_cas::require_archived_pickup()
            .ok()?
            .remove(
                world,
                player,
                &slots,
                &cells,
                moddedmc_api::block_output::ArchiveEdit {
                    key,
                    expected: Some(&before),
                    replacement: &store.encode()?,
                },
            )
    };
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

// Exercise the persisted placement and the same inventory postimage chosen by
// the live cell/archive transaction, without changing pickup admission.
#[cfg(test)]
mod pickup_return_tests {
    use super::*;

    const OWNER: [u8; 16] = [7; 16];

    fn stack(name: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&HashMap::from([
            ("id".to_owned(), Value::String(name.to_owned())),
            ("count".to_owned(), Value::Int(count)),
        ]))
        .unwrap()
    }

    fn placed(slot: usize, return_slot: Option<PickupReturn>) -> (Store, u64, Vec<Vec<u8>>) {
        let mut store = Store::default();
        let (id, raw) = store
            .bind_fresh(&stack("sophisticatedbackpacks:backpack", 1), 0)
            .unwrap();
        store.bags.get_mut(&id).unwrap().items[0] = Some(stack("minecraft:diamond", 3));
        let mut slots = vec![Vec::new(); 41];
        slots[slot] = raw.clone();
        let carrier = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [3, 60, 3],
            facing: HorizontalFacing::North,
            waterlogged: false,
            stack: raw,
            pickup_return: return_slot,
        };
        let (placed_id, after) = store.plan_placement(carrier, &slots, slot, &[]).unwrap();
        assert_eq!(placed_id, id);
        assert!(after.iter().all(Vec::is_empty));
        (store, id, after)
    }

    #[test]
    fn exact_return_slot_survives_archive_roundtrip_without_copying_the_bag() {
        // All admitted ordinary carrier locations use the same paid transaction.
        for slot in [0u8, 20, 38, 40] {
            let source = PickupReturn {
                owner: OWNER,
                slot,
            };
            let (before, id, slots) = placed(usize::from(slot), Some(source));
            let mut restored = Store::decode(&before.encode().unwrap()).unwrap();
            let carrier = restored.placed.get(&id).unwrap().clone();
            assert_eq!(carrier.pickup_return, Some(source));
            let after = restored
                .plan_pickup(&carrier, &slots, 3, &[], false, Some(OWNER))
                .unwrap();
            assert_eq!(after[usize::from(slot)], carrier.stack);
            assert!(after[3].is_empty());
            assert_eq!(after.iter().filter(|raw| !raw.is_empty()).count(), 1);
            assert!(!restored.placed.contains_key(&id));
            assert_eq!(restored.bags.len(), 1);
            assert_eq!(restored.bags[&id].items, before.bags[&id].items);
            assert!(Store::decode(&restored.encode().unwrap()).is_some());
        }
    }

    #[test]
    fn occupied_foreign_missing_and_legacy_return_use_normal_empty_hand() {
        let source = PickupReturn {
            owner: OWNER,
            slot: 20,
        };
        let (before, id, slots) = placed(20, Some(source));
        let encoded = before.encode().unwrap();
        let carrier = before.placed.get(&id).unwrap().clone();
        let blocker = stack("minecraft:paper", 1);
        for (picker, occupied) in [(Some(OWNER), true), (Some([8; 16]), false), (None, false)] {
            let mut restored = Store::decode(&encoded).unwrap();
            let mut actual = slots.clone();
            if occupied {
                actual[20] = blocker.clone();
            }
            let after = restored
                .plan_pickup(&carrier, &actual, 3, &[], false, picker)
                .unwrap();
            assert_eq!(after[3], carrier.stack);
            assert_eq!(after[20], actual[20]);
            assert!(!restored.placed.contains_key(&id));
        }
        let (manual, id, slots) = placed(0, None);
        let raw = manual.encode().unwrap();
        // The new optional field is absent in legacy/manual placement saves.
        assert!(!std::str::from_utf8(&raw).unwrap().contains("pickup_return"));
        let mut restored = Store::decode(&raw).unwrap();
        let carrier = restored.placed.get(&id).unwrap().clone();
        assert_eq!(carrier.pickup_return, None);
        let after = restored
            .plan_pickup(&carrier, &slots, 3, &[], false, Some(OWNER))
            .unwrap();
        assert_eq!(after[3], carrier.stack);
        assert!(after[0].is_empty());
    }

    #[test]
    fn effective_chest_return_rejects_missing_wrong_and_restricted_components() {
        let component = |slot: &str, allowed: Option<Value>| {
            let mut fields = HashMap::from([("slot".to_owned(), Value::String(slot.to_owned()))]);
            if let Some(allowed) = allowed {
                fields.insert("allowed_entities".into(), allowed);
            }
            fastnbt::to_bytes(&HashMap::from([("value".to_owned(), Value::Compound(fields))]))
                .unwrap()
        };
        assert!(chest_return_allowed(&component("chest", None)));
        assert!(chest_return_allowed(&component(
            "chest",
            Some(Value::List(vec![Value::String("minecraft:player".into())])),
        )));
        assert!(!chest_return_allowed(&component("head", None)));
        assert!(!chest_return_allowed(&component(
            "chest",
            Some(Value::List(vec![Value::String("minecraft:cat".into())])),
        )));
        assert!(!chest_return_allowed(&component(
            "chest",
            Some(Value::String("#example:unknown".into())),
        )));
        assert!(!chest_return_allowed(&[]));
    }

    #[test]
    fn remembered_slot_does_not_bypass_pickup_or_placement_admission() {
        let source = PickupReturn {
            owner: OWNER,
            slot: 20,
        };
        let (mut store, id, slots) = placed(20, Some(source));
        let carrier = store.placed.get(&id).unwrap().clone();
        let before = store.encode().unwrap();
        let mut occupied_hand = slots.clone();
        occupied_hand[3] = stack("minecraft:paper", 1);
        assert!(
            store
                .plan_pickup(&carrier, &occupied_hand, 3, &[], false, Some(OWNER))
                .is_none()
        );
        let mut duplicate = slots.clone();
        duplicate[7] = carrier.stack.clone();
        assert!(
            store
                .plan_pickup(&carrier, &duplicate, 3, &[], false, Some(OWNER))
                .is_none()
        );
        assert!(
            store
                .plan_pickup(&carrier, &slots, 3, &carrier.stack, false, Some(OWNER))
                .is_none()
        );
        assert_eq!(store.encode().unwrap(), before);

        let mut invalid = Store::decode(&before).unwrap();
        invalid.placed.get_mut(&id).unwrap().pickup_return = Some(PickupReturn {
            owner: OWNER,
            slot: 41,
        });
        let malformed = serde_json::to_vec(&invalid).unwrap();
        assert!(Store::decode(&malformed).is_none());
        let raw = store.plan_break(&carrier).unwrap();
        let mut held = slots;
        held[20] = raw;
        let broken = store.encode().unwrap();
        assert!(
            store
                .plan_placement_mode(carrier.clone(), &held, 20, &[], true)
                .is_none()
        );
        let mut mismatched = carrier;
        mismatched.pickup_return = Some(PickupReturn {
            owner: OWNER,
            slot: 19,
        });
        assert!(store.plan_placement(mismatched, &held, 20, &[]).is_none());
        assert_eq!(store.encode().unwrap(), broken);
    }
}
