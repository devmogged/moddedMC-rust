//! Catalogue actions query registered providers on the owner's serial world
//! tick. The held item, player, and exact view still belong to their live world.
use crate::{
    Runtime, apply_action, builder, craft, drawer, picker, remote, search, show_catalogue,
    stack::Stack, topology::Network, within_reach,
};
use moddedmc_api::{
    Player, Pos,
    abi::MAX_STACK_BYTES,
    content::World,
    entities::{self, Entity},
    interaction::PreUseRay,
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
    viewer: String,
    from_remote: bool,
    site: Pos,
    incarnation: u64,
    state: u32,
    tick: u64,
    intent: Intent,
}

enum Intent {
    Open,
    Remote(remote::Remote),
    Search {
        inventory: u64,
        query: String,
    },
    Drawer(drawer::Deferred),
    HeldTool(HeldTool, Tool),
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
    enqueue(player, world, site, None, Intent::Open)
}

pub(crate) fn open_remote(
    player: &Player<'_>,
    world: World<'_>,
    item: remote::Remote,
) -> Option<()> {
    let target = item.target.clone();
    enqueue(
        player,
        world,
        target.pos,
        Some(&target.dimension),
        Intent::Remote(item),
    )
}

pub(crate) fn search(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    item: Option<&remote::Remote>,
    inventory: u64,
    query: &str,
) -> Option<()> {
    enqueue(
        player,
        world,
        site,
        item.map(|item| item.target.dimension.as_str()),
        Intent::Search {
            inventory,
            query: query.to_owned(),
        },
    )
}

pub(crate) fn drawer(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    request: drawer::Deferred,
) -> Option<()> {
    enqueue(player, world, site, None, Intent::Drawer(request))
}

pub(crate) enum Tool {
    Builder(builder::Placement),
    Picker { item: String, sneaking: bool },
}

/// One real main-hand use, borrowed only until the root's next serial tick.
struct HeldTool {
    slot: u32,
    held: Stack,
    target: Pos,
    state: u32,
}

pub(crate) fn tool_needs_tick(viewer: World<'_>, net: &Network) -> bool {
    viewer.dimension_id() == Some(net.root.dimension.as_str())
        && (net.local.missing_link || net.remote.values().any(|side| side.missing_link))
}

pub(crate) fn tool(
    ctx: &PreUseRay<'_>,
    player: &Player<'_>,
    root: Pos,
    held: &Stack,
    state: u32,
    intent: Tool,
) -> Option<()> {
    let (target, _) = ctx.block?;
    let slot = ctx.player.player_selected_slot().filter(|slot| *slot < 9)?;
    enqueue(
        player,
        ctx.world,
        root,
        Some(ctx.world.dimension_id()?),
        Intent::HeldTool(
            HeldTool {
                slot,
                held: held.clone(),
                target,
                state,
            },
            intent,
        ),
    )
}

impl HeldTool {
    fn ready(&self, world: World<'_>, root: Pos, actor: Entity<'_>, player: &Player<'_>) -> bool {
        let Some((dimension, bound)) = picker::binding(&self.held) else {
            return false;
        };
        let Some(current) = actor
            .player_inventory_stack(self.slot)
            .as_deref()
            .and_then(Stack::parse)
        else {
            return false;
        };
        let mut state = [moddedmc_api::content::UNLOADED_STATE];
        world.dimension_id() == Some(dimension.as_str())
            && bound == root
            && actor.player_selected_slot() == Some(self.slot)
            && current.count == self.held.count
            && current.same_item(&self.held)
            && within_reach(player, &dimension, self.target)
            && world.read(&[self.target], &mut state)
            && state[0] == self.state
    }
}

pub(crate) fn action(
    ctx: &Action<'_>,
    site: Pos,
    item: Option<&remote::Remote>,
    click: Option<&GhostClick<'_>>,
) -> Option<()> {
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
        item.map(|item| item.target.dimension.as_str()),
        Intent::Action {
            inventory: ctx.inventory,
            tag: ctx.tag,
            quick_move: ctx.quick_move,
            click,
        },
    )
}

fn enqueue(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    source: Option<&str>,
    intent: Intent,
) -> Option<()> {
    let viewer = world.dimension_id()?;
    let observed =
        crate::topology::with_storage(world, source, |source| source.entity_snapshot(site))??;
    let (id, account) = player.with_entity_context(|_, entity| {
        Some((entity.id(), mobs::require().ok()?.uuid(entity)?))
    })??;
    let mut queue = QUEUE.try_lock().ok()?;
    if matches!(intent, Intent::Open | Intent::Remote(_)) {
        queue.retain(|queued| queued.player != id || queued.account != account);
    }
    if queue.len() >= LIMIT {
        return None;
    }
    queue.push(Request {
        player: id,
        account,
        dimension: source.unwrap_or(viewer).to_owned(),
        viewer: viewer.to_owned(),
        from_remote: source.is_some(),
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
        let source = world;
        let _ = entities.with_entity_uuid(source, request.account, |world, actor| {
            let player = actor.as_player()?;
            if actor.id() != request.player
                || world.dimension_id() != Some(request.viewer.as_str())
                || !matches!(mobs.game_mode(actor), Some(0..=2))
                || (!request.from_remote && !within_reach(&player, &request.viewer, request.site))
            {
                return None;
            }
            let before = source.entity_snapshot(request.site)?;
            if before.incarnation != request.incarnation || before.state != request.state {
                return None;
            }
            let id = crate::blocks::kind(api.content, request.state)?.0.id;
            match &request.intent {
                Intent::Drawer(gesture) if id == drawer::ID => {
                    gesture.run(api, world, request.site, actor)?;
                }
                Intent::HeldTool(observed, tool) if id == "storagenetwork:master" => {
                    if !observed.ready(world, request.site, actor, &player) {
                        return None;
                    }
                    let _guard = crate::OPERATIONS.try_lock().ok()?;
                    let net = crate::receiver::graph(api, world, request.site, true).ok()?;
                    if net.root.pos != request.site || net.root.dimension != request.dimension {
                        return None;
                    }
                    match tool {
                        Tool::Builder(placement) => placement.finish(api, world, &net, &player),
                        Tool::Picker { item, sneaking } => {
                            picker::finish(api, world, &net, &player, item, *sneaking);
                        }
                    }
                }
                Intent::Open if id == "storagenetwork:inventory" => {
                    if !show_catalogue(
                        &player,
                        crate::CatalogueWorlds {
                            viewer: world,
                            source,
                        },
                        request.site,
                        search::Page::default(),
                        None,
                        Some((request.incarnation, request.state)),
                        None,
                    ) {
                        player.action_bar("Connect a root and at least one link cable to a chest");
                    }
                }
                Intent::Remote(remote) if id == "storagenetwork:master" => {
                    if remote.present(&player)
                        && !show_catalogue(
                            &player,
                            crate::CatalogueWorlds {
                                viewer: world,
                                source,
                            },
                            request.site,
                            search::Page::default(),
                            Some(remote.clone()),
                            Some((request.incarnation, request.state)),
                            None,
                        )
                    {
                        player.action_bar("Storage network not found");
                    }
                }
                Intent::Search { inventory, query } if valid_target(id, request.from_remote) => {
                    let (managed, kind) = craft::managed()?;
                    if managed.is_open(world, kind, *inventory) {
                        search::settle_catalogue(world, source, &player, *inventory, query);
                    }
                }
                Intent::Action {
                    inventory,
                    tag,
                    quick_move,
                    click,
                } if valid_target(id, request.from_remote) => {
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
                    apply_action(action, click, Some(source));
                }
                _ => return None,
            }
            Some(())
        });
    }
}

fn valid_target(id: &str, remote: bool) -> bool {
    id == if remote {
        "storagenetwork:master"
    } else {
        "storagenetwork:inventory"
    }
}
