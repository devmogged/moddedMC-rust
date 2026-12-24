//! A Grid using distant registered storage obtains its pure sided quotes in a
//! real, same-save serial callback. The live menu and player are rechecked.
use crate::{Opened, Runtime, ViewMode, bridge, graph, show_view, within_reach};
use moddedmc_api::{
    Player, Pos,
    abi::MAX_STACK_BYTES,
    containers,
    content::World,
    entities,
    inventory_menu::{Action, GhostClick, GhostClickKind},
    mobs,
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

static QUEUE: Mutex<Vec<Request>> = Mutex::new(Vec::new());
static ACTIVE: AtomicBool = AtomicBool::new(false);
const LIMIT: usize = 64;
const MAX_AGE: u64 = 4;

struct Request {
    entity: i32,
    player: [u8; 16],
    dimension: String,
    site: Pos,
    incarnation: u64,
    state: u32,
    tick: u64,
    intent: Intent,
}

enum Intent {
    Open(usize),
    Search(u64, String),
    Control(u64, u64, bool),
    Click(u64, Click),
}

struct Click {
    kind: GhostClickKind,
    slot: Option<usize>,
    player_slot: Option<usize>,
    button: i32,
    stack: Option<Vec<u8>>,
    cursor: Option<Vec<u8>>,
}

/// Registered local neighbors require the actual owner's serial content
/// callback, just as explicitly opted-in foreign views do. Native block
/// inventories keep the ordinary immediate Grid path.
pub(super) fn local_registered(world: World<'_>, net: &crate::network::Network) -> bool {
    crate::transfer::external_connections(world, net)
        .iter()
        .any(|(target, policy)| {
            (policy.can_extract || policy.can_insert) && world.entity_snapshot(target.pos).is_some()
        })
}

pub(crate) fn requires_open(api: Runtime, world: World<'_>, site: Pos) -> bool {
    let Ok(net) = graph(api, world, site) else {
        return false;
    };
    local_registered(world, &net)
        || (containers::require_snapshot_item_plans().is_ok()
            && bridge::outbound_grid_stock(api, world, &net)
                .is_some_and(|stock| stock.needs_registered_view()))
}

pub(crate) fn open(player: &Player<'_>, world: World<'_>, site: Pos, page: usize) -> bool {
    enqueue(player, world, site, Intent::Open(page)).is_some()
}

pub(crate) fn search(player: &Player<'_>, world: World<'_>, site: Pos, id: u64, text: &str) {
    if text.len() <= 1024 {
        let _ = enqueue(player, world, site, Intent::Search(id, text.to_owned()));
    }
}

pub(crate) fn action(ctx: &Action<'_>, site: Pos) {
    let _ = enqueue(
        &ctx.player,
        ctx.world,
        site,
        Intent::Control(ctx.inventory, ctx.tag, ctx.quick_move),
    );
}

pub(crate) fn click(ctx: &GhostClick<'_>, site: Pos) {
    if ctx.kind == GhostClickKind::Drag
        || ctx.stack.is_some_and(|raw| raw.len() > MAX_STACK_BYTES)
        || ctx.cursor.is_some_and(|raw| raw.len() > MAX_STACK_BYTES)
    {
        return;
    }
    let _ = enqueue(
        &ctx.player,
        ctx.world,
        site,
        Intent::Click(
            ctx.inventory,
            Click {
                kind: ctx.kind,
                slot: ctx.slot,
                player_slot: ctx.player_slot,
                button: ctx.button,
                stack: ctx.stack.map(<[u8]>::to_vec),
                cursor: ctx.cursor.map(<[u8]>::to_vec),
            },
        ),
    );
}

fn enqueue(player: &Player<'_>, world: World<'_>, site: Pos, intent: Intent) -> Option<()> {
    let dimension = world.dimension_id()?;
    let before = world.entity_snapshot(site)?;
    let (entity, uuid) = player.with_entity_context(|_, entity| {
        Some((entity.id(), mobs::require().ok()?.uuid(entity)?))
    })??;
    let mut queue = QUEUE.try_lock().ok()?;
    if matches!(intent, Intent::Open(_)) {
        queue.retain(|request| request.player != uuid);
    }
    if queue.len() >= LIMIT {
        return None;
    }
    queue.push(Request {
        entity,
        player: uuid,
        dimension: dimension.to_owned(),
        site,
        incarnation: before.incarnation,
        state: before.state,
        tick: moddedmc_api::tick_count(),
        intent,
    });
    ACTIVE.store(true, Ordering::Release);
    Some(())
}

pub(crate) fn tick(api: Runtime, world: World<'_>, now: u64) {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let (Some(dimension), Ok(entities), Ok(mobs)) =
        (world.dimension_id(), entities::require(), mobs::require())
    else {
        return;
    };
    let ready: Vec<_> = {
        let Ok(mut queue) = QUEUE.try_lock() else {
            return;
        };
        queue.retain(|request| now.saturating_sub(request.tick) <= MAX_AGE);
        let ready = queue
            .extract_if(.., |request| request.dimension == dimension)
            .collect();
        ACTIVE.store(!queue.is_empty(), Ordering::Release);
        ready
    };
    for request in ready {
        let _ = entities.with_entity_uuid(world, request.player, |viewer, actor| {
            let player = actor.as_player()?;
            if actor.id() != request.entity
                || viewer.dimension_id() != Some(dimension)
                || !within_reach(&player, dimension, request.site)
                || !matches!(mobs.game_mode(actor), Some(0..=2))
            {
                return None;
            }
            let block = viewer.entity_snapshot(request.site)?;
            if block.incarnation != request.incarnation
                || !crate::blocks::same_view_state(api.content, request.state, block.state)
            {
                return None;
            }
            let open = |id| api.managed.is_open(viewer, api.matrix_kind, id);
            match request.intent {
                Intent::Open(page) => {
                    if !show_view(
                        &player,
                        viewer,
                        request.site,
                        page,
                        Opened::AtBlock,
                        ViewMode::Overview,
                    ) {
                        player.action_bar("Grid unavailable: exactly one controller is required");
                    }
                }
                Intent::Search(id, text) if open(id) => {
                    let _guard = crate::OPERATIONS.lock().ok()?;
                    super::refresh(api, viewer, &player, id, &text);
                }
                Intent::Control(id, tag, quick_move) if open(id) => {
                    crate::apply_action(Action::click(player, viewer, id, tag, quick_move), true);
                }
                Intent::Click(id, click) if open(id) => {
                    super::clicks::dispatch(
                        GhostClick {
                            player,
                            world: viewer,
                            inventory: id,
                            context: &id.to_le_bytes(),
                            kind: click.kind,
                            slot: click.slot,
                            player_slot: click.player_slot,
                            button: click.button,
                            drag_slots: 0,
                            stack: click.stack.as_deref(),
                            cursor: click.cursor.as_deref(),
                        },
                        true,
                    );
                }
                _ => {}
            }
            Some(())
        });
    }
}
