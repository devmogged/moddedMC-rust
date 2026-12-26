//! Directional, paid Minecart Coupling graph. Adjacent carts may be unloaded,
//! but a missing neighbor never becomes permission to join through the gap.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    abi::ENTITY_ALIVE,
    content::World,
    entities::{self, Entity, EntityChange, SET_MOTION},
    mobs,
    native_minecarts::{self, CartClick, Minecarts},
    player_transactions::{self, ArchiveTransfers, DurableOverflowGive, SlotEdit, Transactions},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};

mod physics;
mod visual;

type CartId = [u8; 16];
const MAX_WALK: usize = 1_000;
const ITEM: &str = "create:minecart_coupling";

struct Registered {
    save: SavedData,
    rails: Minecarts,
    key: Key,
    take: Transactions,
    give: DurableOverflowGive,
    checked: Option<ArchiveTransfers>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Selection {
    world: usize,
    cart: CartId,
}

static REGISTERED: OnceLock<Registered> = OnceLock::new();
#[derive(Default)]
struct ClickState {
    selections: HashMap<CartId, Selection>,
    // A successful actual pre-destroy remains excluded until native retirement.
    retiring: HashMap<(usize, CartId), u8>,
}
impl ClickState {
    /// An ordinary repeat click on the same cart keeps the first endpoint selected.
    /// Only a distinct second endpoint in the same world consumes that selection.
    fn select(&mut self, player: CartId, endpoint: Selection) -> Option<Selection> {
        let first = self.selections.remove(&player).filter(|first| {
            first.world == endpoint.world && first.cart != endpoint.cart
        });
        if first.is_none() {
            self.selections.insert(player, endpoint);
        }
        first
    }
}

static SELECTIONS: Mutex<Option<ClickState>> = Mutex::new(None);
static HAS_SELECTIONS: AtomicBool = AtomicBool::new(false);
static HAS_RETIRING: AtomicBool = AtomicBool::new(false);
type ActiveWorlds = HashMap<usize, (u64, Arc<[Link]>)>;
static ACTIVE: Mutex<Option<ActiveWorlds>> = Mutex::new(None);
static REVISION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Ok(rails) = native_minecarts::require() else {
        return Ok(());
    };
    if !rails.supports_cart_clicks() {
        return Ok(());
    }
    let Ok(save) = saved_data::require() else {
        return Ok(());
    };
    let Ok(take) = player_transactions::require() else {
        return Ok(());
    };
    let Ok(give) = player_transactions::require_durable_overflow_give() else {
        return Ok(());
    };
    if take.require_archive_compare().is_err() {
        return Ok(());
    }
    let checked = if rails.supports_coupling_removal() {
        player_transactions::require_archive_transfers().ok()
    } else {
        None
    };
    let key = save.register(reg, "minecart_couplings")?;
    rails.on_cart_click(reg, ITEM, crate::WRENCH, key, cart_click)?;
    if checked.is_some() {
        rails.register_coupling_removal(reg, key, ordinary_removal)?;
    }
    REGISTERED
        .set(Registered {
            save,
            rails,
            key,
            take,
            give,
            checked,
        })
        .map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) fn max_length() -> i32 {
    crate::server_settings::contraption_limits().coupling_length
}

fn read(world: World<'_>, reg: &Registered) -> Option<(Option<Vec<u8>>, Couplings)> {
    // Preserve the existing click path on older Hosts; only the optional
    // destruction suffix requires checked, unavailable-vs-absent reads.
    let bytes = if let Some(checked) = reg.checked {
        checked.read(world, reg.key)?
    } else {
        reg.save.read(&world, reg.key)
    };
    let graph = match bytes.as_deref() {
        Some(bytes) => fastnbt::from_bytes(bytes).ok()?,
        None => Couplings::default(),
    };
    Some((bytes, graph))
}

fn status(player: Entity<'_>, suffix: &str, english: &str) {
    let Some(player) = player.as_player() else {
        return;
    };
    let component = serde_json::json!({
        "translate": format!("create.minecart_coupling.{suffix}"),
        "fallback": english,
    });
    if !moddedmc_api::lifecycle::require()
        .is_ok_and(|chat| chat.send_component(player, &component.to_string(), true))
    {
        player.action_bar(english);
    }
}

fn live_cart(cart: Entity<'_>) -> bool {
    cart.flags() & ENTITY_ALIVE != 0
        && matches!(
            cart.registry_id(),
            "minecraft:minecart"
                | "minecraft:chest_minecart"
                | "minecraft:furnace_minecart"
                | "minecraft:hopper_minecart"
                | "minecraft:tnt_minecart"
                | "minecraft:spawner_minecart"
                | "minecraft:command_block_minecart"
        )
}

fn link_position(world: World<'_>, id: CartId) -> Option<[f64; 3]> {
    entities::require()
        .ok()?
        .with_entity_uuid(world, id, |actual, cart| {
            if actual.id() != world.id() || !live_cart(cart) {
                return None;
            }
            Some(cart.view()?.position)
        })?
}

pub(crate) fn can_mount_pair(world: World<'_>, a: CartId, b: CartId, length: f64) -> bool {
    let Some(reg) = REGISTERED.get() else {
        return false;
    };
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    let Some((_, mut graph)) = read(world, reg) else {
        return false;
    };
    graph.observe_structures(world, dimension);
    graph
        .join(dimension, a, b, length as i32, max_length(), |id| {
            link_position(world, id).is_some()
        })
        .is_ok()
}

fn buy_link(
    reg: &Registered,
    click: CartClick<'_>,
    dimension: &str,
    first: CartId,
    second: CartId,
) -> Option<()> {
    let target = click.cart.view()?.position;
    let Some(from) = link_position(click.world, first) else {
        JoinError::MissingNeighbor.notify(click.player);
        return None;
    };
    let length = from
        .into_iter()
        .zip(target)
        .map(|(a, b)| (a - b) * (a - b))
        .sum::<f64>()
        .sqrt();
    if !length.is_finite() {
        return None;
    }
    let (before, mut graph) = read(click.world, reg)?;
    graph.observe_structures(click.world, dimension);
    if let Err(reason) = graph.join(
        dimension,
        first,
        second,
        (length as i32).max(2),
        max_length(),
        |cart| link_position(click.world, cart).is_some(),
    ) {
        reason.notify(click.player);
        return None;
    }
    graph.links.retain(|link| !link.structure);
    let after = fastnbt::to_bytes(&graph).ok()?;
    if click.creative {
        return (reg.save.commit(&click.world, reg.key, &after) == Some(true)).then_some(());
    }
    // The released coupling packet checks the main hand before the other
    // hand. Use the live slot preimage, not the click's item count.
    let (slot, held, replacement) = [
        click.player.player_selected_slot().unwrap_or(click.slot),
        40,
    ]
    .into_iter()
    .find_map(|slot| {
        let held = click.player.player_inventory_stack(slot)?;
        let item = fastnbt::from_bytes::<Value>(&held).ok()?;
        let count = crate::belt_inventory::count(&item);
        if crate::processing_recipes::item_id(&item) != Some(ITEM) || count <= 0 {
            return None;
        }
        let after = if count == 1 {
            Vec::new()
        } else {
            fastnbt::to_bytes(&crate::belt_inventory::with_count(&item, count - 1)).ok()?
        };
        Some((slot, held, after))
    })?;
    reg.take
        .compare_archive(
            click.world,
            click.player,
            &[SlotEdit {
                slot,
                expected: &held,
                replacement: &replacement,
            }],
            reg.key,
            before.as_deref(),
            &after,
        )
        .then_some(())
}

fn wrench_links(reg: &Registered, click: CartClick<'_>, dimension: &str, cart: CartId) -> bool {
    let Some((Some(before), mut graph)) = read(click.world, reg) else {
        return false;
    };
    match graph.release(dimension, cart) {
        Some(0) => false,
        None => true,
        Some(count) => {
            let changed = fastnbt::to_bytes(&graph).is_ok_and(|after| {
                if click.creative {
                    return reg.save.commit(&click.world, reg.key, &after) == Some(true);
                }
                fastnbt::to_bytes(&HashMap::from([
                    ("id", Value::String(ITEM.to_owned())),
                    ("count", Value::Int(i32::from(count))),
                ]))
                .is_ok_and(|stack| {
                    reg.give.give_archive(
                        click.world,
                        click.player,
                        &stack,
                        reg.key,
                        &before,
                        &after,
                    )
                })
            });
            if changed {
                REVISION.fetch_add(1, Ordering::Release);
                status(
                    click.player,
                    "removed",
                    "Removed all couplings from minecart",
                );
            }
            true
        }
    }
}

fn cart_click(click: CartClick<'_>) -> bool {
    let Some(reg) = REGISTERED.get() else {
        return false;
    };
    let Some(dimension) = click.world.dimension_id() else {
        return false;
    };
    let Ok(mobs) = mobs::require() else {
        return false;
    };
    let (Some(clicked), Some(player)) = (mobs.uuid(click.cart), mobs.uuid(click.player)) else {
        return false;
    };
    if !live_cart(click.cart) {
        return false;
    }
    // Serialize this mod's rare selection/payment/release decisions, not rail
    // ticks. Same-archive owner competes with the real player slot CAS.
    let mut selection = SELECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let selection = selection.get_or_insert_with(ClickState::default);
    let world = click.world.id();
    if selection.retiring.contains_key(&(world, clicked)) {
        return true;
    }
    if click.item == crate::WRENCH {
        let structure =
            crate::cart_assembler_mounted::request_structural_release(click.world, clicked);
        return wrench_links(reg, click, dimension, clicked) || structure;
    }
    if click.item != ITEM {
        return false;
    }
    // The released tool refuses a fully coupled clicked target before its
    // selection handler runs. Keep the actual first endpoint in that case.
    let Some((_, mut graph)) = read(click.world, reg) else {
        return true;
    };
    graph.observe_structures(click.world, dimension);
    if graph.neighbors(dimension, clicked).count() >= 2 {
        JoinError::Full.notify(click.player);
        return true;
    }
    let first = selection.select(player, Selection { world, cart: clicked });
    HAS_SELECTIONS.store(!selection.selections.is_empty(), Ordering::Release);
    if let Some(first) = first {
        if selection.retiring.contains_key(&(world, first.cart)) {
            JoinError::MissingNeighbor.notify(click.player);
            return true;
        }
        if buy_link(reg, click, dimension, first.cart, clicked).is_some() {
            REVISION.fetch_add(1, Ordering::Release);
        }
    }
    true
}

fn ordinary_removal(world: World<'_>, cart: Entity<'_>) -> bool {
    let Some(reg) = REGISTERED.get() else {
        return false;
    };
    let (Ok(mobs), Some(dimension), Some(checked)) =
        (mobs::require(), world.dimension_id(), reg.checked)
    else {
        return false;
    };
    let Some(id) = mobs.uuid(cart) else {
        return false;
    };
    let world_id = world.id();
    // Serialize with the real paid click and Wrench path. Native kill follows
    // immediately on success; do not admit a new paid link in that gap.
    let mut selection = SELECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let selection = selection.get_or_insert_with(ClickState::default);
    if selection.retiring.contains_key(&(world_id, id)) {
        return false;
    }
    let Some(before) = checked.read(world, reg.key) else {
        return false;
    };
    if let Some(before) = before.as_deref() {
        // Malformed or unsupported old records must not make an ordinary cart
        // permanently indestructible. They receive no newly authorized output.
        if let Ok(graph) = fastnbt::from_bytes::<Couplings>(before) {
            let mut peers = Vec::new();
            for link in &graph.links {
                let Some(peer) = link.neighbor(dimension, id) else {
                    continue;
                };
                if link.structure || peer == id || peers.contains(&peer) || peers.len() >= 2 {
                    peers.clear();
                    break;
                }
                peers.push(peer);
            }
            if !peers.is_empty() {
                let Some(replacements) = link_subsets(&graph, dimension, id, &peers) else {
                    return false;
                };
                let Some(mask) = reg.rails.settle_coupling_removal(
                    world,
                    cart,
                    &peers,
                    reg.key,
                    before,
                    replacements.each_ref().map(Vec::as_slice),
                ) else {
                    return false;
                };
                if mask != 0 {
                    REVISION.fetch_add(1, Ordering::Release);
                }
            }
        }
    }
    selection.retiring.insert((world_id, id), 0);
    HAS_RETIRING.store(true, Ordering::Release);
    selection
        .selections
        .retain(|_, selected| selected.world != world_id || selected.cart != id);
    HAS_SELECTIONS.store(!selection.selections.is_empty(), Ordering::Release);
    true
}

fn link_subsets(
    graph: &Couplings,
    dimension: &str,
    id: CartId,
    peers: &[CartId],
) -> Option<[Vec<u8>; 3]> {
    if !(1..=2).contains(&peers.len()) || (peers.len() == 2 && peers[0] == peers[1]) {
        return None;
    }
    let mut replacements: [Vec<u8>; 3] = std::array::from_fn(|_| Vec::new());
    for (index, image) in replacements
        .iter_mut()
        .take((1_usize << peers.len()) - 1)
        .enumerate()
    {
        let mask = index + 1;
        let links = graph
            .links
            .iter()
            .filter(|link| {
                let Some(peer) = link.neighbor(dimension, id) else {
                    return true;
                };
                peers
                    .iter()
                    .position(|candidate| *candidate == peer)
                    .is_none_or(|index| mask & (1_usize << index) == 0)
            })
            .cloned()
            .collect();
        *image = fastnbt::to_bytes(&Couplings { links }).ok()?;
    }
    Some(replacements)
}

fn holds_coupling(player: Entity<'_>) -> bool {
    player.as_player().is_some()
        && (player.player_selected_slot().is_some_and(|slot| {
            player.player_inventory_item(slot).as_deref() == Some(ITEM)
        }) || player.player_inventory_item(40).as_deref() == Some(ITEM))
}

fn maintain_click_state(world: World<'_>) {
    if !HAS_RETIRING.load(Ordering::Acquire) && !HAS_SELECTIONS.load(Ordering::Acquire) {
        return;
    }
    let Ok(entities) = entities::require() else {
        return;
    };
    let mut selection = SELECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(selection) = selection.as_mut() {
        // Selection is transient. A world/player that no longer contains the
        // actor, an unavailable selected cart, or putting away both coupling
        // hands cannot authorize a later paid click from the old endpoint.
        selection.selections.retain(|player, selected| {
            if selected.world != world.id() {
                return true;
            }
            entities.with_entity_uuid(world, *player, |actual, actor| {
                actual.id() == world.id() && holds_coupling(actor)
            }) == Some(true)
                && entities.with_entity_uuid(world, selected.cart, |actual, cart| {
                    actual.id() == world.id() && live_cart(cart)
                }) == Some(true)
        });
        HAS_SELECTIONS.store(!selection.selections.is_empty(), Ordering::Release);
        selection.retiring.retain(|(world_id, id), misses| {
            if *world_id != world.id() {
                return true;
            }
            match entities.with_entity_uuid(world, *id, |actual, cart| {
                actual.id() == world.id() && live_cart(cart)
            }) {
                Some(true) => {
                    *misses = 0;
                    true
                }
                Some(false) => false,
                None => {
                    // This is only a bounded transient exclusion around the
                    // immediate native death, not a durable absence witness.
                    *misses = misses.saturating_add(1);
                    *misses < 2
                }
            }
        });
        if selection.retiring.is_empty() {
            HAS_RETIRING.store(false, Ordering::Release);
        }
    }
}

fn active(world: World<'_>, reg: &Registered) -> Option<Arc<[Link]>> {
    let revision = REVISION.load(Ordering::Acquire);
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let worlds = active.get_or_insert_with(HashMap::new);
    if let Some((prior, links)) = worlds.get(&world.id())
        && *prior == revision
    {
        return Some(Arc::clone(links));
    }
    let dimension = world.dimension_id()?;
    let (_, saved) = read(world, reg)?;
    let links: Arc<[Link]> = saved
        .links
        .into_iter()
        .filter(|link| link.dimension == dimension)
        .collect::<Vec<_>>()
        .into();
    worlds.insert(world.id(), (revision, Arc::clone(&links)));
    Some(links)
}

fn frame(world: World<'_>, reg: &Registered, cart: Entity<'_>) -> Option<physics::CartFrame> {
    let physical = reg.rails.coupled_cart(world, cart, reg.key)?;
    let view = cart.view()?;
    Some(physics::CartFrame {
        position: view.position,
        motion: view.motion,
        axis: (physical.rail_axis != [0.0; 3]).then_some(physical.rail_axis),
        speed: physical.speed,
        movable: !physical.has_furnace_push,
    })
}

fn tick_pair(world: World<'_>, reg: &Registered, carts: [Entity<'_>; 2], length: f64) {
    let (Some(left), Some(right)) = (frame(world, reg, carts[0]), frame(world, reg, carts[1]))
    else {
        return;
    };
    for (cart, motion) in carts.into_iter().zip(physics::soft([left, right], length)) {
        if cart.view().is_some_and(|old| old.motion != motion) {
            cart.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..EntityChange::default()
            });
        }
    }
    let order = if !right.movable && left.movable {
        [1, 0, 1]
    } else {
        [0, 1, 0]
    };
    let mut first = true;
    for index in order {
        let cart = carts[index];
        let (Some(me), Some(other)) =
            (frame(world, reg, cart), frame(world, reg, carts[1 - index]))
        else {
            return;
        };
        let step = physics::hard(me, other, length, first);
        if step != [0.0; 3] && reg.rails.move_coupled_cart(world, cart, reg.key, step) {
            first = false;
            if me.axis.is_none()
                && let Some(view) = cart.view()
            {
                cart.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: view.motion.map(|value| value * f64::from(0.95_f32)),
                    ..EntityChange::default()
                });
            }
        }
    }
}

/// A structural pair is projected from the mounted cargo's single save owner.
pub(crate) fn tick_structure(world: World<'_>, carts: [Entity<'_>; 2], length: f64) {
    if let Some(reg) = REGISTERED.get() {
        tick_pair(world, reg, carts, length);
    }
}

pub(crate) fn tick(world: World<'_>) {
    maintain_click_state(world);
    let Some(reg) = REGISTERED.get() else {
        visual::retain(world, &HashSet::new());
        return;
    };
    let Some(links) = active(world, reg) else {
        visual::retain(world, &HashSet::new());
        return;
    };
    if links.is_empty() {
        visual::retain(world, &HashSet::new());
        return;
    }
    let Ok(entities) = entities::require() else {
        visual::retain(world, &HashSet::new());
        return;
    };
    let mut visible = HashSet::new();
    for link in links.iter() {
        entities.with_entity_uuid(world, link.first, |first_world, first| {
            if first_world.id() != world.id() || !live_cart(first) {
                return;
            }
            entities.with_entity_uuid(first_world, link.second, |second_world, second| {
                if second_world.id() == world.id() && live_cart(second) {
                    tick_pair(second_world, reg, [first, second], f64::from(link.length));
                    if !link.structure && visual::show(second_world, link, [first, second]) {
                        visible.insert((link.first, link.second));
                    }
                }
            });
        });
    }
    visual::retain(world, &visible);
}

#[derive(Clone, Deserialize, Serialize)]
struct Link {
    dimension: String,
    #[serde(with = "crate::cart_assembler_mounted::cart_uuid")]
    first: CartId,
    #[serde(with = "crate::cart_assembler_mounted::cart_uuid")]
    second: CartId,
    length: i32,
    structure: bool,
}

impl Link {
    fn neighbor(&self, dimension: &str, cart: CartId) -> Option<CartId> {
        if self.dimension != dimension {
            return None;
        }
        if self.first == cart {
            Some(self.second)
        } else if self.second == cart {
            Some(self.first)
        } else {
            None
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
struct Couplings {
    links: Vec<Link>,
}

#[derive(Debug, PartialEq, Eq)]
enum JoinError {
    SameChain,
    Full,
    MissingNeighbor,
    TooFar,
}

impl JoinError {
    fn notify(self, player: Entity<'_>) {
        let (suffix, english) = match self {
            Self::SameChain => ("no_loops", "Couplings cannot form a loop"),
            Self::Full => (
                "two_couplings_max",
                "Minecarts cannot have more than two couplings each",
            ),
            Self::MissingNeighbor => (
                "unloaded",
                "Parts of your train seem to be in unloaded chunks",
            ),
            Self::TooFar => ("too_far", "Minecarts are too far apart"),
        };
        status(player, suffix, english);
    }
}

impl Couplings {
    fn observe_structures(&mut self, world: World<'_>, dimension: &str) {
        self.links.extend(
            crate::cart_assembler_mounted::structural_connections(world)
                .into_iter()
                .map(|(first, second, length)| Link {
                    dimension: dimension.to_owned(),
                    first,
                    second,
                    length,
                    structure: true,
                }),
        );
    }

    fn neighbors(&self, dimension: &str, id: CartId) -> impl Iterator<Item = CartId> {
        self.links
            .iter()
            .filter_map(move |link| link.neighbor(dimension, id))
    }

    fn join(
        &mut self,
        dimension: &str,
        first: CartId,
        second: CartId,
        length: i32,
        maximum: i32,
        available: impl Fn(CartId) -> bool,
    ) -> Result<(), JoinError> {
        if length < 2 || length > maximum {
            return Err(JoinError::TooFar);
        }
        if first == second {
            return Err(JoinError::SameChain);
        }
        if self.neighbors(dimension, first).count() >= 2
            || self.neighbors(dimension, second).count() >= 2
        {
            return Err(JoinError::Full);
        }
        // The released click reorients connected ends before joining, so
        // either end may be selected first. Walk both ends and refuse to spend
        // a stack if a required native cart is missing or a loop would form.
        let mut work = vec![first];
        let mut visited = HashSet::new();
        while let Some(cart) = work.pop() {
            if cart == second {
                return Err(JoinError::SameChain);
            }
            if !visited.insert(cart) {
                continue;
            }
            if visited.len() > MAX_WALK || !available(cart) {
                return Err(JoinError::MissingNeighbor);
            }
            work.extend(self.neighbors(dimension, cart));
        }
        work.push(second);
        let mut other_end = HashSet::new();
        while let Some(cart) = work.pop() {
            if !other_end.insert(cart) {
                continue;
            }
            if other_end.len() > MAX_WALK || !available(cart) {
                return Err(JoinError::MissingNeighbor);
            }
            work.extend(self.neighbors(dimension, cart));
        }
        self.links.push(Link {
            dimension: dimension.to_owned(),
            first,
            second,
            length,
            structure: false,
        });
        Ok(())
    }

    fn release(&mut self, dimension: &str, id: CartId) -> Option<u8> {
        let touches = |link: &Link| link.neighbor(dimension, id).is_some();
        if self
            .links
            .iter()
            .any(|link| touches(link) && link.structure)
        {
            return None;
        }
        let old = self.links.len();
        self.links.retain(|link| !touches(link));
        u8::try_from(old - self.links.len()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORLD: &str = "minecraft:overworld";
    const A: CartId = [1; 16];
    const B: CartId = [2; 16];
    const C: CartId = [3; 16];

    #[test]
    fn transient_cart_selection_repeats_and_never_crosses_worlds() {
        let mut clicks = ClickState::default();
        let player = [9; 16];
        let first = Selection { world: 1, cart: A };
        let second = Selection { world: 1, cart: B };
        let other = Selection { world: 2, cart: C };
        assert_eq!(clicks.select(player, first), None);
        assert_eq!(clicks.select(player, first), None);
        assert_eq!(clicks.selections.get(&player), Some(&first));
        assert_eq!(clicks.select(player, other), None);
        assert_eq!(clicks.selections.get(&player), Some(&other));
        assert_eq!(clicks.select(player, first), None);
        assert_eq!(clicks.select(player, second), Some(first));
        assert!(!clicks.selections.contains_key(&player));
    }

    #[test]
    fn paid_links_allow_either_end_without_joining_a_loop_or_an_unloaded_chain() {
        let mut links = Couplings::default();
        assert_eq!(links.join(WORLD, A, B, 2, 32, |_| true), Ok(()));
        assert_eq!(
            links.join(WORLD, B, C, 2, 32, |cart| cart != A),
            Err(JoinError::MissingNeighbor)
        );
        assert_eq!(links.join(WORLD, C, B, 2, 32, |_| true), Ok(()));
        assert_eq!(
            links.join(WORLD, C, A, 2, 32, |_| true),
            Err(JoinError::SameChain)
        );
        assert_eq!(
            links.join(WORLD, B, [4; 16], 2, 32, |_| true),
            Err(JoinError::Full)
        );
        assert_eq!(links.release(WORLD, B), Some(2));
        assert_eq!(links.release(WORLD, B), Some(0));
    }

    #[test]
    fn removal_subsets_retire_only_the_selected_paid_reciprocal_links() {
        let mut graph = Couplings::default();
        assert_eq!(graph.join(WORLD, A, B, 2, 32, |_| true), Ok(()));
        assert_eq!(graph.join(WORLD, B, C, 2, 32, |_| true), Ok(()));
        // A separate relationship and another dimension must not be changed.
        let (d, e) = ([4; 16], [5; 16]);
        assert_eq!(graph.join(WORLD, d, e, 2, 32, |_| true), Ok(()));
        assert_eq!(
            graph.join("minecraft:the_nether", B, C, 2, 32, |_| true),
            Ok(())
        );
        let after = link_subsets(&graph, WORLD, B, &[A, C]).unwrap();
        for (index, bytes) in after.iter().enumerate() {
            let mask = index + 1;
            let restored: Couplings = fastnbt::from_bytes(bytes).unwrap();
            assert_eq!(
                restored.neighbors(WORLD, B).any(|id| id == A),
                mask & 1 == 0
            );
            assert_eq!(
                restored.neighbors(WORLD, B).any(|id| id == C),
                mask & 2 == 0
            );
            assert_eq!(restored.neighbors(WORLD, d).collect::<Vec<_>>(), [e]);
            assert_eq!(
                restored
                    .neighbors("minecraft:the_nether", B)
                    .collect::<Vec<_>>(),
                [C]
            );
        }
        assert_eq!(graph.links.len(), 4);
    }

    #[test]
    fn cold_links_keep_canonical_uuid_bytes_and_released_rest_length() {
        let first = [0xfe; 16];
        let second = [0x81; 16];
        let mut links = Couplings::default();
        assert_eq!(links.join(WORLD, first, second, 17, 32, |_| true), Ok(()));
        let saved = fastnbt::to_bytes(&links).unwrap();
        let restored: Couplings = fastnbt::from_bytes(&saved).unwrap();
        assert_eq!(restored.links[0].first, first);
        assert_eq!(restored.links[0].second, second);
        assert_eq!(restored.links[0].length, 17);
    }
}
