//! Pump upgrades: persisted settings, held containers and world fluid transfers.
use super::*;
use moddedmc_api::{
    Pos,
    fluid_world::{self, FluidCell},
    services::{fluid_handlers, item_fluid::Fluid},
};
use std::collections::{HashSet, VecDeque};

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

// The host quote is read-only. Debit the source before crediting the receiver,
// and compensate rejected or partial transfers using the exact original image.
// shortcut: the v1 external service has no shared crash-durable transaction
// with the backpack archive; a crash or rejected compensation can lose fluid.
fn exchange_external(
    store: &mut Store,
    routes: &[u64],
    fluid: &str,
    limit: u32,
    input: bool,
    mut transfer: impl FnMut(u32, bool, bool) -> u32,
    mut commit: impl FnMut(&Store) -> bool,
) -> bool {
    let fluid = Fluid {
        id: fluid.to_owned(),
        components: Vec::new(),
    };
    let Some((_, local)) = fluid_trial(store, routes, &fluid, limit, input) else {
        return false;
    };
    if local == 0 {
        return false;
    }
    let quoted = transfer(local, !input, true).min(local);
    if quoted == 0 {
        return false;
    }
    if input {
        let moved = transfer(quoted, false, false).min(quoted);
        if moved == 0 {
            return false;
        }
        if let Some((trial, accepted)) = fluid_trial(store, routes, &fluid, moved, true)
            && accepted == moved
            && commit(&trial)
        {
            *store = trial;
            return true;
        }
        if transfer(moved, true, false) != moved {
            moddedmc_api::error("Backpack pump: external fluid refund failed");
            return true;
        }
        return false;
    }
    let Some((reserved, accepted)) = fluid_trial(store, routes, &fluid, quoted, false) else {
        return false;
    };
    if accepted != quoted || !commit(&reserved) {
        return false;
    }
    let moved = transfer(quoted, true, false).min(quoted);
    if moved == quoted {
        *store = reserved;
        return true;
    }
    if let Some((partial, accepted)) = fluid_trial(store, routes, &fluid, moved, false)
        && accepted == moved
        && commit(&partial)
    {
        *store = partial;
    } else {
        *store = reserved;
        moddedmc_api::error("Backpack pump: local fluid refund failed");
        return true;
    }
    moved > 0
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
        if fluid_world::require()
            .ok()
            .and_then(|f| f.inspect(world, target))
            .is_some_and(|cell| cell.liquid_block)
        {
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
                && fluid.components.is_empty()
                && exchange_external(
                    store,
                    &routes,
                    &fluid.id,
                    max.min(amount),
                    pump.input,
                    |amount, insert, simulate| {
                        if insert {
                            handlers.insert(world, target, opposite, &fluid.id, amount, simulate)
                        } else {
                            handlers.extract(world, target, opposite, &fluid.id, amount, simulate)
                        }
                    },
                    |candidate| commit_local(world, root, carrier, candidate),
                )
            {
                return true;
            }
        }
    }
    false
}

fn handler_tick(
    world: World<'_>,
    store: &mut Store,
    (root, id): (u64, u64),
    members: &[u64],
    pos: [i32; 3],
    now: u64,
    carrier: Option<(Entity<'_>, u8)>,
) -> bool {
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
    for (slot, pump) in pumps {
        let key = (world.id(), id, slot);
        if next.get(&key).is_some_and(|(due, _)| *due > now) {
            continue;
        }
        let mut candidate = store.clone();
        let moved = adjacent_transfer(
            dimension,
            &mut candidate,
            (root, id),
            members,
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
            committed = external_handlers(world, store, (root, id), members, pos, &pump, carrier);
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

pub(super) fn tick_placed(world: World<'_>, now: u64) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(mut store) = read(world) else { return };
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
        if !store.idle_upgrade_root(id) {
            continue;
        }
        let members = inception::members(&store, id);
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
        for upgrade in inception::upgrade_bags(&members) {
            handler_tick(world, &mut store, (id, upgrade), &members, pos, now, None);
            advanced_tick(world, &mut store, (id, upgrade), &members, pos, now, None);
        }
    }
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

impl<'a> PlayerPump<'a> {
    fn new(world: World<'a>, entity: Entity<'a>, carried: Option<(u64, u8)>) -> Option<Self> {
        let host = HOST.get()?;
        let key = *KEY.get()?;
        let snapshot = host.transfers.snapshot(entity)?;
        if let Some((root, tier)) = carried
            && (!unique_carrier(snapshot.slots.iter().cloned(), root, tier)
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
        for slot in [usize::from(self.snapshot.selected), 40] {
            let mut trial = store.clone();
            if let Some(next) = routes.iter().find_map(|id| {
                hand_exchange(trial.bags.get_mut(id)?, pump, &self.snapshot.slots[slot])
            }) {
                let mut replacement = self.snapshot.slots.clone();
                replacement[slot] = next;
                if self.commit(&trial, &replacement) {
                    *store = trial;
                    return true;
                }
                return false;
            }
        }
        false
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

    fn world(&self, store: &mut Store, routes: &[u64], pos: [i32; 3], pump: &Pump) -> Option<u64> {
        if !self.entity.may_build() {
            return None;
        }
        let (trial, edit) = world_plan(self.world, store, routes, pos, pump)?;
        if !self.commit_cell(
            &trial,
            player_transactions::CellEdit {
                position: edit.pos,
                state: edit.expected,
                incarnation: 0,
                expected: None,
                replacement_state: edit.replacement,
                replacement: None,
            },
        )? {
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

fn placed_world(
    world: World<'_>,
    store: &mut Store,
    root: u64,
    routes: &[u64],
    position: [i32; 3],
    pump: &Pump,
) -> Option<u64> {
    let placement = store.placed.get(&root)?;
    let (_, tier) = single_bag(&placement.stack)?;
    let source =
        placed_transfer::live_carrier_snapshot(world, store, root, tier, placement.position)?;
    let [x, y, z] = placement.position;
    let (trial, edit) = world_plan(world, store, routes, position, pump)?;
    let key = *KEY.get()?;
    let before = HOST.get()?.transfers.read(world, key)??;
    if !moddedmc_api::multi_entity_cas::compare_archived_cell(
        world,
        (Pos { x, y, z }, &source),
        (edit.pos, edit.expected, edit.replacement),
        moddedmc_api::block_output::ArchiveEdit {
            key,
            expected: Some(&before),
            replacement: &trial.encode()?,
        },
    ) {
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
    pos: [i32; 3],
    now: u64,
    carried: Option<(Entity<'_>, u8)>,
) -> bool {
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
    for (slot, pump) in settings {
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
        let routes = inception::ordered(store, id, members, inception::upgrades_enabled());
        let hand = pump.hand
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
                        members,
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
                        external_handlers(world, store, (root, id), members, pos, &pump, carried);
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
    if !closed_root(host, entity, id)? {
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
    if !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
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
            pos,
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
            pos,
            now,
            Some((entity, tier)),
        );
    }
    Some(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fluid_template_persists_exact_components_and_keeps_legacy_entries() {
        let raw = marker(ADVANCED).unwrap();
        let mut pump = Pump::decode(&raw).unwrap();
        pump.filters[0] = Some("test:oil".into());
        pump.filters[1] = Some("minecraft:water".into());
        pump.filter_components.push(b"warm".to_vec());
        let saved = Pump::decode(&pump.encode(&raw).unwrap()).unwrap();
        assert!(saved.matches_resource("test:oil", b"warm"));
        assert!(!saved.matches_resource("test:oil", b"cold"));
        assert!(!saved.matches("test:oil"));
        assert!(saved.matches("minecraft:water"));
    }

    #[test]
    fn external_pump_accounts_for_partial_acceptance_and_refunds() {
        let mut store = Store::default();
        let mut bag = Bag::new(0);
        let raw = marker(tank::ID).unwrap();
        let mut tank = tank::Tank::default();
        assert_eq!(tank.insert("test:oil", 1000, 12000), 1000);
        bag.upgrades[0] = tank.encode(&raw);
        store.bags.insert(1, bag);
        let mut durable = store.clone();
        let mut remote = 0;
        let amount = |s: &Store| {
            tank::Tank::decode(s.bags[&1].upgrades[0].as_deref().unwrap())
                .unwrap()
                .amount
        };
        assert!(exchange_external(
            &mut store,
            &[1],
            "test:oil",
            1000,
            false,
            |amount, insert, simulate| {
                assert!(insert);
                if simulate {
                    amount
                } else {
                    let accepted = amount.min(333);
                    remote += accepted;
                    accepted
                }
            },
            |trial| {
                durable = trial.clone();
                true
            },
        ));
        assert_eq!((amount(&store), amount(&durable), remote), (667, 667, 333));
        assert!(!exchange_external(
            &mut store,
            &[1],
            "test:oil",
            333,
            true,
            |amount, insert, simulate| {
                if simulate {
                    return amount.min(remote);
                }
                if insert {
                    remote += amount;
                } else {
                    remote -= amount;
                }
                amount
            },
            |_| false,
        ));
        assert_eq!((amount(&store), remote), (667, 333));
    }
    #[test]
    fn basic_pump_uses_only_adjacent_loaded_handlers_in_direction_order() {
        let mut store = Store::default();
        for (id, position) in [
            (1, [0, 0, 0]),
            (2, [0, -1, 0]),
            (3, [0, 1, 0]),
            (4, [2, 0, 0]),
        ] {
            let mut bag = Bag::new(2);
            let raw = marker(tank::ID).unwrap();
            let mut tank = tank::Tank::default();
            if id != 1 {
                tank.insert("minecraft:water", 2000, 24000);
            }
            bag.upgrades[0] = tank.encode(&raw);
            store.bags.insert(id, bag);
            if id != 1 {
                let stack =
                    with_new_identity(&marker("sophisticatedbackpacks:iron_backpack").unwrap(), id)
                        .unwrap();
                store.placed.insert(
                    id,
                    PlacedCarrier {
                        dimension: "minecraft:overworld".into(),
                        position,
                        facing: HorizontalFacing::North,
                        waterlogged: false,
                        stack,
                    },
                );
            }
        }
        let raw = marker(BASIC).unwrap();
        let mut pump = Pump::decode(&raw).unwrap();
        assert_eq!(pump.controls(false).len(), 1);
        assert!(!pump.edit(&raw, WORLD, None));
        assert!(!pump.edit(&raw, HANDLERS, None));
        assert!(adjacent_transfer(
            "minecraft:overworld",
            &mut store,
            (1, 1),
            &[1],
            [0, 0, 0],
            &pump,
            |id, _| id != 2
        ));
        let amount = |store: &Store, id| {
            tank::Tank::decode(store.bags[&id].upgrades[0].as_deref().unwrap())
                .unwrap()
                .amount
        };
        assert_eq!(amount(&store, 1), 1000);
        assert_eq!(amount(&store, 2), 2000);
        assert_eq!(amount(&store, 3), 1000);
        assert_eq!(amount(&store, 4), 2000);
        assert!(pump.edit(&raw, DIRECTION, None));
        assert!(adjacent_transfer(
            "minecraft:overworld",
            &mut store,
            (1, 1),
            &[1],
            [0, 0, 0],
            &pump,
            |_, _| true
        ));
        assert_eq!(amount(&store, 1), 0);
        assert_eq!(amount(&store, 2), 3000);
        assert!(!adjacent_transfer(
            "minecraft:the_nether",
            &mut store,
            (1, 1),
            &[1],
            [0, 0, 0],
            &pump,
            |_, _| true
        ));
    }
    #[test]
    fn parent_pump_routes_to_nested_tanks_in_persisted_order() {
        let mut store = Store::default();
        let mut root = Bag::new(2);
        root.upgrades[0] = tank::set_field(
            &marker(INCEPTION).unwrap(),
            "sophisticatedbackpacks:inventory_order",
            Value::String("incepted_first".into()),
        );
        root.upgrades[1] = marker(tank::ID);
        root.items[0] = with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 2);
        let mut child = Bag::new(0);
        child.upgrades[0] = marker(tank::ID);
        let mut remote = Bag::new(0);
        let mut supply = tank::Tank::default();
        supply.insert("minecraft:water", 2000, 12000);
        remote.upgrades[0] = supply.encode(&marker(tank::ID).unwrap());
        store.bags.insert(1, root);
        store.bags.insert(2, child);
        store.bags.insert(3, remote);
        store.placed.insert(
            3,
            PlacedCarrier {
                dimension: "minecraft:overworld".into(),
                position: [0, -1, 0],
                facing: HorizontalFacing::North,
                waterlogged: false,
                stack: with_new_identity(&marker("sophisticatedbackpacks:backpack").unwrap(), 3)
                    .unwrap(),
            },
        );
        let pump = Pump::decode(&marker(BASIC).unwrap()).unwrap();
        let members = inception::members(&store, 1);
        assert!(adjacent_transfer(
            "minecraft:overworld",
            &mut store,
            (1, 1),
            &members,
            [0, 0, 0],
            &pump,
            |_, _| true
        ));
        let amount = |store: &Store, id, slot: usize| {
            tank::Tank::decode(store.bags[&id].upgrades[slot].as_deref().unwrap())
                .unwrap()
                .amount
        };
        assert_eq!(amount(&store, 2, 0), 1000);
        assert_eq!(amount(&store, 1, 1), 0);
        assert_eq!(amount(&store, 3, 0), 1000);
        store.bags.get_mut(&1).unwrap().items[0] = None;
        let members = inception::members(&store, 1);
        assert!(adjacent_transfer(
            "minecraft:overworld",
            &mut store,
            (1, 1),
            &members,
            [0, 0, 0],
            &pump,
            |_, _| true
        ));
        assert_eq!(amount(&store, 2, 0), 1000);
        assert_eq!(amount(&store, 1, 1), 1000);
    }

    #[test]
    fn tank_transfer_conserves_fluid_and_respects_rate_and_capacity() {
        let mut source = Bag::new(0);
        let mut target = Bag::new(0);
        let raw = marker(tank::ID).unwrap();
        let mut tank = tank::Tank::default();
        assert_eq!(tank.insert("minecraft:water", 2500, 12000), 2500);
        source.upgrades[0] = tank.encode(&raw);
        target.upgrades[0] = Some(raw.clone());
        let pump = Pump::decode(&marker(BASIC).unwrap()).unwrap();
        assert!(transfer(&mut source, &mut target, 1000, &pump));
        let decode = |bag: &Bag| tank::Tank::decode(bag.upgrades[0].as_deref().unwrap()).unwrap();
        assert_eq!(decode(&source).amount, 1500);
        assert_eq!(decode(&target).amount, 1000);
        assert!(transfer(&mut target, &mut source, 300, &pump));
        assert_eq!(decode(&source).amount, 1800);
        assert_eq!(decode(&target).amount, 700);
        let mut lava = tank::Tank::default();
        lava.insert("minecraft:lava", 11900, 12000);
        target.upgrades[0] = lava.encode(&raw);
        assert!(!transfer(&mut source, &mut target, 1000, &pump));
        assert_eq!(decode(&source).amount, 1800);
        assert_eq!(decode(&target).amount, 11900);
        let mut water = tank::Tank::default();
        water.insert("minecraft:water", 11900, 12000);
        target.upgrades[0] = water.encode(&raw);
        assert!(transfer(&mut source, &mut target, 1000, &pump));
        assert_eq!(decode(&source).amount, 1700);
        assert_eq!(decode(&target).amount, 12000);
        assert!(!transfer(&mut source, &mut target, 1000, &pump));
    }

    #[test]
    fn advanced_handler_transfer_respects_fluid_filter_and_toggle() {
        let mut pump = Pump::decode(&marker(ADVANCED).unwrap()).unwrap();
        let mut source = Bag::new(2);
        let mut target = Bag::new(0);
        let raw = marker(tank::ID).unwrap();
        for (slot, fluid) in ["minecraft:water", "minecraft:lava"]
            .into_iter()
            .enumerate()
        {
            let mut state = tank::Tank::default();
            state.insert(fluid, 2000, 12000);
            source.upgrades[slot] = state.encode(&raw);
        }
        target.upgrades[0] = Some(raw);
        pump.filters[0] = Some("minecraft:lava".into());
        assert!(transfer(&mut source, &mut target, 1000, &pump));
        let decode = |bag: &Bag, slot: usize| {
            tank::Tank::decode(bag.upgrades[slot].as_deref().unwrap()).unwrap()
        };
        assert_eq!(decode(&source, 0).amount, 2000);
        assert_eq!(decode(&source, 1).amount, 1000);
        assert_eq!(decode(&target, 0).fluid.as_deref(), Some("minecraft:lava"));
        pump.handlers = false;
        assert!(!adjacent_transfer(
            "minecraft:overworld",
            &mut Store::default(),
            (1, 1),
            &[1],
            [0, 0, 0],
            &pump,
            |_, _| true
        ));
    }

    #[test]
    fn pickup_search_is_bounded_and_distance_controls_cooldown() {
        assert_eq!(PICKUP_OFFSETS[0], ([0, 0, 0], 20));
        for (i, direction) in DIRECTIONS.into_iter().enumerate() {
            assert_eq!(PICKUP_OFFSETS[i + 1], (direction, 20));
        }
        assert_eq!(PICKUP_OFFSETS.len(), 251);
        assert_eq!(
            PICKUP_OFFSETS.iter().find(|(p, _)| *p == [3, 0, 0]),
            Some(&([3, 0, 0], 60))
        );
        assert!(
            PICKUP_OFFSETS
                .iter()
                .all(|(p, _)| p.iter().map(|n| n * n).sum::<i32>() < 16)
        );
    }

    #[test]
    fn world_pickup_and_placement_preserve_valid_block_states() {
        let mut cell = FluidCell {
            state: 1,
            fluid: Some("minecraft:water".into()),
            source: true,
            replaceable: true,
            has_waterlogged_property: false,
            waterlogged: false,
            liquid_block: true,
            blocks_motion: false,
        };
        assert_eq!(
            pickup_replacement(&cell, "minecraft:water[level=0]").as_deref(),
            Some("minecraft:air")
        );
        assert!(!placement_allowed(
            &cell,
            "minecraft:water[level=0]",
            "minecraft:water"
        ));
        cell.source = false;
        assert!(pickup_replacement(&cell, "minecraft:water[level=2]").is_none());
        assert!(placement_allowed(
            &cell,
            "minecraft:water[level=2]",
            "minecraft:water"
        ));
        assert!(!placement_allowed(
            &cell,
            "minecraft:water[level=2]",
            "minecraft:lava"
        ));
        cell.source = true;
        cell.liquid_block = false;
        cell.waterlogged = true;
        cell.has_waterlogged_property = true;
        assert_eq!(
            pickup_replacement(&cell, "minecraft:oak_slab[type=bottom,waterlogged=true]")
                .as_deref(),
            Some("minecraft:oak_slab[type=bottom,waterlogged=false]")
        );
        assert!(pickup_replacement(&cell, "example:custom[waterlogged=true]").is_none());
        assert!(!placement_allowed(
            &cell,
            "minecraft:oak_slab[type=bottom,waterlogged=true]",
            "minecraft:water"
        ));
        cell.fluid = None;
        cell.waterlogged = false;
        cell.source = false;
        assert!(placement_allowed(
            &cell,
            "minecraft:cave_air",
            "minecraft:lava"
        ));
    }

    #[test]
    fn world_bucket_trials_are_exact_across_tanks_and_do_not_mutate_preimage() {
        let mut store = Store::default();
        let mut bag = Bag::new(2);
        let raw = marker(tank::ID).unwrap();
        let cap = tank::capacity(&bag, &bag.upgrades);
        for slot in &mut bag.upgrades[..2] {
            let mut state = tank::Tank::default();
            state.insert("minecraft:water", cap - 600, cap);
            *slot = state.encode(&raw);
        }
        store.bags.insert(1, bag);
        let before = store.bags[&1].upgrades.clone();
        let trial = bucket_trial(&store, &[1], "minecraft:water", true).unwrap();
        assert_eq!(store.bags[&1].upgrades, before);
        assert!(bucket_trial(&trial, &[1], "minecraft:water", true).is_none());
        assert!(bucket_trial(&trial, &[1], "minecraft:lava", false).is_none());
        let drained = bucket_trial(&trial, &[1], "minecraft:water", false).unwrap();
        let amount = |s: &Store| {
            s.bags[&1]
                .upgrades
                .iter()
                .flatten()
                .filter_map(|raw| tank::Tank::decode(raw))
                .map(|t| t.amount)
                .sum::<u32>()
        };
        assert_eq!(amount(&drained), amount(&store));
        assert_eq!(amount(&trial), amount(&store) + 1000);
    }

    #[test]
    fn configured_filter_slots_resize_legacy_state_and_route_cursor_controls() {
        let raw = marker(ADVANCED).unwrap();
        let mut legacy = Pump::decode_with_slots(&raw, 4).unwrap();
        legacy.filters[0] = Some("minecraft:water".into());
        let saved = legacy.encode(&raw).unwrap();
        let config: Config = serde_json::from_str(r#"{"filterSlots":20}"#).unwrap();
        let mut expanded = Pump::decode_with_slots(&saved, config.filter_slots).unwrap();
        assert_eq!(expanded.filters.len(), 20);
        assert!(expanded.matches("minecraft:water"));
        assert!(!expanded.matches("minecraft:lava"));
        let lava = tank::bucket("minecraft:lava_bucket", 1).unwrap();
        assert!(expanded.edit(&saved, FILTER + 19, Some(&lava)));
        assert!(expanded.matches("minecraft:lava"));
        assert!(!expanded.edit(&saved, FILTER + 20, Some(&lava)));
        let controls = expanded.controls(true);
        let filter_controls: Vec<_> = controls.iter().filter(|c| Pump::is_filter(c.1)).collect();
        assert_eq!(filter_controls.len(), 20);
        assert_eq!(expanded.cursor_mask().count_ones(), 20);
        assert_eq!(expanded.cursor_mask() & (1 << 45), 0);
        assert!(
            filter_controls
                .iter()
                .all(|c| expanded.cursor_mask() & (1u64 << c.0) != 0)
        );
        let saved = expanded.encode(&raw).unwrap();
        let reduced = Pump::decode_with_slots(&saved, 1).unwrap();
        assert_eq!(reduced.filters.len(), 1);
        assert!(!reduced.matches("minecraft:lava"));
        assert_eq!(
            Pump::decode_with_slots(&marker(BASIC).unwrap(), 20)
                .unwrap()
                .cursor_mask(),
            0
        );
    }

    #[test]
    fn basic_rate_uses_release_floor_and_truncated_stack_multiplier() {
        let mut bag = Bag::new(5);
        assert_eq!(max_transfer(&bag, Config::default()), 1000);
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_upgrade_starter_tier");
        let config = Config {
            max_input_output: 200,
            ..Config::default()
        };
        assert_eq!(max_transfer(&bag, config), 2000);
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_upgrade_tier_3");
        assert_eq!(max_transfer(&bag, config), 16000);
    }
    #[test]
    fn bucket_exchange_observes_direction_filter_and_exact_capacity() {
        let raw = marker(ADVANCED).unwrap();
        let mut pump = Pump::decode(&raw).unwrap();
        assert!(pump.hand && pump.handlers && !pump.world && pump.input);
        assert!(!Pump::decode(&marker(BASIC).unwrap()).unwrap().hand);
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker(tank::ID);
        pump.filters[0] = Some("minecraft:lava".into());
        let water = tank::bucket("minecraft:water_bucket", 1).unwrap();
        assert!(hand_exchange(&mut bag, &pump, &water).is_none());
        assert_eq!(
            tank::Tank::decode(bag.upgrades[0].as_deref().unwrap())
                .unwrap()
                .amount,
            0
        );
        pump.filters[0] = None;
        assert_eq!(
            item_id(&hand_exchange(&mut bag, &pump, &water).unwrap()).as_deref(),
            Some("minecraft:bucket")
        );
        pump.input = false;
        let empty = tank::bucket("minecraft:bucket", 1).unwrap();
        assert_eq!(
            item_id(&hand_exchange(&mut bag, &pump, &empty).unwrap()).as_deref(),
            Some("minecraft:water_bucket")
        );
        assert!(hand_exchange(&mut bag, &pump, &empty).is_none());
        assert_eq!(Pump::decode(&pump.encode(&raw).unwrap()), Some(pump));
    }

    #[test]
    fn bucket_input_spans_tanks_and_rejects_incomplete_total_capacity() {
        let pump = Pump::decode(&marker(ADVANCED).unwrap()).unwrap();
        let mut bag = Bag::new(2);
        let tank = marker(tank::ID).unwrap();
        let capacity = tank::capacity(&bag, &bag.upgrades);
        for slot in &mut bag.upgrades[..2] {
            let mut state = tank::Tank::default();
            state.insert("minecraft:water", capacity - 600, capacity);
            *slot = state.encode(&tank);
        }
        let water = tank::bucket("minecraft:water_bucket", 1).unwrap();
        assert!(hand_exchange(&mut bag, &pump, &water).is_some());
        let amounts: Vec<_> = bag.upgrades[..2]
            .iter()
            .map(|raw| tank::Tank::decode(raw.as_deref().unwrap()).unwrap().amount)
            .collect();
        assert_eq!(amounts, [capacity, capacity - 200]);
        let before = bag.upgrades.clone();
        assert!(hand_exchange(&mut bag, &pump, &water).is_none());
        assert_eq!(bag.upgrades, before);
    }
}
