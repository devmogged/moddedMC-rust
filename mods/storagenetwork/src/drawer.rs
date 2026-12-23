//! Direct Drawer item gestures from the released Storage Network 1.13.2.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{
    Player, Pos,
    abi::SOUND_BLOCKS,
    containers,
    content::{EntitySnapshot, World},
    effects,
    entities::Entity,
    interaction::{BlockAttackStart, BlockUseResult, UseBlock},
    mobs,
};

use crate::{
    OPERATIONS, RUNTIME, Runtime, blocks, comparator, filter, graph, inventory, live, stack::Stack,
    terminal_open, topology::Network,
};

struct Target<'w, 'a> {
    world: World<'w>,
    site: Pos,
    view: &'a EntitySnapshot,
    net: &'a Network,
    serial: bool,
}

impl Target<'_, '_> {
    fn needs_serial(&self) -> bool {
        self.net.local.missing_link
            || (containers::require_snapshot_item_plans().is_ok()
                && self.net.remote.values().any(|segment| segment.missing_link))
    }
}

pub(crate) struct Deferred {
    root: crate::receiver::Address,
    root_incarnation: u64,
    imprint: Stack,
    intent: Transfer,
}

enum Transfer {
    Store {
        hand_slot: u8,
        held: Stack,
        bulk: bool,
    },
    Take {
        wanted: u32,
    },
}

impl Deferred {
    fn root_incarnation(world: World<'_>, root: &crate::receiver::Address) -> Option<u64> {
        let here = world.dimension_id()?;
        let dimension = (here != root.dimension).then_some(root.dimension.as_str());
        crate::topology::with_storage(world, dimension, |root_world| {
            Some(root_world.entity_snapshot(root.pos)?.incarnation)
        })?
    }

    fn for_target(target: &Target<'_, '_>, imprint: Stack, intent: Transfer) -> Option<Self> {
        // The gesture runs where the player actually touches the Drawer.
        // Witness the Root in the graph's dimension, never at a local lookalike.
        let root = target.net.root.clone();
        let root_incarnation = Self::root_incarnation(target.world, &root)?;
        Some(Self {
            root,
            root_incarnation,
            imprint,
            intent,
        })
    }

    pub(crate) fn run(
        &self,
        api: Runtime,
        world: World<'_>,
        site: Pos,
        actor: Entity<'_>,
    ) -> Option<()> {
        let _guard = OPERATIONS.try_lock().ok()?;
        let player = actor.as_player()?;
        let (policy, view) = filter::load_snapshot(world, site, ID)?;
        let imprint = policy.patterns.first()?;
        if !imprint.same_item(&self.imprint) {
            return None;
        }
        let net = crate::receiver::graph(api, world, site, true).ok()?;
        if net.root != self.root
            || Self::root_incarnation(world, &net.root)? != self.root_incarnation
        {
            return None;
        }
        let drawer = Target {
            world,
            site,
            view: &view,
            net: &net,
            serial: true,
        };
        match &self.intent {
            Transfer::Store {
                hand_slot,
                held,
                bulk,
            } => {
                let current = Stack::parse(&actor.player_inventory_stack(u32::from(*hand_slot))?)?;
                if (*hand_slot < 9 && actor.player_selected_slot() != Some(u32::from(*hand_slot)))
                    || current.count != held.count
                    || !current.same_item(held)
                {
                    return None;
                }
                store(api, drawer, actor, &player, (*hand_slot, held, *bulk));
            }
            Transfer::Take { wanted } => take(api, drawer, &player, imprint, *wanted),
        }
        Some(())
    }
}

pub(crate) const ID: &str = "storagenetwork:drawer";
const SWING_TICKS: i64 = 6;
const DOUBLE_CLICK_TICKS: i64 = 10;
const FORGET_AFTER: i64 = 200;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GestureKey {
    world: usize,
    site: Pos,
    incarnation: u64,
    player: [u8; 16],
}

static SWINGS: LazyLock<Mutex<HashMap<GestureKey, i64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static RIGHT_CLICKS: LazyLock<Mutex<HashMap<GestureKey, i64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn ready(swings: &mut HashMap<GestureKey, i64>, key: GestureKey, now: i64) -> bool {
    swings.retain(|other, last| {
        other.world != key.world || (0..=FORGET_AFTER).contains(&now.saturating_sub(*last))
    });
    if swings
        .get(&key)
        .is_some_and(|last| now.saturating_sub(*last) < SWING_TICKS)
    {
        return false;
    }
    swings.insert(key, now);
    true
}

fn repeats(clicks: &mut HashMap<GestureKey, i64>, key: GestureKey, now: i64) -> bool {
    clicks.retain(|other, last| {
        other.world != key.world || (0..=FORGET_AFTER).contains(&now.saturating_sub(*last))
    });
    clicks
        .insert(key, now)
        .is_some_and(|last| (0..=DOUBLE_CLICK_TICKS).contains(&now.saturating_sub(last)))
}

fn change_imprint(
    ctx: &UseBlock<'_>,
    view: &EntitySnapshot,
    policy: &filter::Filter,
    imprint: Option<Stack>,
) -> bool {
    if imprint.is_some() || !policy.patterns.is_empty() {
        let mut next = policy.clone();
        next.patterns = imprint.into_iter().collect();
        let Some(replacement) = filter::transaction_replacement(view, ID, policy, &next) else {
            return false;
        };
        if !ctx.world.compare_entity(ctx.position, view, &replacement) {
            return false;
        }
        crate::drawer_front::mark(ctx.world, ctx.position);
    }
    play(
        ctx.world,
        ctx.position,
        "minecraft:block.note_block.bit",
        0.4,
        1.6,
    );
    true
}

pub(crate) fn use_empty(ctx: &UseBlock<'_>) -> BlockUseResult {
    if !ctx.sneaking {
        return if ctx
            .world
            .entity_snapshot(ctx.position)
            .is_some_and(|view| view.state == ctx.state)
        {
            BlockUseResult::Consume
        } else {
            BlockUseResult::Pass
        };
    }
    let Ok(_guard) = OPERATIONS.lock() else {
        return BlockUseResult::Fail;
    };
    let Some((policy, view)) = filter::load_snapshot(ctx.world, ctx.position, ID)
        .filter(|(_, view)| view.state == ctx.state)
    else {
        return BlockUseResult::Pass;
    };
    if change_imprint(ctx, &view, &policy, None) {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    }
}

pub(crate) fn use_held(
    api: Runtime,
    ctx: &UseBlock<'_>,
    entity: Entity<'_>,
    player: &Player<'_>,
) -> BlockUseResult {
    let Some(held) = ctx.stack.read().and_then(|bytes| Stack::parse(&bytes)) else {
        return BlockUseResult::Pass;
    };
    let Ok(_guard) = OPERATIONS.lock() else {
        return BlockUseResult::Fail;
    };
    let Some((policy, view)) = filter::load_snapshot(ctx.world, ctx.position, ID) else {
        return BlockUseResult::Fail;
    };
    if view.state != ctx.state {
        return BlockUseResult::Fail;
    }
    if ctx.sneaking || policy.patterns.is_empty() {
        if !api
            .stacks
            .info(&held.raw)
            .is_some_and(|info| info.max_count > 1)
        {
            if !ctx.sneaking {
                return BlockUseResult::Pass;
            }
            return BlockUseResult::Consume;
        }
        let Some(imprint) = held.with_count(1).and_then(|bytes| Stack::parse(&bytes)) else {
            return BlockUseResult::Fail;
        };
        if !change_imprint(ctx, &view, &policy, Some(imprint)) {
            return BlockUseResult::Fail;
        }
        if ctx.sneaking {
            return BlockUseResult::Consume;
        }
    } else if policy
        .patterns
        .first()
        .is_some_and(|imprint| imprint.id != held.id)
    {
        // The released block does not register an ineligible click.
        return BlockUseResult::Pass;
    }
    let Ok(net) = graph(api, ctx.world, ctx.position) else {
        ctx.action_bar("Connect drawer to a unique root and storage link");
        return BlockUseResult::Consume;
    };
    let Some(hand_slot) = (if ctx.main_hand {
        entity
            .player_selected_slot()
            .and_then(|slot| u8::try_from(slot).ok())
            .filter(|&slot| slot < 9)
    } else {
        Some(40)
    }) else {
        return BlockUseResult::Consume;
    };
    let Some(now) = ctx.world.game_time() else {
        return BlockUseResult::Consume;
    };
    let Ok(mobs) = mobs::require() else {
        return BlockUseResult::Consume;
    };
    let Some(owner) = mobs.uuid(entity) else {
        return BlockUseResult::Consume;
    };
    let key = GestureKey {
        world: ctx.world.id(),
        site: ctx.position,
        incarnation: view.incarnation,
        player: owner,
    };
    let bulk = RIGHT_CLICKS
        .lock()
        .is_ok_and(|mut clicks| repeats(&mut clicks, key, now));
    let Some((fresh, view)) = filter::load_snapshot(ctx.world, ctx.position, ID) else {
        return BlockUseResult::Consume;
    };
    let Some(imprint) = fresh.patterns.first() else {
        return BlockUseResult::Consume;
    };
    let drawer = Target {
        world: ctx.world,
        site: ctx.position,
        view: &view,
        net: &net,
        serial: false,
    };
    if drawer.needs_serial()
        && let Some(request) = Deferred::for_target(
            &drawer,
            imprint.clone(),
            Transfer::Store {
                hand_slot,
                held: held.clone(),
                bulk,
            },
        )
    {
        let _ = terminal_open::drawer(player, ctx.world, ctx.position, request);
    } else {
        store(api, drawer, entity, player, (hand_slot, &held, bulk));
    }
    BlockUseResult::Consume
}

fn store(
    api: Runtime,
    drawer: Target<'_, '_>,
    entity: Entity<'_>,
    player: &Player<'_>,
    (hand_slot, held, bulk): (u8, &Stack, bool),
) {
    let Target {
        world,
        site,
        view,
        net,
        serial,
    } = drawer;
    let store = live(api, world);
    let deposit = |slot, item: &Stack| {
        let commit =
            |destination: World<'_>, credit: inventory::Credit<'_>, moved: &[u8], before| {
                if !world.entity_snapshot(site).is_some_and(|current| {
                    current.state == view.state && current.incarnation == view.incarnation
                }) {
                    return false;
                }
                let Some(source) = item.with_count(before) else {
                    return false;
                };
                api.carried.deposit(
                    destination,
                    player,
                    credit.destination(),
                    moved,
                    (slot, &source),
                )
            };
        if serial {
            inventory::terminal_deposit(&store, net, item, item.count, commit)
        } else {
            inventory::deposit(&store, net, item, item.count, commit)
        }
    };
    let accepted = if bulk {
        // The released gesture scans only the physical main inventory slots.
        // For a synchronous vanilla use, the host lends the actual hand;
        // for a deferred use the original physical hand was compared before entering.
        (0..36)
            .map(|slot| {
                if slot == hand_slot {
                    return deposit(slot, held);
                }
                entity
                    .player_inventory_stack(u32::from(slot))
                    .and_then(|bytes| Stack::parse(&bytes))
                    .filter(|candidate| candidate.id == held.id)
                    .map_or(0, |item| deposit(slot, &item))
            })
            .sum()
    } else {
        deposit(hand_slot, held)
    };
    if accepted != 0 {
        comparator::mark_root(&net.root);
    }
    play_pickup(world, site);
    player.action_bar(&format!("Drawer stored {accepted} items"));
}

fn play_pickup(world: World<'_>, pos: Pos) {
    play(world, pos, "minecraft:entity.item.pickup", 0.25, 1.0);
}

fn play(world: World<'_>, pos: Pos, sound: &str, volume: f32, pitch: f32) {
    if let Ok(effects) = effects::require() {
        effects.play_sound(
            world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ],
            sound,
            SOUND_BLOCKS,
            volume,
            pitch,
        );
    }
}

pub(crate) fn attack(ctx: &BlockAttackStart<'_>) -> bool {
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    if !blocks::kind(api.content, ctx.state).is_some_and(|(block, _)| block.id == ID) {
        return false;
    }
    let (Ok(mobs), Some(player)) = (mobs::require(), ctx.player.as_player()) else {
        return false;
    };
    let Some(mode @ 0..=2) = mobs.game_mode(ctx.player) else {
        return false;
    };
    let Some((policy, view)) = filter::load_snapshot(ctx.world, ctx.position, ID) else {
        return false;
    };
    let Some(imprint) = policy.patterns.first().filter(|_| view.state == ctx.state) else {
        return false;
    };
    // The released Drawer stops creative insta-break only when imprinted.
    // In survival/adventure the gesture does not replace the native mining path.
    let cancel = mode == 1;
    let (Some(owner), Some(now), Ok(_guard)) = (
        mobs.uuid(ctx.player),
        ctx.world.game_time(),
        OPERATIONS.try_lock(),
    ) else {
        return cancel;
    };
    let key = GestureKey {
        world: ctx.world.id(),
        site: ctx.position,
        incarnation: view.incarnation,
        player: owner,
    };
    if !SWINGS
        .lock()
        .is_ok_and(|mut swings| ready(&mut swings, key, now))
    {
        return cancel;
    }
    let Ok(net) = graph(api, ctx.world, ctx.position) else {
        return cancel;
    };
    let Some(info) = api.stacks.info(&imprint.raw) else {
        return cancel;
    };
    let requested = if ctx.sneaking { info.max_count } else { 1 };
    let drawer = Target {
        world: ctx.world,
        site: ctx.position,
        view: &view,
        net: &net,
        serial: false,
    };
    if drawer.needs_serial()
        && let Some(request) = Deferred::for_target(
            &drawer,
            imprint.clone(),
            Transfer::Take { wanted: requested },
        )
    {
        let _ = terminal_open::drawer(&player, ctx.world, ctx.position, request);
    } else {
        take(api, drawer, &player, imprint, requested);
    }
    cancel
}

fn take(
    api: Runtime,
    drawer: Target<'_, '_>,
    player: &Player<'_>,
    imprint: &Stack,
    requested: u32,
) {
    let Target {
        world,
        site,
        view,
        net,
        serial,
    } = drawer;
    let read = if serial {
        inventory::terminal_list
    } else {
        inventory::linked_list
    };
    let Some(entries) = read(&live(api, world), net) else {
        return;
    };
    let mut remaining = requested;
    // The Drawer starts with an item-ID matcher. Each provider then combines
    // only the exact components of its first eligible withdrawal. Preserve
    // those variants across providers instead of rewriting earlier items to
    // the final provider's components as the Java aggregate can do.
    let mut provider = None;
    let mut sample: Option<&crate::stack::Stack> = None;
    for entry in entries.iter().filter(|entry| entry.item.id == imprint.id) {
        let source = (entry.dimension, entry.endpoint);
        if provider != Some(source) {
            provider = Some(source);
            sample = None;
        }
        if sample.is_some_and(|first| !entry.item.same_item(first)) {
            continue;
        }
        if remaining == 0
            || !world.entity_snapshot(site).is_some_and(|live| {
                live.state == view.state
                    && live.incarnation == view.incarnation
                    && live.nbt == view.nbt
            })
        {
            break;
        }
        let delivered = if serial {
            inventory::deliver_terminal_entry(api, world, player, entry, remaining)
        } else {
            inventory::deliver_entry(api, world, player, entry, remaining)
        };
        if delivered != 0 {
            sample.get_or_insert(&entry.item);
            remaining = remaining.saturating_sub(delivered);
            comparator::mark_root(&net.root);
        }
    }
    if remaining < requested {
        play_pickup(world, site);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooldown_is_per_player_and_actual_drawer_incarnation() {
        let first = GestureKey {
            world: 1,
            site: Pos::default(),
            incarnation: 3,
            player: [1; 16],
        };
        let second = GestureKey {
            player: [2; 16],
            ..first
        };
        let replacement = GestureKey {
            incarnation: 4,
            ..first
        };
        let mut ticks = HashMap::new();
        assert!(ready(&mut ticks, first, 10));
        assert!(!ready(&mut ticks, first, 15));
        assert!(ready(&mut ticks, second, 15));
        assert!(ready(&mut ticks, replacement, 15));
        assert!(ready(&mut ticks, first, 16));
        assert!(ready(&mut ticks, first, 217));
        assert_eq!(ticks.len(), 1);
    }

    #[test]
    fn eligible_clicks_arm_separately_for_owner_drawer_and_save() {
        let key = GestureKey {
            world: 1,
            site: Pos::default(),
            incarnation: 3,
            player: [1; 16],
        };
        let mut clicks = HashMap::new();
        assert!(!repeats(&mut clicks, key, 1));
        assert!(!repeats(&mut clicks, key, 12));
        assert!(!repeats(
            &mut clicks,
            GestureKey {
                player: [2; 16],
                ..key
            },
            13
        ));
        assert!(!repeats(
            &mut clicks,
            GestureKey {
                incarnation: 4,
                ..key
            },
            13
        ));
        assert!(!repeats(&mut clicks, GestureKey { world: 2, ..key }, 13));
        assert!(repeats(&mut clicks, key, 22));
        assert!(repeats(&mut clicks, key, 22));
        assert!(!repeats(&mut clicks, key, 1));
    }
}
