//! Pump upgrades: persisted settings, held containers and world fluid transfers.
use super::*;
use moddedmc_api::{
    Pos,
    fluid_world::{self, FluidCell},
    services::{fluid_handlers, item_fluid::Fluid},
};
use std::{
    borrow::Cow,
    collections::{HashSet, VecDeque},
};

mod cauldron;

const BASIC: &str = "sophisticatedbackpacks:pump_upgrade";
const ADVANCED: &str = "sophisticatedbackpacks:advanced_pump_upgrade";
const FIELD: &str = "sophisticatedbackpacks:pump";
pub(super) const FIRST_PAGE: u8 = 74;
pub(super) const OPEN: u64 = 400;
const DIRECTION: u64 = 410;
const HAND: u64 = 411;
const WORLD: u64 = 412;
const HANDLERS: u64 = 413;
const FILTER: u64 = 560;
const MAX_FILTER_SLOTS: usize = 20;
const HANDLER_COOLDOWN: u64 = 20;
const HAND_COOLDOWN: u64 = 3;
const IDLE_COOLDOWN: u64 = 40;
type Cooldowns = HashMap<(usize, u64, usize), (u64, Option<u64>)>;
static NEXT: LazyLock<Mutex<Cooldowns>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn prune(next: &mut Cooldowns, world: World<'_>, now: u64) {
    next.retain(|(w, _, _), (due, hand)| {
        *w != world.id() || *due > now || hand.is_some_and(|at| at.saturating_add(30) > now)
    });
}

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    max_input_output: u32,
    stack_multiplier_ratio: f64,
    filter_slots: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_input_output: 20,
            stack_multiplier_ratio: 1.0,
            filter_slots: 4,
        }
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(super) fn configure() {
    CONFIG.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("pump.json");
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<Config>(&bytes)
                .ok()
                .filter(|c| {
                    (1..=1000).contains(&c.max_input_output)
                        && (0.0..=5.0).contains(&c.stack_multiplier_ratio)
                        && (1..=MAX_FILTER_SLOTS).contains(&c.filter_slots)
                })
                .unwrap_or_else(|| {
                    moddedmc_api::warn("Backpacks: invalid pump.json; using release defaults");
                    Config::default()
                }),
            Err(_) => Config::default(),
        }
    });
}

fn filter_menu_slot(index: usize) -> u8 {
    // Keep the original four positions and avoid the return control at 45.
    if index < 17 {
        28 + index as u8
    } else {
        25 + (index - 17) as u8
    }
}

fn max_transfer(bag: &Bag, config: Config) -> u32 {
    let columns = if bag.items.len() <= 81 { 9 } else { 12 };
    let rows = bag.items.len().div_ceil(columns);
    let multiplier = f64::from(stack_effects::base_limit(&bag.upgrades)) / 64.0;
    let adjusted = 1.0 + (config.stack_multiplier_ratio * (multiplier - 1.0)).trunc();
    (f64::from(config.max_input_output) * rows as f64 * adjusted)
        .clamp(f64::from(tank::BUCKET), f64::from(i32::MAX)) as u32
}

// Both tank records are encoded before either is changed. The caller commits
// the entire archive at once, including the carried player's inventory guard.
fn transfer(source: &mut Bag, target: &mut Bag, max: u32, pump: &Pump) -> bool {
    let max = max
        .min(tank::max_in_out(source))
        .min(tank::max_in_out(target));
    for from in &mut source.upgrades {
        let Some(raw) = from.as_deref() else { continue };
        let Some(mut supply) = tank::Tank::decode(raw) else {
            continue;
        };
        let Some(fluid) = supply.resource() else {
            continue;
        };
        if !pump.matches_resource(&fluid.id, &fluid.components) {
            continue;
        }
        let mut demand = target.clone();
        let Some(moved) = tank::transfer_resource(
            &mut demand,
            &fluid.id,
            &fluid.components,
            supply.amount.min(max),
            true,
        ) else {
            return false;
        };
        if moved == 0 || supply.extract_resource(&fluid.id, &fluid.components, moved) != moved {
            continue;
        }
        let Some(a) = supply.encode(raw) else {
            return false;
        };
        *from = Some(a);
        *target = demand;
        return true;
    }
    false
}

const DIRECTIONS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

pub(super) fn live_placement(
    world: World<'_>,
    store: &Store,
    id: u64,
    placement: &PlacedCarrier,
) -> bool {
    store.canonical(id) == id && live_endpoint(world, store, id, placement)
}

pub(super) fn live_endpoint(
    world: World<'_>,
    store: &Store,
    id: u64,
    placement: &PlacedCarrier,
) -> bool {
    let Some((_, tier)) = single_bag(&placement.stack) else {
        return false;
    };
    placed_transfer::live_carrier_snapshot(world, store, id, tier, placement.position).is_some()
        && no_foreign_carrier(world, None, id)
}

fn placed_commit(world: World<'_>, id: u64, store: &Store) -> bool {
    let commit = || {
        use moddedmc_api::{Pos, block_output::ArchiveEdit};
        let host = HOST.get()?;
        let key = *super::KEY.get()?;
        let before = host.transfers.read(world, key)??;
        let placement = store.placed.get(&id)?;
        let (_, tier) = single_bag(&placement.stack)?;
        let cell =
            placed_transfer::live_carrier_snapshot(world, store, id, tier, placement.position)?;
        let bytes = store.encode()?;
        let [x, y, z] = placement.position;
        world
            .compare_entity_archive(
                Pos { x, y, z },
                &cell,
                &cell.nbt,
                ArchiveEdit {
                    key,
                    expected: Some(&before),
                    replacement: &bytes,
                },
            )
            .then_some(())
    };
    commit().is_some()
}

fn pumps(bag: &Bag, advanced: bool) -> Vec<(usize, Pump)> {
    bag.upgrades
        .iter()
        .enumerate()
        .filter_map(|(slot, raw)| {
            let raw = raw.as_deref()?;
            if Pump::advanced(raw) != advanced {
                return None;
            }
            Pump::decode(raw).map(|pump| (slot, pump))
        })
        .collect()
}

fn adjacent_transfer(
    dimension: &str,
    store: &mut Store,
    (root, id): (u64, u64),
    members: &[u64],
    pos: [i32; 3],
    pump: &Pump,
    eligible: impl Fn(u64, &PlacedCarrier) -> bool,
) -> bool {
    if !pump.handlers {
        return false;
    }
    let Some(bag) = store.bags.get(&id) else {
        return false;
    };
    let max = max_transfer(bag, CONFIG.get().copied().unwrap_or_default());
    let local = inception::ordered(store, id, members, inception::upgrades_enabled());
    // shortcut: needs host player block-interaction permission query.
    for [dx, dy, dz] in DIRECTIONS {
        let target_pos = [
            pos[0].saturating_add(dx),
            pos[1].saturating_add(dy),
            pos[2].saturating_add(dz),
        ];
        let Some((&other, placement)) = store.placed.iter().find(|(other, p)| {
            **other != root && p.dimension == dimension && p.position == target_pos
        }) else {
            continue;
        };
        let other_root = store.canonical(other);
        if other_root == root || !eligible(other, placement) {
            continue;
        }
        let remote_members = inception::members(store, other_root);
        let remote = inception::ordered(
            store,
            other_root,
            &remote_members,
            inception::upgrades_enabled(),
        );
        let (sources, targets) = if pump.input {
            (&remote, &local)
        } else {
            (&local, &remote)
        };
        for &from in sources {
            for &to in targets {
                if from == to {
                    continue;
                }
                let Some(mut supply) = store.bags.get(&from).cloned() else {
                    continue;
                };
                let Some(demand) = store.bags.get_mut(&to) else {
                    continue;
                };
                if transfer(&mut supply, demand, max, pump) {
                    store.bags.insert(from, supply);
                    return true;
                }
            }
        }
    }
    false
}

// Plan a transfer in storage order without changing the authoritative archive.
fn fluid_trial(
    store: &Store,
    routes: &[u64],
    fluid: &Fluid,
    amount: u32,
    input: bool,
) -> Option<(Store, u32)> {
    let mut trial = store.clone();
    let mut remaining = amount;
    for id in routes {
        remaining -= tank::transfer_resource(
            trial.bags.get_mut(id)?,
            &fluid.id,
            &fluid.components,
            remaining,
            input,
        )?;
        if remaining == 0 {
            break;
        }
    }
    Some((trial, amount - remaining))
}

fn commit_provider(
    world: World<'_>,
    root: u64,
    carrier: Option<(Entity<'_>, u8)>,
    store: &Store,
    destination: moddedmc_api::multi_entity_cas::Participant<'_>,
) -> Option<bool> {
    if let Some((entity, tier)) = carrier {
        return PlayerPump::new(world, entity, Some((root, tier)))?.commit_cell(
            store,
            player_transactions::CellEdit {
                position: destination.position,
                state: destination.expected.state,
                incarnation: destination.expected.incarnation,
                expected: Some(&destination.expected.nbt),
                replacement_state: destination.expected.state,
                replacement: Some(destination.replacement),
            },
        );
    }
    let placement = store.placed.get(&root)?;
    let (_, tier) = single_bag(&placement.stack)?;
    let source =
        placed_transfer::live_carrier_snapshot(world, store, root, tier, placement.position)?;
    let [x, y, z] = placement.position;
    let key = *KEY.get()?;
    let before = HOST.get()?.transfers.read(world, key)??;
    let after = store.encode()?;
    Some(
        moddedmc_api::multi_entity_cas::require_archive()
            .ok()?
            .compare_archive(
                world,
                &[
                    moddedmc_api::multi_entity_cas::Participant {
                        position: Pos { x, y, z },
                        expected: &source,
                        replacement: &source.nbt,
                    },
                    destination,
                ],
                moddedmc_api::block_output::ArchiveEdit {
                    key,
                    expected: Some(&before),
                    replacement: &after,
                },
            ),
    )
}

fn external_handlers(
    world: World<'_>,
    store: &mut Store,
    (root, id): (u64, u64),
    members: &[u64],
    pos: [i32; 3],
    pump: &Pump,
    carrier: Option<(Entity<'_>, u8)>,
) -> bool {
    if !pump.handlers {
        return false;
    }
    let (Ok(handlers), Some(bag), Some(dimension)) = (
        fluid_handlers::require(),
        store.bags.get(&id),
        world.dimension_id(),
    ) else {
        return false;
    };
    let max = max_transfer(bag, CONFIG.get().copied().unwrap_or_default());
    let routes = inception::ordered(store, id, members, inception::upgrades_enabled());
    for (face, delta) in DIRECTIONS.into_iter().enumerate() {
        let Some(target) = offset(pos, delta) else {
            continue;
        };
        // Backpacks share the same archive and are handled atomically above.
        if store
            .placed
            .values()
            .any(|p| p.dimension == dimension && p.position == [target.x, target.y, target.z])
        {
            continue;
        }
        // Java's adjacent handler path does not pick up free world sources.
        let Some(cell) = fluid_world::require()
            .ok()
            .and_then(|f| f.inspect(world, target))
        else {
            continue;
        };
        if cell.liquid_block {
            continue;
        }
        let opposite = (face as u8) ^ 1;
        let exact = handlers.resources(world, target, opposite);
        let remote = if exact.is_none() {
            let Some(remote) = handlers.tanks(world, target, opposite) else {
                continue;
            };
            remote
        } else {
            Vec::new()
        };
        let source = world.entity_snapshot(target);
        let sources: Vec<(Fluid, u32)> = if pump.input {
            if let Some(tanks) = &exact {
                tanks
                    .iter()
                    .filter_map(|tank| Some((tank.fluid.clone()?, tank.amount)))
                    .collect()
            } else {
                remote
                    .iter()
                    .flat_map(|tank| {
                        let inferred = pump.filters.iter().enumerate().filter_map(|(index, id)| {
                            (id.as_deref() == Some(tank.fluid.as_str()))
                                .then(|| pump.filter_components.get(index))
                                .flatten()
                                .filter(|components| !components.is_empty())
                        });
                        std::iter::once(&[][..])
                            .chain(inferred.map(Vec::as_slice))
                            .map(|components| {
                                (
                                    Fluid {
                                        id: tank.fluid.clone(),
                                        components: components.to_vec(),
                                    },
                                    tank.amount,
                                )
                            })
                    })
                    .collect()
            }
        } else {
            routes
                .iter()
                .filter_map(|id| store.bags.get(id))
                .flat_map(|bag| bag.upgrades.iter().flatten())
                .filter_map(|raw| tank::Tank::decode(raw))
                .filter_map(|tank| {
                    Some((
                        Fluid {
                            id: tank.fluid?,
                            components: tank.components,
                        },
                        tank.amount,
                    ))
                })
                .collect()
        };
        for (fluid, amount) in sources {
            if amount == 0 || !pump.matches_resource(&fluid.id, &fluid.components) {
                continue;
            }
            if let Some(expected) = &source {
                let limit = if pump.input {
                    amount
                } else if let Some(tanks) = &exact {
                    tanks
                        .iter()
                        .filter(|tank| tank.fluid.is_none() || tank.fluid.as_ref() == Some(&fluid))
                        .map(|tank| tank.capacity.saturating_sub(tank.amount))
                        .fold(0, u32::saturating_add)
                        .min(amount)
                } else {
                    remote
                        .iter()
                        .filter(|tank| tank.fluid.is_empty() || tank.fluid == fluid.id)
                        .map(|tank| tank.capacity.saturating_sub(tank.amount))
                        .fold(0, u32::saturating_add)
                        .min(amount)
                };
                let Some((trial, accepted)) =
                    fluid_trial(store, &routes, &fluid, max.min(limit), pump.input)
                        .filter(|(_, accepted)| *accepted != 0)
                else {
                    continue;
                };
                let Some(replacement) =
                    fluid_world::require_provider_plans()
                        .ok()
                        .and_then(|plans| {
                            plans.plan(
                                world,
                                (target, opposite, expected),
                                &fluid,
                                accepted,
                                !pump.input,
                            )
                        })
                else {
                    continue;
                };
                if replacement != expected.nbt
                    && commit_provider(
                        world,
                        root,
                        carrier,
                        &trial,
                        moddedmc_api::multi_entity_cas::Participant {
                            position: target,
                            expected,
                            replacement: &replacement,
                        },
                    ) == Some(true)
                {
                    *store = trial;
                    return true;
                }
            } else if world.block_entity(target).is_none()
                && let Ok(content) = content::require()
                && let Some(selector) = content.describe_state(cell.state)
                && cauldron::exchange(
                    store,
                    &routes,
                    (&selector, &fluid),
                    max.min(amount),
                    pump.input,
                    |amount| {
                        if pump.input {
                            handlers.extract(world, target, opposite, &fluid.id, amount, true)
                        } else {
                            handlers.insert(world, target, opposite, &fluid.id, amount, true)
                        }
                    },
                    |trial, next| {
                        content.state(next).is_some_and(|replacement| {
                            commit_plain_cell(
                                world,
                                root,
                                carrier,
                                trial,
                                (target, cell.state, replacement),
                            ) == Some(true)
                        })
                    },
                )
            {
                return true;
            }
        }
    }
    false
}

#[derive(Clone, Copy)]
struct PumpSite {
    position: [i32; 3],
    editor_slot: Option<usize>,
}

impl PumpSite {
    fn closed(position: [i32; 3]) -> Self {
        Self {
            position,
            editor_slot: None,
        }
    }

    fn runs(self, slot: usize) -> bool {
        self.editor_slot.is_none_or(|edited| edited == slot)
    }

    fn members<'a>(
        self,
        world: World<'_>,
        root: u64,
        child: u64,
        members: &'a [u64],
    ) -> Option<Cow<'a, [u64]>> {
        if self.editor_slot.is_none() {
            return Some(Cow::Borrowed(members));
        }
        // Check physical copies only once when this exact watched pump is due,
        // not whenever any placed bag visits the world tick.
        if !no_foreign_carrier(world, None, child) {
            return None;
        }
        Some(Cow::Owned(
            members
                .iter()
                .copied()
                .filter(|&bag| bag == root || bag == child || no_foreign_carrier(world, None, bag))
                .collect(),
        ))
    }
}

fn handler_tick(
    world: World<'_>,
    store: &mut Store,
    (root, id): (u64, u64),
    members: &[u64],
    site: PumpSite,
    now: u64,
    carrier: Option<(Entity<'_>, u8)>,
) -> bool {
    let pos = site.position;
    let Some(bag) = store.bags.get(&id) else {
        return false;
    };
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    let pumps = pumps(bag, false);
    let Ok(mut next) = NEXT.lock() else {
        return false;
    };
    prune(&mut next, world, now);
    let mut changed = false;
    for (slot, pump) in pumps.into_iter().filter(|(slot, _)| site.runs(*slot)) {
        let key = (world.id(), id, slot);
        if next.get(&key).is_some_and(|(due, _)| *due > now) {
            continue;
        }
        let Some(members) = site.members(world, root, id, members) else {
            continue;
        };
        let mut candidate = store.clone();
        let moved = adjacent_transfer(
            dimension,
            &mut candidate,
            (root, id),
            &members,
            pos,
            &pump,
            |other, placement| {
                store.idle_upgrade_root(store.canonical(other))
                    && live_endpoint(world, store, other, placement)
            },
        );
        let mut committed = moved && commit_local(world, root, carrier, &candidate);
        if committed {
            *store = candidate;
        } else if !moved {
            committed = external_handlers(world, store, (root, id), &members, pos, &pump, carrier);
        }
        changed |= committed;
        next.insert(
            key,
            (
                now.saturating_add(if committed {
                    HANDLER_COOLDOWN
                } else {
                    IDLE_COOLDOWN
                }),
                None,
            ),
        );
    }
    changed
}

fn placed_child_editor(world: World<'_>, store: &Store, root: u64) -> Option<Context> {
    let context = ACTIVE.try_lock().ok()?.get(&root)?.context;
    (index(context.page).is_some()
        && context.placed.is_some()
        && context.parent.is_some()
        && context.guest_holder.is_none()
        && context.link.is_none()
        && store.live_context(world, context))
    .then_some(context)
}

fn editor_pump(store: &Store, context: Context) -> Option<(usize, Pump)> {
    let slot = index(context.page)?;
    let raw = store
        .bags
        .get(&context.bag)?
        .upgrades
        .get(slot)?
        .as_deref()?;
    Some((slot, Pump::decode(raw)?))
}

pub(super) fn tick_placed(world: World<'_>, now: u64) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Ok(lock) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(mut store) = read(world) else { return };
    let mut watched_hands = Vec::new();
    let candidates: Vec<_> = store
        .placed
        .iter()
        .filter_map(|(&id, p)| {
            (p.dimension == dimension
                && store.canonical(id) == id
                && placed_transfer::loaded_placement(world, p))
            .then_some((id, p.position))
        })
        .collect();
    for (id, pos) in candidates {
        let editor = if store.idle_upgrade_root(id) {
            None
        } else {
            let Some(editor) = placed_child_editor(world, &store, id) else {
                continue;
            };
            let Some((slot, pump)) = editor_pump(&store, editor) else {
                continue;
            };
            if pump.hand {
                watched_hands.push(editor);
                continue;
            }
            Some((editor.bag, slot))
        };
        let members = inception::members(&store, id);
        if editor.is_some_and(|(child, _)| !members.contains(&child)) {
            continue;
        }
        let eligible = inception::upgrade_bags(&members).any(|member| {
            store.bags.get(&member).is_some_and(|bag| {
                bag.upgrades
                    .iter()
                    .flatten()
                    .any(|raw| Pump::decode(raw).is_some())
            })
        });
        if !eligible
            || !store
                .placed
                .get(&id)
                .is_some_and(|p| live_placement(world, &store, id, p))
        {
            continue;
        }
        let site = PumpSite {
            position: pos,
            editor_slot: editor.map(|(_, slot)| slot),
        };
        for upgrade in inception::upgrade_bags(&members)
            .filter(|&bag| editor.is_none_or(|(child, _)| bag == child))
        {
            handler_tick(world, &mut store, (id, upgrade), &members, site, now, None);
            advanced_tick(world, &mut store, (id, upgrade), &members, site, now, None);
        }
    }
    // Player hand exchanges can settle against an open native screen. Its
    // click callback can take STORE_LOCK, so never acquire native player
    // inventory locks from the guarded placed iteration above.
    drop(lock);
    for context in watched_hands {
        let _ = tick_watched_hand(world, context, now);
    }
}

fn tick_watched_hand(world: World<'_>, context: Context, now: u64) -> Option<()> {
    let (root, tier) = context.root();
    let child = context.bag;
    let slot = index(context.page)?;
    let timer = (world.id(), child, slot);
    if NEXT
        .try_lock()
        .ok()?
        .get(&timer)
        .is_some_and(|(due, _)| *due > now)
    {
        return None;
    }
    let host = HOST.get()?;
    let archive = *KEY.get()?;
    let lock = STORE_LOCK.try_lock().ok()?;
    let before = host.transfers.read(world, archive)??;
    let mut store = Store::decode(&before)?;
    if placed_child_editor(world, &store, root)? != context {
        return None;
    }
    let (_, pump) = editor_pump(&store, context)?;
    if !pump.hand {
        return None;
    }
    let pos = context.placed?.position;
    let cell = placed_transfer::live_carrier_snapshot(world, &store, root, tier, pos)?;
    if !no_foreign_carrier(world, None, root) {
        return None;
    }
    let members = inception::members(&store, root);
    if !members.contains(&child) {
        return None;
    }
    let site = PumpSite {
        position: pos,
        editor_slot: Some(slot),
    };
    let routed = site.members(world, root, child, &members)?;
    let routes = inception::ordered(&store, child, &routed, inception::upgrades_enabled());
    drop(lock);

    let [x, y, z] = pos;
    let paid = host.entities.players(world).into_iter().any(|id| {
        host.entities.with_entity(world, id, |player| {
            let pay = || {
                if !nearby(player, pos) {
                    return None;
                }
                let snapshot = host.transfers.snapshot(player)?;
                let (trial, slots) = plan_hand(&store, &snapshot, &routes, &pump)?;
                transfers::commit_using(
                    world,
                    player,
                    host,
                    archive,
                    Some(&before),
                    &trial,
                    &snapshot,
                    &slots,
                    None,
                    None,
                    Some(transfers::TransferGuard::Placed(
                        player_transactions::CellEdit {
                            position: Pos { x, y, z },
                            state: cell.state,
                            incarnation: cell.incarnation,
                            expected: Some(&cell.nbt),
                            replacement_state: cell.state,
                            replacement: Some(&cell.nbt),
                        },
                    )),
                )
            };
            pay() == Some(true)
        }) == Some(true)
    });
    if paid {
        NEXT.lock()
            .ok()?
            .insert(timer, (now.saturating_add(HAND_COOLDOWN), Some(now)));
    } else {
        let _lock = STORE_LOCK.try_lock().ok()?;
        if host.transfers.read(world, archive)?.as_deref() != Some(before.as_slice())
            || placed_child_editor(world, &store, root)? != context
        {
            return None;
        }
        // The release tries hands, then world, then adjacent handlers. The
        // player attempt is over and the original plan is still current.
        advanced_tick(world, &mut store, (root, child), &members, site, now, None);
    }
    Some(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Pump {
    pub input: bool,
    pub hand: bool,
    pub world: bool,
    pub handlers: bool,
    pub filters: Vec<Option<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    filter_components: Vec<Vec<u8>>,
}

pub(super) fn index(page: u8) -> Option<usize> {
    page.checked_sub(FIRST_PAGE)
        .filter(|&n| n < MAX_UPGRADES)
        .map(usize::from)
}

impl Pump {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        Self::decode_with_slots(raw, CONFIG.get().copied().unwrap_or_default().filter_slots)
    }

    fn decode_with_slots(raw: &[u8], filter_slots: usize) -> Option<Self> {
        let id = single_item_id(raw)?;
        let advanced = match id.as_str() {
            BASIC => false,
            ADVANCED => true,
            _ => return None,
        };
        let mut state = match tank::field(raw, FIELD)? {
            None => Self {
                input: true,
                hand: advanced,
                world: false,
                handlers: true,
                filters: Default::default(),
                filter_components: Vec::new(),
            },
            Some(Value::ByteArray(bytes)) => {
                serde_json::from_slice::<Self>(&bytes.iter().map(|&v| v as u8).collect::<Vec<_>>())
                    .ok()?
            }
            _ => return None,
        };
        if !advanced {
            // The release's basic tab only exposes direction.
            state.hand = false;
            state.world = false;
            state.handlers = true;
            state.filters.clear();
            state.filter_components.clear();
        } else {
            if state.filters.len() > MAX_FILTER_SLOTS
                || state.filter_components.len() > MAX_FILTER_SLOTS
                || state
                    .filter_components
                    .iter()
                    .any(|bytes| bytes.len() > moddedmc_api::abi::MAX_STACK_BYTES)
            {
                return None;
            }
            state.filters.resize(filter_slots, None);
            state.filter_components.truncate(filter_slots);
        }
        state
            .filters
            .iter()
            .flatten()
            .all(|id| !id.is_empty())
            .then_some(state)
    }
    pub fn encode(&self, raw: &[u8]) -> Stack {
        let bytes = serde_json::to_vec(self).ok()?;
        tank::set_field(
            raw,
            FIELD,
            Value::ByteArray(fastnbt::ByteArray::new(
                bytes.into_iter().map(|v| v as i8).collect(),
            )),
        )
    }
    fn matches(&self, fluid: &str) -> bool {
        self.matches_resource(fluid, &[])
    }

    fn matches_resource(&self, fluid: &str, components: &[u8]) -> bool {
        self.filters.iter().all(Option::is_none)
            || self.filters.iter().enumerate().any(|(index, filter)| {
                filter.as_deref() == Some(fluid)
                    && self
                        .filter_components
                        .get(index)
                        .map_or(&[][..], Vec::as_slice)
                        == components
            })
    }
    pub fn controls(&self, advanced: bool) -> Vec<(u8, u64, &'static str, String)> {
        let mut controls = vec![(
            10,
            DIRECTION,
            "minecraft:comparator",
            format!("Direction: {}", if self.input { "Input" } else { "Output" }),
        )];
        if advanced {
            controls.push((
                16,
                HANDLERS,
                "minecraft:hopper",
                format!("Adjacent handlers: {}", self.handlers),
            ));
            controls.push((
                12,
                HAND,
                "minecraft:bucket",
                format!("Held containers: {}", self.hand),
            ));
            controls.push((
                14,
                WORLD,
                "minecraft:water_bucket",
                format!("World interaction: {}", self.world),
            ));
        } else {
            return controls;
        }
        for (i, fluid) in self.filters.iter().enumerate() {
            let icon = match fluid.as_deref() {
                Some("minecraft:water") => "minecraft:water_bucket",
                Some("minecraft:lava") => "minecraft:lava_bucket",
                _ => "minecraft:gray_stained_glass_pane",
            };
            controls.push((
                filter_menu_slot(i),
                FILTER + i as u64,
                icon,
                format!(
                    "Fluid filter {}: {} (click with a filled container; empty cursor clears)",
                    i + 1,
                    fluid.as_deref().unwrap_or("Any")
                ),
            ));
        }
        controls
    }
    pub fn edit(&mut self, raw: &[u8], tag: u64, cursor: Option<&[u8]>) -> bool {
        let advanced = single_item_id(raw).as_deref() == Some(ADVANCED);
        match tag {
            DIRECTION => self.input = !self.input,
            HAND if advanced => self.hand = !self.hand,
            WORLD if advanced => self.world = !self.world,
            HANDLERS if advanced => self.handlers = !self.handlers,
            n if advanced && (FILTER..FILTER + self.filters.len() as u64).contains(&n) => {
                let Some(cursor) = cursor else { return false };
                let index = (n - FILTER) as usize;
                let fluid = if cursor.is_empty() {
                    None
                } else {
                    let Some(fluid) = tank::filter_resource(cursor) else {
                        return false;
                    };
                    Some(fluid)
                };
                self.filter_components
                    .resize_with(self.filters.len(), Vec::new);
                let (id, components) = fluid.map_or((None, Vec::new()), |fluid| {
                    (Some(fluid.id), fluid.components)
                });
                self.filters[index] = id;
                self.filter_components[index] = components;
            }
            _ => return false,
        }
        true
    }
    pub fn is_filter(tag: u64) -> bool {
        (FILTER..FILTER + MAX_FILTER_SLOTS as u64).contains(&tag)
    }
    pub fn cursor_mask(&self) -> u64 {
        (0..self.filters.len()).fold(0, |mask, i| mask | (1u64 << filter_menu_slot(i)))
    }
    pub fn advanced(raw: &[u8]) -> bool {
        single_item_id(raw).as_deref() == Some(ADVANCED)
    }
}

// Plan a single exact bucket transaction on a copy; a rejected container or
// incomplete transfer never changes the bag. The archive operation guards
// every player slot, cursor, selection and the whole saved archive.
fn hand_exchange(bag: &mut Bag, pump: &Pump, raw: &[u8]) -> Stack {
    if !pump.hand {
        return None;
    }
    if let Some(provider) = tank::provider(raw) {
        let sources: Vec<(Fluid, u32)> = if pump.input {
            provider
                .tanks(raw)?
                .into_iter()
                .filter_map(|tank| Some((tank.fluid?, tank.amount)))
                .collect()
        } else {
            bag.upgrades
                .iter()
                .flatten()
                .filter_map(|raw| tank::Tank::decode(raw))
                .filter_map(|tank| Some((tank.resource()?, tank.amount)))
                .collect()
        };
        let max = max_transfer(bag, CONFIG.get().copied().unwrap_or_default());
        for (fluid, supply) in sources {
            if !pump.matches_resource(&fluid.id, &fluid.components) {
                continue;
            }
            let mut trial = bag.clone();
            let quote = tank::transfer_resource(
                &mut trial,
                &fluid.id,
                &fluid.components,
                supply.min(max),
                pump.input,
            )?;
            let Some((moved, replacement)) =
                tank::plan_item(provider, raw, &fluid, quote, !pump.input)
            else {
                continue;
            };
            trial = bag.clone();
            if tank::transfer_resource(&mut trial, &fluid.id, &fluid.components, moved, pump.input)?
                == moved
            {
                *bag = trial;
                return Some(replacement);
            }
        }
        return None;
    }
    let (id, count) = tank::bucket_stack(raw)?;
    if count != 1 {
        return None;
    }
    let (fluid, result) = if pump.input {
        (tank::fluid_for_bucket(&id)?.to_owned(), "minecraft:bucket")
    } else {
        if id != "minecraft:bucket" {
            return None;
        }
        // The source offers the amount in each individual tank to the held
        // container first. A vanilla bucket accepts only a complete bucket.
        bag.upgrades
            .iter()
            .flatten()
            .filter_map(|raw| tank::Tank::decode(raw))
            .filter(|state| state.amount >= tank::BUCKET && state.components.is_empty())
            .filter_map(|state| {
                let fluid = state.fluid?;
                let bucket = tank::bucket_for_fluid(&fluid)?;
                pump.matches(&fluid).then_some((fluid, bucket))
            })
            .next()?
    };
    if !pump.matches(&fluid) {
        return None;
    }
    // The storage capability distributes the transfer across its tanks in
    // upgrade order. Commit the trial only when the bucket is fully exchanged.
    let mut trial = bag.clone();
    if tank::transfer_bag(&mut trial, &fluid, tank::BUCKET, pump.input)? == tank::BUCKET {
        let replacement = tank::bucket(result, 1)?;
        *bag = trial;
        return Some(replacement);
    }
    None
}

// Vanilla BucketPickup checks source cells in breadth-first direction order.
// The boundary is strict (< 4 blocks), and the cooldown scales with distance.
static PICKUP_OFFSETS: LazyLock<Vec<([i32; 3], u64)>> = LazyLock::new(|| {
    let mut visited = HashSet::from([[0_i32; 3]]);
    let mut queue = VecDeque::from([[0_i32; 3]]);
    let mut result = Vec::new();
    while let Some(pos) = queue.pop_front() {
        let distance: i32 = pos.iter().map(|v| v * v).sum();
        result.push((pos, (f64::from(distance).sqrt().max(1.0) * 20.0) as u64));
        for [dx, dy, dz] in DIRECTIONS {
            let adjacent = [pos[0] + dx, pos[1] + dy, pos[2] + dz];
            if adjacent.iter().map(|v| v * v).sum::<i32>() < 16 && visited.insert(adjacent) {
                queue.push_back(adjacent);
            }
        }
    }
    result
});

fn offset(pos: [i32; 3], delta: [i32; 3]) -> Option<Pos> {
    Some(Pos {
        x: pos[0].checked_add(delta[0])?,
        y: pos[1].checked_add(delta[1])?,
        z: pos[2].checked_add(delta[2])?,
    })
}

fn bucket_trial(store: &Store, routes: &[u64], fluid: &str, input: bool) -> Option<Store> {
    let mut trial = store.clone();
    let mut remaining = tank::BUCKET;
    for id in routes {
        let bag = trial.bags.get_mut(id)?;
        remaining -= tank::transfer_bag(bag, fluid, remaining, input)?;
        if remaining == 0 {
            return Some(trial);
        }
    }
    None
}

fn pickup_replacement(cell: &FluidCell, selector: &str) -> Option<String> {
    if !cell.source
        || !matches!(
            cell.fluid.as_deref(),
            Some("minecraft:water" | "minecraft:lava")
        )
    {
        return None;
    }
    if cell.liquid_block && selector.split('[').next() == cell.fluid.as_deref() {
        return Some("minecraft:air".into());
    }
    // Only vanilla waterlogged blocks; never change another mod's custom cell.
    if cell.waterlogged
        && selector.starts_with("minecraft:")
        && selector.contains("waterlogged=true")
    {
        return Some(selector.replace("waterlogged=true", "waterlogged=false"));
    }
    None
}

fn placement_allowed(cell: &FluidCell, selector: &str, fluid: &str) -> bool {
    matches!(
        selector,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ) || (cell.liquid_block
        && !cell.source
        && cell.fluid.as_deref() == Some(fluid)
        && selector.split('[').next() == Some(fluid))
}

struct WorldEdit {
    pos: Pos,
    expected: u32,
    replacement: u32,
    schedule: Option<String>,
    evaporates: bool,
    cooldown: u64,
}

fn world_plan(
    world: World<'_>,
    store: &Store,
    routes: &[u64],
    pos: [i32; 3],
    pump: &Pump,
) -> Option<(Store, WorldEdit)> {
    let fluids = fluid_world::require_tick_control().ok()?;
    let content = content::require().ok()?;
    if pump.input {
        for &(delta, cooldown) in PICKUP_OFFSETS.iter() {
            let Some(pos) = offset(pos, delta) else {
                continue;
            };
            let Some(cell) = fluids.inspect(world, pos) else {
                continue;
            };
            let Some(fluid) = cell.fluid.as_deref() else {
                continue;
            };
            let Some(selector) = content.describe_state(cell.state) else {
                continue;
            };
            let Some(replacement) =
                pickup_replacement(&cell, &selector).and_then(|s| content.state(&s))
            else {
                continue;
            };
            if cell.waterlogged && world.block_entity(pos).is_some() {
                continue;
            }
            // The Java BucketPickup branch inserts the source without checking
            // the fluid filter; the handler branch checks it.
            if let Some(trial) = bucket_trial(store, routes, fluid, true) {
                return Some((
                    trial,
                    WorldEdit {
                        pos,
                        expected: cell.state,
                        replacement,
                        schedule: None,
                        evaporates: false,
                        cooldown,
                    },
                ));
            }
        }
    } else {
        for delta in DIRECTIONS.into_iter().filter(|d| *d != [0, 1, 0]) {
            let Some(pos) = offset(pos, delta) else {
                continue;
            };
            let Some(cell) = fluids.inspect(world, pos) else {
                continue;
            };
            let Some(selector) = content.describe_state(cell.state) else {
                continue;
            };
            for id in routes {
                let bag = store.bags.get(id)?;
                for state in bag
                    .upgrades
                    .iter()
                    .flatten()
                    .filter_map(|raw| tank::Tank::decode(raw))
                {
                    let Some(fluid) = state.fluid.as_deref() else {
                        continue;
                    };
                    if !matches!(fluid, "minecraft:water" | "minecraft:lava")
                        || !pump.matches(fluid)
                        || !placement_allowed(&cell, &selector, fluid)
                    {
                        continue;
                    }
                    let Some(trial) = bucket_trial(store, routes, fluid, false) else {
                        continue;
                    };
                    let evaporates =
                        fluid == "minecraft:water" && fluids.water_evaporates(world, pos);
                    let replacement = if evaporates {
                        cell.state
                    } else {
                        content.state(fluid)?
                    };
                    return Some((
                        trial,
                        WorldEdit {
                            pos,
                            expected: cell.state,
                            replacement,
                            schedule: (!evaporates).then(|| fluid.to_owned()),
                            evaporates,
                            cooldown: HANDLER_COOLDOWN,
                        },
                    ));
                }
            }
        }
    }
    None
}

fn commit_local(
    world: World<'_>,
    root: u64,
    carrier: Option<(Entity<'_>, u8)>,
    store: &Store,
) -> bool {
    if let Some((entity, tier)) = carrier {
        PlayerPump::new(world, entity, Some((root, tier)))
            .is_some_and(|pump| pump.commit(store, &pump.snapshot.slots))
    } else {
        placed_commit(world, root, store)
    }
}

struct PlayerPump<'a> {
    world: World<'a>,
    entity: Entity<'a>,
    key: Key,
    before: Vec<u8>,
    snapshot: player_transactions::InventorySnapshot,
}

fn plan_hand(
    store: &Store,
    snapshot: &player_transactions::InventorySnapshot,
    routes: &[u64],
    pump: &Pump,
) -> Option<(Store, Vec<Vec<u8>>)> {
    for slot in [usize::from(snapshot.selected), 40] {
        let mut trial = store.clone();
        if let Some(next) = routes
            .iter()
            .find_map(|id| hand_exchange(trial.bags.get_mut(id)?, pump, snapshot.slots.get(slot)?))
        {
            let mut replacement = snapshot.slots.clone();
            replacement[slot] = next;
            return Some((trial, replacement));
        }
    }
    None
}

impl<'a> PlayerPump<'a> {
    fn new(world: World<'a>, entity: Entity<'a>, carried: Option<(u64, u8)>) -> Option<Self> {
        let host = HOST.get()?;
        let key = *KEY.get()?;
        let snapshot = host.transfers.snapshot(entity)?;
        if let Some((root, tier)) = carried
            && (!worn::unique(world, entity, &snapshot.slots, root, tier)
                || stack_bag(&snapshot.cursor).is_some_and(|(id, _)| id == root))
        {
            return None;
        }
        Some(Self {
            world,
            entity,
            key,
            before: host.transfers.read(world, key)??,
            snapshot,
        })
    }

    fn commit(&self, store: &Store, replacement: &[Vec<u8>]) -> bool {
        HOST.get().is_some_and(|host| {
            transfers::commit(
                self.world,
                self.entity,
                host,
                self.key,
                Some(&self.before),
                store,
                &self.snapshot,
                replacement,
                None,
                None,
            ) == Some(true)
        })
    }

    fn hand(&self, store: &mut Store, routes: &[u64], pump: &Pump) -> bool {
        let Some((trial, replacement)) = plan_hand(store, &self.snapshot, routes, pump) else {
            return false;
        };
        if !self.commit(&trial, &replacement) {
            return false;
        }
        *store = trial;
        true
    }

    fn commit_cell(&self, store: &Store, cell: player_transactions::CellEdit<'_>) -> Option<bool> {
        let bytes = store.encode()?;
        let slots: Vec<_> = self
            .snapshot
            .slots
            .iter()
            .enumerate()
            .map(|(i, raw)| SlotEdit {
                slot: i as u32,
                expected: raw,
                replacement: raw,
            })
            .collect();
        // The journal checks the exact loaded cell and player/archive preimages
        // together. A rejected mutation cannot mint or lose a bucket.
        Some(
            player_transactions::require_archive_cell_transfers()
                .ok()?
                .compare(
                    self.world,
                    self.entity,
                    player_transactions::ArchiveEdit {
                        key: self.key,
                        expected: Some(&self.before),
                        replacement: &bytes,
                        slots: &slots,
                        selected: Some(self.snapshot.selected),
                        selected_after: None,
                        cursor: Some(player_transactions::StackEdit {
                            expected: &self.snapshot.cursor,
                            replacement: &self.snapshot.cursor,
                        }),
                        item: None,
                    },
                    cell,
                ),
        )
    }

    fn commit_plain_cell(
        &self,
        store: &Store,
        (position, state, replacement_state): (Pos, u32, u32),
    ) -> Option<bool> {
        self.commit_cell(
            store,
            player_transactions::CellEdit {
                position,
                state,
                incarnation: 0,
                expected: None,
                replacement_state,
                replacement: None,
            },
        )
    }

    fn world(&self, store: &mut Store, routes: &[u64], pos: [i32; 3], pump: &Pump) -> Option<u64> {
        if !self.entity.may_build() {
            return None;
        }
        let (trial, edit) = world_plan(self.world, store, routes, pos, pump)?;
        if !self.commit_plain_cell(&trial, (edit.pos, edit.expected, edit.replacement))? {
            return None;
        }
        *store = trial;
        edit.publish(self.world);
        Some(edit.cooldown)
    }
}

impl WorldEdit {
    fn publish(&self, world: World<'_>) {
        if let Some(fluid) = &self.schedule
            && let Ok(fluids) = fluid_world::require()
        {
            fluids.schedule_default_tick(world, self.pos, fluid);
        }
        if self.evaporates
            && let Some(host) = HOST.get()
        {
            host.effects.play_sound(
                world,
                [
                    f64::from(self.pos.x),
                    f64::from(self.pos.y),
                    f64::from(self.pos.z),
                ],
                "minecraft:block.fire.extinguish",
                moddedmc_api::effects::SOUND_BLOCKS,
                0.5,
                2.6,
            );
        }
    }
}

fn commit_plain_cell(
    world: World<'_>,
    root: u64,
    carrier: Option<(Entity<'_>, u8)>,
    store: &Store,
    cell: (Pos, u32, u32),
) -> Option<bool> {
    if let Some((entity, tier)) = carrier {
        return PlayerPump::new(world, entity, Some((root, tier)))?.commit_plain_cell(store, cell);
    }
    let placement = store.placed.get(&root)?;
    let (_, tier) = single_bag(&placement.stack)?;
    let source =
        placed_transfer::live_carrier_snapshot(world, store, root, tier, placement.position)?;
    let [x, y, z] = placement.position;
    let key = *KEY.get()?;
    let before = HOST.get()?.transfers.read(world, key)??;
    Some(moddedmc_api::multi_entity_cas::compare_archived_cell(
        world,
        (Pos { x, y, z }, &source),
        cell,
        moddedmc_api::block_output::ArchiveEdit {
            key,
            expected: Some(&before),
            replacement: &store.encode()?,
        },
    ))
}

fn placed_world(
    world: World<'_>,
    store: &mut Store,
    root: u64,
    routes: &[u64],
    position: [i32; 3],
    pump: &Pump,
) -> Option<u64> {
    let (trial, edit) = world_plan(world, store, routes, position, pump)?;
    if !commit_plain_cell(
        world,
        root,
        None,
        &trial,
        (edit.pos, edit.expected, edit.replacement),
    )? {
        return None;
    }
    *store = trial;
    edit.publish(world);
    Some(edit.cooldown)
}

fn nearby(entity: Entity<'_>, pos: [i32; 3]) -> bool {
    entity.as_player().is_some_and(|player| {
        let p = player.position();
        [p.x, p.y, p.z]
            .into_iter()
            .zip(pos)
            .all(|(p, b)| p >= f64::from(b) - 3.0 && p < f64::from(b) + 4.0)
    })
}

fn advanced_tick(
    world: World<'_>,
    store: &mut Store,
    (root, id): (u64, u64),
    members: &[u64],
    site: PumpSite,
    now: u64,
    carried: Option<(Entity<'_>, u8)>,
) -> bool {
    let pos = site.position;
    let Some(bag) = store.bags.get(&id) else {
        return false;
    };
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    let Some(host) = HOST.get() else { return false };
    let settings = pumps(bag, true);
    if settings.is_empty() {
        return false;
    }
    let Ok(mut next) = NEXT.lock() else {
        return false;
    };
    prune(&mut next, world, now);
    let mut changed = false;
    for (slot, pump) in settings.into_iter().filter(|(slot, _)| site.runs(*slot)) {
        let key = (world.id(), id, slot);
        let (due, mut last_hand) = next.get(&key).copied().unwrap_or_default();
        if due > now {
            continue;
        }
        if carried.is_none()
            && !store
                .placed
                .get(&root)
                .is_some_and(|p| live_placement(world, store, root, p))
        {
            continue;
        }
        let Some(members) = site.members(world, root, id, members) else {
            continue;
        };
        let routes = inception::ordered(store, id, &members, inception::upgrades_enabled());
        let hand = pump.hand
            && site.editor_slot.is_none()
            && if let Some((entity, tier)) = carried {
                PlayerPump::new(world, entity, Some((root, tier)))
                    .is_some_and(|p| p.hand(store, &routes, &pump))
            } else {
                host.entities.players(world).into_iter().any(|player| {
                    host.entities.with_entity(world, player, |entity| {
                        nearby(entity, pos)
                            && PlayerPump::new(world, entity, None)
                                .is_some_and(|p| p.hand(store, &routes, &pump))
                    }) == Some(true)
                })
            };
        let cooldown = if hand {
            last_hand = Some(now);
            changed = true;
            HAND_COOLDOWN
        } else {
            let world_move = if !pump.world {
                None
            } else if let Some((entity, tier)) = carried {
                PlayerPump::new(world, entity, Some((root, tier)))
                    .and_then(|player| player.world(store, &routes, pos, &pump))
            } else {
                placed_world(world, store, root, &routes, pos, &pump)
            };
            if let Some(cooldown) = world_move {
                changed = true;
                cooldown
            } else {
                let mut trial = store.clone();
                let permitted = carried.is_none_or(|(entity, _)| entity.may_build());
                let moved = permitted
                    && adjacent_transfer(
                        dimension,
                        &mut trial,
                        (root, id),
                        &members,
                        pos,
                        &pump,
                        |other, placement| {
                            store.idle_upgrade_root(store.canonical(other))
                                && live_endpoint(world, store, other, placement)
                        },
                    );
                let mut committed = moved && commit_local(world, root, carried, &trial);
                if committed {
                    *store = trial;
                } else if permitted && !moved {
                    committed =
                        external_handlers(world, store, (root, id), &members, pos, &pump, carried);
                }
                if committed {
                    changed = true;
                    HANDLER_COOLDOWN
                } else if last_hand.is_some_and(|at| at.saturating_add(30) > now) {
                    HAND_COOLDOWN
                } else {
                    IDLE_COOLDOWN
                }
            }
        };
        next.insert(key, (now.saturating_add(cooldown), last_hand));
    }
    changed
}

pub(super) fn tick(
    world: World<'_>,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
    now: u64,
) -> Option<bool> {
    let host = HOST.get()?;
    let key = *super::KEY.get()?;
    if !closed_root(host, world, entity, id)? {
        return None;
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    if ACTIVE.lock().ok()?.contains_key(&id) {
        return None;
    }
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    if store.root_lockout(id, tier).is_some() || !store.idle_upgrade_root(id) {
        return None;
    }
    let snapshot = host.transfers.snapshot(entity)?;
    if !worn::unique(world, entity, &snapshot.slots, id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
    {
        return None;
    }
    let p = entity.as_player()?.position();
    let pos = [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
    let mut members = inception::held_members(&store, id, &snapshot);
    members.retain(|&member| member == id || no_foreign_carrier(world, None, member));
    let mut moved = false;
    for upgrade in inception::upgrade_bags(&members).filter(|_| entity.may_build()) {
        moved |= handler_tick(
            world,
            &mut store,
            (id, upgrade),
            &members,
            PumpSite::closed(pos),
            now,
            Some((entity, tier)),
        );
    }
    for upgrade in inception::upgrade_bags(&members) {
        moved |= advanced_tick(
            world,
            &mut store,
            (id, upgrade),
            &members,
            PumpSite::closed(pos),
            now,
            Some((entity, tier)),
        );
    }
    Some(moved)
}
