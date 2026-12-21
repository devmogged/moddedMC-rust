//! A physical catalogue queries registered neighbors from this mod's serial
//! world tick. Borrow no packet pointers and recheck the same player and view.
use crate::{Runtime, apply_action, craft, drawer, search, show_catalogue, within_reach};
use moddedmc_api::{
    Player, Pos,
    abi::MAX_STACK_BYTES,
    content::World,
    entities,
    inventory_menu::{Action, GhostClick, GhostClickKind},
    mobs,
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

struct Request {
    player: i32,
    account: [u8; 16],
    dimension: String,
    site: Pos,
    incarnation: u64,
    state: u32,
    tick: u64,
    intent: Intent,
}

enum Intent {
    Open,
    Drawer(drawer::Deferred),
    Action {
        inventory: u64,
        tag: u64,
        quick_move: bool,
        click: Option<Click>,
    },
}

struct Click {
    kind: GhostClickKind,
    slot: Option<usize>,
    player_slot: Option<usize>,
    button: i32,
    stack: Option<Vec<u8>>,
    cursor: Option<Vec<u8>>,
}

const LIMIT: usize = 64;
const MAX_AGE: u64 = 4;
static QUEUE: Mutex<Vec<Request>> = Mutex::new(Vec::new());
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn open(player: &Player<'_>, world: World<'_>, site: Pos) -> Option<()> {
    enqueue(player, world, site, Intent::Open)
}

pub(crate) fn drawer(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    request: drawer::Deferred,
) -> Option<()> {
    enqueue(player, world, site, Intent::Drawer(request))
}

pub(crate) fn action(ctx: &Action<'_>, site: Pos, click: Option<&GhostClick<'_>>) -> Option<()> {
    let click = match click {
        None => None,
        Some(click) => {
            if click.stack.is_some_and(|raw| raw.len() > MAX_STACK_BYTES)
                || click.cursor.is_some_and(|raw| raw.len() > MAX_STACK_BYTES)
            {
                return None;
            }
            Some(Click {
                kind: click.kind,
                slot: click.slot,
                player_slot: click.player_slot,
                button: click.button,
                stack: click.stack.map(<[u8]>::to_vec),
                cursor: click.cursor.map(<[u8]>::to_vec),
            })
        }
    };
    enqueue(
        &ctx.player,
        ctx.world,
        site,
        Intent::Action {
            inventory: ctx.inventory,
            tag: ctx.tag,
            quick_move: ctx.quick_move,
            click,
        },
    )
}

fn enqueue(player: &Player<'_>, world: World<'_>, site: Pos, intent: Intent) -> Option<()> {
    let observed = world.entity_snapshot(site)?;
    let (id, account) = player.with_entity_context(|_, entity| {
        Some((entity.id(), mobs::require().ok()?.uuid(entity)?))
    })??;
    let dimension = world.dimension_id()?;
    let mut queue = QUEUE.try_lock().ok()?;
    if matches!(intent, Intent::Open) {
        queue.retain(|queued| queued.player != id || queued.account != account);
    }
    if queue.len() >= LIMIT {
        return None;
    }
    queue.push(Request {
        player: id,
        account,
        dimension: dimension.to_owned(),
        site,
        incarnation: observed.incarnation,
        state: observed.state,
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
    let requests: Vec<_> = {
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
    for request in requests {
        let _ = entities.with_entity(world, request.player, |actor| {
            let player = actor.as_player()?;
            if mobs.uuid(actor) != Some(request.account)
                || !matches!(mobs.game_mode(actor), Some(0..=2))
                || !within_reach(&player, dimension, request.site)
            {
                return None;
            }
            let before = world.entity_snapshot(request.site)?;
            if before.incarnation != request.incarnation || before.state != request.state {
                return None;
            }
            let id = crate::blocks::kind(api.content, request.state)?.0.id;
            match &request.intent {
                Intent::Drawer(gesture) if id == drawer::ID => {
                    gesture.run(api, world, request.site, actor)?;
                }
                Intent::Open if id == "storagenetwork:inventory" => {
                    if !show_catalogue(
                        &player,
                        world,
                        request.site,
                        search::Page::default(),
                        None,
                        Some((request.incarnation, request.state)),
                        None,
                    ) {
                        player.action_bar("Connect a root and at least one link cable to a chest");
                    }
                }
                Intent::Action {
                    inventory,
                    tag,
                    quick_move,
                    click,
                } if id == "storagenetwork:inventory" => {
                    let (managed, kind) = craft::managed()?;
                    if !managed.is_open(world, kind, *inventory) {
                        return None;
                    }
                    let action = Action {
                        player,
                        world,
                        inventory: *inventory,
                        tag: *tag,
                        quick_move: *quick_move,
                    };
                    let click = click.as_ref().map(|saved| GhostClick {
                        player: action.player,
                        world,
                        inventory: *inventory,
                        context: &[],
                        kind: saved.kind,
                        slot: saved.slot,
                        player_slot: saved.player_slot,
                        button: saved.button,
                        drag_slots: 0,
                        stack: saved.stack.as_deref(),
                        cursor: saved.cursor.as_deref(),
                    });
                    apply_action(action, click, true);
                }
                _ => return None,
            }
            Some(())
        });
    }
}
