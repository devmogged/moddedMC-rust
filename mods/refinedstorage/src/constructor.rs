//! v3.2.1 Constructor configuration, scheduling, digital item drops and
//! journaled native block placement, including supported multi-cell plans.
use crate::{
    Runtime,
    autocrafting::Resource,
    bridge, decorated,
    fluid_storage::{
        self, BucketTargets, Resource as Fluid,
        combined_banks::{Banks, MachinePayment},
    },
    indicator,
    network::{self, Network},
    player_storage,
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy::{self, Redstone},
    transfer::{self, FILTER_SLOTS, Filters},
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::{ContentEvent, EntitySnapshot, UNLOADED_STATE, World},
    fluid_world::{self, LinkedNativeFluidCell},
    interaction::{BlockUseResult, PlayerWillDestroy, UseBlock},
    inventory_menu::{Action, Control},
    multi_entity_cas::Participant,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub(crate) mod drop_output;

const KEY: &str = "refinedstorage_constructor";
const SCHEDULE: u64 = 1870;
const DROP: u64 = 1871;
pub const AUTOCRAFTING_UPGRADE: &str = "refinedstorage:autocrafting_upgrade";
const ACTOR: &str =
    "com.refinedmods.refinedstorage.common.constructordestructor.ConstructorNetworkNode";
const ROCKET: &str = "minecraft:firework_rocket";
const SPEED: &str = "refinedstorage:speed_upgrade";
const STACK: &str = "refinedstorage:stack_upgrade";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ResultIndicator {
    #[default]
    None,
    Missing,
    Crafting,
    CraftingMissing,
}

impl ResultIndicator {
    fn display(self) -> Option<Vec<u8>> {
        let (icon, label) = match self {
            Self::None => return None,
            Self::Missing => ("minecraft:red_stained_glass_pane", "Resource missing"),
            Self::Crafting => ("minecraft:crafting_table", "Autocrafting was started"),
            Self::CraftingMissing => (
                "minecraft:yellow_stained_glass_pane",
                "Autocrafting missing resources",
            ),
        };
        decorated(&Stack::of(icon)?, Some(label), &[], false)
    }
}

#[derive(Clone, Copy)]
enum Filter<'a> {
    Item(&'a Stack),
    Fluid(&'a Fluid),
}

impl Filter<'_> {
    fn matches(self, saved: &Resource) -> bool {
        match (self, saved) {
            (Self::Item(item), Resource::Item(saved)) => item.same_item(saved),
            (Self::Fluid(fluid), Resource::Fluid(saved)) => fluid == saved,
            _ => false,
        }
    }

    fn owned(self) -> Resource {
        match self {
            Self::Item(item) => Resource::Item(item.clone()),
            Self::Fluid(fluid) => Resource::Fluid(fluid.clone()),
        }
    }

    fn icon(self) -> Option<Vec<u8>> {
        match self {
            Self::Item(item) => item.with_count(1),
            Self::Fluid(fluid) => {
                let icon = fluid_storage::bucket_item(fluid);
                decorated(
                    &Stack::of(icon.as_deref().unwrap_or("minecraft:bucket"))?,
                    Some(&format!("Fluid: {}", fluid.id)),
                    &[],
                    false,
                )
            }
        }
    }
}

/// The release retains the last result at an unchanged compact task index,
/// never serializes it, and displays NONE for empty ghost slots.
#[derive(Default)]
struct WorkHistory {
    incarnation: u64,
    tasks: Vec<(Resource, ResultIndicator)>,
}

impl WorkHistory {
    fn reconcile(&mut self, incarnation: u64, config: &Constructor) {
        if self.incarnation == incarnation
            && self.tasks.len() == config.resources().flatten().count()
            && self
                .tasks
                .iter()
                .zip(config.resources().flatten())
                .all(|((old, _), new)| new.matches(old))
        {
            return;
        }
        let old = std::mem::take(&mut self.tasks);
        self.tasks = config
            .resources()
            .flatten()
            .enumerate()
            .map(|(index, filter)| {
                let previous = old
                    .get(index)
                    .filter(|(prior, _)| self.incarnation == incarnation && filter.matches(prior));
                (
                    filter.owned(),
                    previous.map_or(ResultIndicator::None, |(_, result)| *result),
                )
            })
            .collect();
        self.incarnation = incarnation;
    }

    fn indicators(&self, config: &Constructor) -> [ResultIndicator; FILTER_SLOTS] {
        let mut compact = self.tasks.iter();
        let mut filters = config.resources();
        std::array::from_fn(|_| {
            if filters.next().flatten().is_some() {
                compact
                    .next()
                    .map_or(ResultIndicator::None, |(_, result)| *result)
            } else {
                ResultIndicator::None
            }
        })
    }
}

type Histories = HashMap<String, HashMap<Pos, WorkHistory>>;
static HISTORY: LazyLock<Mutex<Histories>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn observe_events(api: Runtime, dimension: &str, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Ok(mut all) = HISTORY.lock() else { return };
    let Some(sites) = all.get_mut(dimension) else {
        return;
    };
    for event in events {
        if matches!(
            event.reason,
            moddedmc_api::content::UNLOADED | moddedmc_api::content::MOVED_STATE_CHANGED
        ) || !crate::blocks::node(api.content, event.state)
            .is_some_and(|node| node.role == network::Role::Constructor)
        {
            sites.remove(&event.position);
        }
    }
}

fn with_history<R>(
    world: World<'_>,
    site: Pos,
    incarnation: u64,
    config: &Constructor,
    visit: impl FnOnce(&mut WorkHistory) -> R,
) -> Option<R> {
    let dimension = world.dimension_id()?;
    let mut all = HISTORY.lock().ok()?;
    let by_site = if let Some(existing) = all.get_mut(dimension) {
        existing
    } else {
        all.entry(dimension.to_owned()).or_default()
    };
    let history = by_site.entry(site).or_default();
    history.reconcile(incarnation, config);
    Some(visit(history))
}

fn display_indicators(
    world: World<'_>,
    site: Pos,
    incarnation: u64,
    config: &Constructor,
    slots: &mut [Option<Vec<u8>>],
) {
    let indicators = with_history(world, site, incarnation, config, |history| {
        history.indicators(config)
    })
    .unwrap_or_default();
    for (slot, result) in slots[9..18].iter_mut().zip(indicators) {
        *slot = result.display();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scheduling {
    #[default]
    Default,
    RoundRobin,
    Random,
}

impl Scheduling {
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Default => Self::RoundRobin,
            Self::RoundRobin => Self::Random,
            Self::Random => Self::Default,
        }
    }
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::RoundRobin => "Round robin",
            Self::Random => "Random",
        }
    }
    pub(crate) fn from_id(id: i8) -> Option<Self> {
        match id {
            0 => Some(Self::Default),
            1 => Some(Self::RoundRobin),
            2 => Some(Self::Random),
            _ => None,
        }
    }

    /// The released scheduler scans only the suffix for round robin and
    /// advances the original index, not the successful task's index.
    pub(crate) fn execute(
        self,
        index: &mut usize,
        count: usize,
        mut seed: u64,
        mut run: impl FnMut(usize) -> bool,
    ) -> bool {
        if count == 0 {
            return false;
        }
        let success = match self {
            Self::Default => (0..count).any(&mut run),
            Self::RoundRobin => (*index % count..count).any(&mut run),
            Self::Random => {
                let mut order: Vec<_> = (0..count).collect();
                for end in (1..order.len()).rev() {
                    seed = seed.wrapping_add(0x9e3779b97f4a7c15);
                    let mut value = seed;
                    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
                    value ^= value >> 31;
                    order.swap(end, (value % (end as u64 + 1)) as usize);
                }
                order.into_iter().any(run)
            }
        };
        if self == Self::RoundRobin {
            *index = if success {
                (*index % count + 1) % count
            } else {
                0
            };
        }
        success
    }
}

#[derive(Clone, Debug, Default)]
pub struct Constructor {
    pub filters: Filters,
    pub fluid_filters: [Option<Fluid>; FILTER_SLOTS],
    pub fluid_edit: bool,
    pub upgrades: Vec<Stack>,
    pub redstone: Redstone,
    pub fuzzy: bool,
    pub drop_items: bool,
    pub scheduling: Scheduling,
    pub index: usize,
}

impl Constructor {
    fn resources(&self) -> impl Iterator<Item = Option<Filter<'_>>> {
        self.filters
            .iter()
            .zip(&self.fluid_filters)
            .map(|(item, fluid)| {
                fluid
                    .as_ref()
                    .map(Filter::Fluid)
                    .or_else(|| item.as_ref().map(Filter::Item))
            })
    }

    pub fn install_item(&mut self, item: &Stack) -> bool {
        let limit = match item.id.as_str() {
            SPEED => 4,
            STACK | AUTOCRAFTING_UPGRADE => 1,
            _ => return false,
        };
        if self.upgrades.len() == 4
            || self.upgrades.iter().filter(|u| u.id == item.id).count() >= limit
        {
            return false;
        }
        let Some(one) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        self.upgrades.push(one);
        true
    }
    pub fn work_tick_rate(&self) -> u64 {
        20 - 2 * self.upgrades.iter().filter(|u| u.id == SPEED).count() as u64
    }
    fn quota(&self) -> u32 {
        if self.upgrades.iter().any(|u| u.id == STACK) {
            64
        } else {
            1
        }
    }
    /// Default and random stop at the first success. Round robin scans only
    /// the suffix from its persisted index, increments the *old* index on
    /// success, and resets on failure, as in the released Java implementation.
    fn execute(&mut self, seed: u64, mut run: impl FnMut(usize, Filter<'_>) -> bool) -> bool {
        let mut index = self.index;
        let tasks: Vec<_> = self.resources().flatten().collect();
        let success = self
            .scheduling
            .execute(&mut index, tasks.len(), seed, |i| run(i, tasks[i]));
        self.index = index;
        success
    }
}

impl Settings for Constructor {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(raw) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(raw) = raw else {
            return None;
        };
        let flag = |key| match raw.get(key)? {
            Value::Byte(0) => Some(false),
            Value::Byte(1) => Some(true),
            _ => None,
        };
        let (
            Value::Byte(signal),
            Value::Byte(scheduling),
            Value::Int(index),
            Value::List(filters),
            Value::List(upgrades),
        ) = (
            raw.get("signal")?,
            raw.get("schedule")?,
            raw.get("index")?,
            raw.get("filters")?,
            raw.get("upgrades")?,
        )
        else {
            return None;
        };
        let filters = Filters::decode(filters)?;
        let mut state = Self {
            redstone: Redstone::from_id(*signal)?,
            fuzzy: flag("fuzzy")?,
            drop_items: flag("drop")?,
            scheduling: Scheduling::from_id(*scheduling)?,
            index: usize::try_from(*index).ok()?,
            fluid_filters: transfer::decode_fluid_filters(raw, &filters)?,
            fluid_edit: transfer::fluid_edit(raw)?,
            filters,
            upgrades: Vec::new(),
        };
        for entry in upgrades {
            let item = crate::upgrade::decode_installed(entry)?;
            if !state.install_item(&item) {
                return None;
            }
        }
        Some(state)
    }
    fn encode(&self, root: &mut Compound) -> Option<()> {
        root.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("signal".into(), Value::Byte(self.redstone.id())),
                ("fuzzy".into(), Value::Byte(i8::from(self.fuzzy))),
                ("drop".into(), Value::Byte(i8::from(self.drop_items))),
                ("schedule".into(), Value::Byte(self.scheduling as i8)),
                ("index".into(), Value::Int(i32::try_from(self.index).ok()?)),
                ("filters".into(), Value::List(self.filters.encode())),
                (
                    "fluid_filters".into(),
                    transfer::encode_fluid_filters(&self.fluid_filters)?,
                ),
                ("fluid_edit".into(), Value::Byte(i8::from(self.fluid_edit))),
                (
                    "upgrades".into(),
                    Value::List(
                        self.upgrades
                            .iter()
                            .map(crate::upgrade::encode_installed)
                            .collect(),
                    ),
                ),
            ])),
        );
        Some(())
    }
}

pub fn use_block(
    api: Runtime,
    ctx: &mut UseBlock<'_>,
    player: &Player<'_>,
    held: Option<&Stack>,
) -> BlockUseResult {
    if let Some(item) = held {
        if matches!(item.id.as_str(), SPEED | STACK | AUTOCRAFTING_UPGRADE) {
            let prepared = settings::prepare::<Constructor, _>(ctx.world, ctx.position, |state| {
                state.install_item(item).then_some(())
            });
            let installed = prepared.is_some_and(|(before, bytes, ())| {
                player_storage::debit_held(api, ctx, item, 1, ctx.position, &before, &bytes)
            });
            ctx.action_bar(if installed {
                "Constructor upgrade installed"
            } else {
                "No room for upgrade or inventory changed"
            });
            return BlockUseResult::Success;
        }
        return BlockUseResult::TryEmptyHand;
    }
    let _ = crate::show(player, ctx.world, ctx.position, 0, crate::Opened::AtBlock);
    BlockUseResult::Success
}

pub fn render(
    world: World<'_>,
    site: Pos,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<String> {
    let snapshot = world.entity_snapshot(site)?;
    let state = Constructor::decode(&fastnbt::from_bytes(&snapshot.nbt).ok()?)?;
    for (index, filter) in state.resources().enumerate() {
        slots[index] = filter.and_then(Filter::icon);
        controls.push(Control {
            slot: index as u8,
            tag: crate::REMOVE_FILTER + index as u64,
        });
    }
    display_indicators(world, site, snapshot.incarnation, &state, slots);
    for (index, item) in state.upgrades.iter().enumerate() {
        slots[18 + index] = Some(item.raw.clone());
        controls.push(Control {
            slot: (18 + index) as u8,
            tag: crate::REMOVE_UPGRADE + index as u64,
        });
    }
    for (slot, tag, icon, label) in [
        (45, SCHEDULE, "minecraft:clock", state.scheduling.name()),
        (
            47,
            DROP,
            "minecraft:dropper",
            if state.drop_items {
                "Drop items"
            } else {
                "Place resources"
            },
        ),
        (
            49,
            crate::PORT_POWER,
            state.redstone.icon(),
            state.redstone.name(),
        ),
        (
            52,
            crate::PORT_RESOURCE,
            if state.fluid_edit {
                "minecraft:water_bucket"
            } else {
                "minecraft:chest"
            },
            if state.fluid_edit {
                "Sample fluids"
            } else {
                "Sample items"
            },
        ),
        (
            51,
            crate::PORT_FUZZY,
            "minecraft:gray_dye",
            if state.fuzzy {
                "Fuzzy: On"
            } else {
                "Fuzzy: Off"
            },
        ),
    ] {
        slots[slot] = Stack::of(icon).and_then(|item| decorated(&item, Some(label), &[], false));
        controls.push(Control {
            slot: slot as u8,
            tag,
        });
    }
    slots[53] = indicator("minecraft:barrier");
    controls.push(Control {
        slot: 53,
        tag: crate::PORT_CLEAR,
    });
    Some("Constructor".into())
}

pub fn menu_action(api: Runtime, ctx: &Action<'_>, site: Pos) -> bool {
    if (crate::REMOVE_FILTER..crate::REMOVE_FILTER + FILTER_SLOTS as u64).contains(&ctx.tag) {
        let Some(item) = crate::cursor_ghost(&api, ctx) else {
            return false;
        };
        return settings::update::<Constructor>(ctx.world, site, |state| {
            transfer::set_resource_filter(
                &mut state.filters,
                &mut state.fluid_filters,
                state.fluid_edit,
                (ctx.tag - crate::REMOVE_FILTER) as usize,
                item.as_ref(),
            )
        });
    }
    if (crate::REMOVE_UPGRADE..crate::REMOVE_UPGRADE + 4).contains(&ctx.tag) {
        let edit = settings::prepare::<Constructor, _>(ctx.world, site, |state| {
            let index = (ctx.tag - crate::REMOVE_UPGRADE) as usize;
            (index < state.upgrades.len()).then(|| state.upgrades.remove(index))
        });
        return edit.is_some_and(|(before, bytes, item)| {
            player_storage::receive(
                api,
                &ctx.player,
                ctx.world,
                site,
                &before,
                &bytes,
                &item.raw,
            )
        });
    }
    settings::update::<Constructor>(ctx.world, site, |state| {
        match ctx.tag {
            SCHEDULE => {
                state.scheduling = state.scheduling.next();
                state.index = 0;
            }
            DROP => state.drop_items = !state.drop_items,
            crate::PORT_POWER => state.redstone = state.redstone.next(),
            crate::PORT_FUZZY => state.fuzzy = !state.fuzzy,
            crate::PORT_RESOURCE => state.fluid_edit = !state.fluid_edit,
            crate::PORT_CLEAR => {
                return transfer::clear_resource_filters(
                    &mut state.filters,
                    &mut state.fluid_filters,
                );
            }
            _ => return false,
        }
        true
    })
}

pub fn drop_upgrades(api: Runtime, ctx: &PlayerWillDestroy<'_>) {
    let Some((before, bytes, items)) =
        settings::prepare::<Constructor, _>(ctx.world, ctx.position, |state| {
            (!state.upgrades.is_empty()).then(|| std::mem::take(&mut state.upgrades))
        })
    else {
        return;
    };
    if !ctx.world.compare_entity(ctx.position, &before, &bytes) {
        return;
    }
    for item in items {
        if api
            .stacks
            .spawn(ctx.world, center(ctx.position), [0.0, 0.05, 0.0], &item.raw)
            .is_none()
            && !settings::update::<Constructor>(ctx.world, ctx.position, |state| {
                state.install_item(&item)
            })
        {
            moddedmc_api::error("refinedstorage: Constructor upgrade drop and recovery failed");
        }
    }
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

/// The constructor calls vanilla DefaultDispenseItemBehavior.spawnItem with
/// spread 6, using the incoming direction and the center of its target cell.
struct DispenseMotion {
    position: [f64; 3],
    direction: [f64; 3],
    seed: u64,
}

impl DispenseMotion {
    fn new(site: Pos, target: Pos, seed: u64) -> Self {
        let direction = [
            f64::from(site.x) - f64::from(target.x),
            f64::from(site.y) - f64::from(target.y),
            f64::from(site.z) - f64::from(target.z),
        ];
        let mut position = center(target);
        if direction[1] < 0.0 {
            position[1] -= 0.05;
        }
        position[1] -= if direction[1] != 0.0 { 0.125 } else { 0.15625 };
        Self {
            position,
            direction,
            seed,
        }
    }

    fn next(&mut self) -> [f64; 3] {
        // SplitMix64 samples independent uniform values without another crate
        // or a global RNG lock. The source uses the world's RandomSource;
        // the distribution is identical, not its particular seeded sequence.
        let seed = &mut self.seed;
        dispense_velocity(self.direction, || {
            *seed = seed.wrapping_add(0x9e3779b97f4a7c15);
            let mut value = *seed;
            value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
            value ^= value >> 31;
            (value >> 11) as f64 / ((1u64 << 53) as f64)
        })
    }
}

fn dispense_velocity(direction: [f64; 3], mut uniform: impl FnMut() -> f64) -> [f64; 3] {
    let speed = uniform() * 0.1 + 0.2;
    let mut triangle = |mode| mode + 0.0172275 * 6.0 * (uniform() - uniform());
    [
        triangle(direction[0] * speed),
        triangle(0.2),
        triangle(direction[2] * speed),
    ]
}

/// Each accepted digital extraction owns the exact stack until it becomes
/// an entity. A rejected spawn restores the guarded preimage. This does not
/// claim cross-owner crash atomicity or support external storage.
#[derive(PartialEq, Eq)]
enum DropResult {
    Success,
    Missing,
    Skipped,
}

fn dispense(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    motion: &mut DispenseMotion,
    filter: &Stack,
    quota: u32,
) -> DropResult {
    let Some(sources) = storage_policy::targets(api, world, net, false) else {
        return DropResult::Skipped;
    };
    let mut remaining = quota;
    let mut failed = false;
    for source in sources {
        if remaining == 0 {
            break;
        }
        let Some((before, bytes, moved)) = source.prepare_move(world, filter, remaining, false)
        else {
            continue;
        };
        let Some(raw) = filter.with_count(moved.accepted) else {
            failed = true;
            break;
        };
        if !world.compare_entity(source.site, &before, &bytes) {
            failed = true;
            break;
        }
        let velocity = motion.next();
        if api
            .stacks
            .spawn(world, motion.position, velocity, &raw)
            .is_none()
        {
            let after = EntitySnapshot {
                state: before.state,
                incarnation: before.incarnation,
                nbt: bytes,
            };
            if !world.compare_entity(source.site, &after, &before.nbt) {
                moddedmc_api::error(
                    "refinedstorage: Constructor spawn failed and extraction could not be restored",
                );
            }
            failed = true;
            break;
        }
        remaining -= moved.accepted;
    }
    if remaining < quota {
        DropResult::Success
    } else if failed {
        DropResult::Skipped
    } else {
        DropResult::Missing
    }
}

/// The first physical placement cohort has at most one ordinary Exterior
/// contact with a loaded, static policy and direct Controller adjacency.
struct PlacementContact {
    site: Pos,
    endpoint: transfer::Endpoint,
    before: EntitySnapshot,
    policy: transfer::External,
}

type PlacementRoute = [(Pos, EntitySnapshot); 2];

fn placement_contacts(
    api: Runtime,
    world: World<'_>,
    net: &Network,
) -> Option<Vec<PlacementContact>> {
    let mut ordinary = Vec::new();
    for &(site, face) in &net.external {
        let endpoint = transfer::endpoint(site, face)?;
        let mut state = [UNLOADED_STATE];
        if !world.read(&[endpoint.pos], &mut state) || state[0] == UNLOADED_STATE {
            return None;
        }
        if crate::blocks::is_interface(state[0]) {
            continue;
        }
        if !ordinary.is_empty()
            || !(0..6).any(|side| network::neighbor(net.controller, side) == Some(site))
        {
            // Do not infer support for independent or aliased extra providers.
            return None;
        }
        let before = world.entity_snapshot(site)?;
        let node = crate::blocks::node(api.content, before.state)?;
        if node.role != network::Role::External || node.face != face {
            return None;
        }
        let policy = transfer::External::decode(&fastnbt::from_bytes(&before.nbt).ok()?)?;
        if policy.redstone != Redstone::Ignore {
            // No unpinned dynamic redstone provider in this paid cohort.
            return None;
        }
        ordinary.push(PlacementContact {
            site,
            endpoint,
            before,
            policy,
        });
    }
    Some(ordinary)
}

fn item_placement_route(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    (target, face): (Pos, u8),
    filter: &Stack,
) -> Option<PlacementRoute> {
    let machine = network::neighbor(target, face ^ 1)?;
    if !(0..6).any(|side| network::neighbor(net.controller, side) == Some(machine)) {
        return None;
    }
    let route = bridge::route_witnesses(world, [machine, net.controller])?;
    let node = crate::blocks::node(api.content, route[0].1.state)?;
    let (controller, _) = crate::blocks::kind(api.content, route[1].1.state)?;
    let configured = Constructor::decode(&fastnbt::from_bytes(&route[0].1.nbt).ok()?)?;
    (node.role == network::Role::Constructor
        && node.face == face
        && controller.base() == "refinedstorage:controller"
        && !configured.drop_items
        && configured
            .redstone
            .active(world.has_neighbor_signal(machine))
        && configured
            .resources()
            .flatten()
            .any(|resource| matches!(resource, Filter::Item(item) if item.same_item(filter))))
    .then_some(route)
}

fn placement_guards<'a>(
    route: &'a PlacementRoute,
    contact: &'a PlacementContact,
) -> [Participant<'a>; 3] {
    let [machine, controller] = bridge::route_participants(route);
    [
        machine,
        controller,
        Participant {
            position: contact.site,
            expected: &contact.before,
            replacement: &contact.before.nbt,
        },
    ]
}

fn placement_result(success: bool) -> DropResult {
    if success {
        DropResult::Success
    } else {
        DropResult::Skipped
    }
}

fn place_physical(
    api: Runtime,
    world: World<'_>,
    route: &PlacementRoute,
    contact: &PlacementContact,
    (target, face): (Pos, u8),
    filter: &Stack,
) -> Option<DropResult> {
    use crate::item_exchange::{Change, ExternalSlots};
    use moddedmc_api::containers::{NativeSlotDebit, require_machine_native_item_placement};

    let refusal = Some(DropResult::Skipped);
    if !contact.policy.permits_item(filter, false) {
        // Statically disallowed is a genuine skip, not a stale admitted quote.
        return None;
    }
    let Some(slots) = ExternalSlots::open_readonly(api, world, contact.endpoint) else {
        return refusal;
    };
    let Some(quote) = slots.first_exact_debit(&contact.policy, filter) else {
        return refusal;
    };
    let (item, change) = quote?;
    let guards = placement_guards(route, contact);
    Some(placement_result(match change {
        Change::Entity {
            site,
            before,
            replacement,
        } => {
            if site != contact.endpoint.pos {
                return refusal;
            }
            let Some(raw) = crate::mixed_export::native_stack(&item, 1) else {
                return refusal;
            };
            let mut participants = Vec::from(guards);
            participants.push(Participant {
                position: site,
                expected: &before,
                replacement: &replacement,
            });
            // The registered owner's own exact quote and the native-selected
            // placement use the same existing loaded Content journal.
            world.place_block_item_plan_journaled(
                target,
                face ^ 1,
                [0.5; 3],
                0.,
                0.,
                &raw,
                &participants,
            )
        }
        Change::Slot {
            endpoint,
            slot,
            state,
            expected,
            raw,
            insert,
            ..
        } => {
            if insert
                || endpoint != contact.endpoint
                || !Stack::parse(&raw).is_some_and(|paid| paid.count == 1 && paid.same_item(&item))
            {
                return refusal;
            }
            let Ok(placement) = require_machine_native_item_placement() else {
                return refusal;
            };
            placement.place(
                world,
                NativeSlotDebit {
                    position: endpoint.pos,
                    state,
                    slot,
                    face: endpoint.face,
                    count: 1,
                    expected: &expected,
                },
                &guards,
                (target, face ^ 1),
                [0.5; 3],
                0.,
                0.,
            )
        }
    }))
}

/// Block placement consumes exactly one item, even with the stack upgrade.
/// Never debit the source separately from the host's durable placement plan.
fn place(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    target: Pos,
    face: u8,
    filter: &Stack,
) -> DropResult {
    use crate::transfer::Provider;

    let mut states = [UNLOADED_STATE];
    if !world.read(&[target], &mut states) || states[0] == UNLOADED_STATE {
        return DropResult::Skipped;
    }
    let Some(id) = api.content.describe_state(states[0]) else {
        return DropResult::Skipped;
    };
    // The release reports success without extracting when the target is occupied.
    if !matches!(
        id.as_str(),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ) {
        return DropResult::Success;
    }
    let (Some(sources), Some(contacts), Some(raw)) = (
        storage_policy::targets(api, world, net, false),
        placement_contacts(api, world, net),
        filter.with_count(1),
    ) else {
        return DropResult::Skipped;
    };
    let contact = contacts.first();
    let route = if contact.is_some() {
        if sources.iter().any(storage_policy::Target::is_interface) {
            return DropResult::Skipped;
        }
        let Some(route) = item_placement_route(api, world, net, (target, face), filter) else {
            return DropResult::Skipped;
        };
        Some(route)
    } else {
        None
    };
    let external = contacts
        .iter()
        .map(|contact| (contact.endpoint, contact.policy.clone()))
        .collect::<Vec<_>>();
    for provider in transfer::providers(&external, &sources, false) {
        match provider {
            Provider::Digital(source) => {
                let Some((before, replacement, moved)) =
                    source.prepare_move(world, filter, 1, false)
                else {
                    continue;
                };
                if moved.accepted != 1 || moved.stored != 1 {
                    return DropResult::Skipped;
                }
                // If a higher-priority physical policy was examined, pin its
                // actual Exterior together with the existing owned roots.
                let mut participants = match (route.as_ref(), contact) {
                    (Some(route), Some(contact)) => Vec::from(placement_guards(route, contact)),
                    (None, None) => Vec::new(),
                    _ => return DropResult::Skipped,
                };
                participants.push(Participant {
                    position: source.site,
                    expected: &before,
                    replacement: &replacement,
                });
                return placement_result(world.place_block_item_plan_journaled(
                    target,
                    face ^ 1,
                    [0.5; 3],
                    0.,
                    0.,
                    &raw,
                    &participants,
                ));
            }
            Provider::Physical(endpoint, _) => {
                let (Some(route), Some(contact)) = (route.as_ref(), contact) else {
                    return DropResult::Skipped;
                };
                if endpoint != contact.endpoint {
                    return DropResult::Skipped;
                }
                if let Some(result) =
                    place_physical(api, world, route, contact, (target, face), filter)
                {
                    return result;
                }
            }
        }
    }
    DropResult::Missing
}

/// Fabric's Fireworks strategy uses the actual one paid stack, even when
/// the facing cell is occupied. Do not route it through ordinary block placement.
fn launch_firework(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    (site, face): (Pos, u8),
    filter: &Stack,
) -> DropResult {
    let Ok(launch) = moddedmc_api::projectile_world::require_machine_fireworks() else {
        return DropResult::Skipped;
    };
    let (Some(machine), Some(sources), Some(rocket)) = (
        world.entity_snapshot(site),
        storage_policy::targets(api, world, net, false),
        filter.with_count(1),
    ) else {
        return DropResult::Skipped;
    };
    for source in sources {
        let Some((before, replacement, paid)) = source.prepare_move(world, filter, 1, false) else {
            continue;
        };
        let payment = [
            Participant {
                position: site,
                expected: &machine,
                replacement: &machine.nbt,
            },
            Participant {
                position: source.site,
                expected: &before,
                replacement: &replacement,
            },
        ];
        return if paid.accepted == 1
            && launch.place(world, (site, machine.state, face), &payment, &rocket)
        {
            DropResult::Success
        } else {
            DropResult::Skipped
        };
    }
    DropResult::Missing
}

/// Refined Storage's Fabric placement strategy requires one whole source.
/// The host couples every planned debit to native placement and flow; no
/// preimage is changed if either the destination or any source disagrees.
fn place_fluid(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    destination: (Pos, u32),
    fluid: &Fluid,
) -> DropResult {
    let vanilla = placement_cue(fluid);
    let Some(cue) = vanilla.or_else(|| registered_machine_cue(fluid)) else {
        return DropResult::Skipped;
    };
    let (placement, sources) = if vanilla.is_some() {
        let Ok(placement) = fluid_world::require_machine_source_placement()
            .or_else(|_| fluid_world::require_source_placement())
        else {
            return DropResult::Skipped;
        };
        let Some(sources) = BucketTargets::network(api, world, net, false) else {
            return DropResult::Skipped;
        };
        (placement, sources)
    } else {
        let Ok(placement) = fluid_world::require_machine_source_placement() else {
            return DropResult::Skipped;
        };
        let Some(targets) = storage_policy::targets(api, world, net, false) else {
            return DropResult::Skipped;
        };
        // A custom native source currently uses only ordinary owned digital
        // banks. Refuse a mixed provider order rather than skip its candidates.
        if targets.iter().any(storage_policy::Target::is_interface)
            || transfer::external_connections(world, net, false)
                .iter()
                .any(|(_, policy)| policy.can_extract)
        {
            return DropResult::Skipped;
        }
        (placement, BucketTargets::digital(targets))
    };
    let result = place_funded_fluid(
        api,
        world,
        (world, &sources),
        destination.0,
        fluid,
        cue,
        |banks| placement.place(world, destination, &fluid.id, banks),
    );
    // Custom callback-bearing registrations are fail-closed in the host.
    // Missing custom stock must not start a new autocraft through this
    // bounded ordinary paid-placement route.
    if vanilla.is_none() && result == DropResult::Missing {
        DropResult::Skipped
    } else {
        result
    }
}

/// A complete native source and its sound belong to the destination world,
/// while the exact full-bucket quote belongs to the paying network.
fn place_funded_fluid(
    api: Runtime,
    destination_world: World<'_>,
    (source_world, sources): (World<'_>, &BucketTargets),
    target: Pos,
    fluid: &Fluid,
    cue: &str,
    compare: impl FnOnce(&[Participant<'_>]) -> bool,
) -> DropResult {
    let Some(edits) = sources.prepare(source_world, fluid, false, Some(ACTOR)) else {
        return DropResult::Missing;
    };
    let participants: Vec<_> = edits
        .iter()
        .map(|cell| Participant {
            position: cell.site,
            expected: &cell.before,
            replacement: &cell.replacement,
        })
        .collect();
    if !compare(&participants) {
        return DropResult::Skipped;
    }
    emit_fluid_placement(api, destination_world, target, cue)
}

fn placement_cue(fluid: &Fluid) -> Option<&'static str> {
    if !fluid.components.is_empty() {
        return None;
    }
    match fluid.id.as_str() {
        "minecraft:water" => Some("minecraft:item.bucket.empty"),
        "minecraft:lava" => Some("minecraft:item.bucket.empty_lava"),
        _ => None,
    }
}

/// Read only the live native identity and release cue. The host independently
/// fences the exact source block and refuses any custom placement callback.
fn registered_machine_cue(fluid: &Fluid) -> Option<&'static str> {
    if !fluid.components.is_empty() {
        return None;
    }
    let identity = fluid_world::require_registration().ok()?.by_fluid(&fluid.id)?;
    if identity.source != fluid.id {
        return None;
    }
    let native = fluid_world::require_placement().ok()?.definition(&fluid.id)?;
    if native.properties.experience_vaporize_on_placement {
        return None;
    }
    let lava = moddedmc_api::tags::require().ok()?.values("fluid", "minecraft:lava")?;
    Some(if lava.iter().any(|id| id == &fluid.id) {
        "minecraft:item.bucket.empty_lava"
    } else {
        "minecraft:item.bucket.empty"
    })
}

fn emit_fluid_placement(api: Runtime, world: World<'_>, target: Pos, cue: &str) -> DropResult {
    let at = center(target);
    api.effects
        .play_sound(world, at, cue, moddedmc_api::abi::SOUND_BLOCKS, 1.0, 1.0);
    api.effects
        .emit_game_event(world, "minecraft:fluid_place", at, None);
    DropResult::Success
}

/// The released autocrafting upgrade asks for one unit of the typed missing
/// resource: one item or a whole bucket, independent of placement upgrades.
fn ensure_one(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    net: &Network,
    filter: Filter<'_>,
) -> ResultIndicator {
    use crate::request::EnsureResult;

    let required = match filter {
        Filter::Item(_) => 1,
        Filter::Fluid(_) => fluid_storage::BUCKET,
    };
    let resource = filter.owned();
    let Some(stored) = (crate::Digital { api, world, net }).stored() else {
        return ResultIndicator::Missing;
    };
    // An unavailable storage endpoint is not a reason to make more stock.
    if stored.get(&resource) >= required {
        return ResultIndicator::Missing;
    }
    match crate::request::ensure_resource(api, world, site, net, &resource, required) {
        EnsureResult::Unavailable => ResultIndicator::Missing,
        EnsureResult::Active => ResultIndicator::Crafting,
        EnsureResult::MissingResources => ResultIndicator::CraftingMissing,
    }
}

fn placement_target(world: World<'_>, site: Pos, face: u8) -> Option<(Pos, u32)> {
    let target = network::neighbor(site, face)?;
    let mut loaded = [UNLOADED_STATE];
    (world.read(&[target], &mut loaded) && loaded[0] != UNLOADED_STATE)
        .then_some((target, loaded[0]))
}

fn work_seed(site: Pos, now: u64) -> u64 {
    now ^ (site.x as u64).rotate_left(17) ^ (site.z as u64).rotate_left(39) ^ site.y as u64
}

pub fn work(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    face: u8,
    net: &Network,
    state: Constructor,
    now: u64,
) {
    let unplanned_items = transfer::has_unplanned_external(world, net);
    let quota = state.quota();
    let mixed_drop = state.drop_items && drop_output::supported(net, (site, face), quota);
    if unplanned_items
        && state.fluid_filters.iter().all(Option::is_none)
        && ((state.drop_items && !mixed_drop)
            || state.filters.iter().flatten().all(|item| item.id == ROCKET))
    {
        return;
    }
    let Some(destination @ (target, _)) = placement_target(world, site, face) else {
        return;
    };
    let drop_items = state.drop_items;
    let autocraft = state.upgrades.iter().any(|u| u.id == AUTOCRAFTING_UPGRADE);
    let seed = work_seed(site, now);
    let mut motion = DispenseMotion::new(site, target, seed ^ 0x4b60_04e2_f00d_2259);
    run_schedule(world, site, state, seed, |filter| {
        let result = match filter {
            Filter::Fluid(fluid) => place_fluid(api, world, net, destination, fluid),
            Filter::Item(filter) if unplanned_items && mixed_drop => {
                drop_output::dispense(api, world, net, (site, face), &mut motion, filter, quota)
            }
            Filter::Item(filter) if unplanned_items && (drop_items || filter.id == ROCKET) => {
                DropResult::Skipped
            }
            Filter::Item(filter) => {
                if drop_items {
                    dispense(api, world, net, &mut motion, filter, quota)
                } else if filter.id == ROCKET {
                    launch_firework(api, world, net, (site, face), filter)
                } else {
                    place(api, world, net, target, face, filter)
                }
            }
        };
        let indicator = match result {
            DropResult::Success | DropResult::Skipped => ResultIndicator::None,
            DropResult::Missing if autocraft => ensure_one(api, world, site, net, filter),
            DropResult::Missing => ResultIndicator::Missing,
        };
        (result, indicator)
    });
}

/// The physical target and its actual work tick stay at the Receiver. Only
/// owned digital banks on the live route can fund this native fluid placement.
pub fn work_linked(
    api: Runtime,
    local: World<'_>,
    site: Pos,
    face: u8,
    state: Constructor,
    now: u64,
) {
    if state.fluid_filters.iter().all(Option::is_none) {
        return;
    }
    let Ok(placement) = fluid_world::require_linked_machine_source_placement() else {
        return;
    };
    let Some((target, expected_state)) = placement_target(local, site, face) else {
        return;
    };
    let cohort = fluid_world::require_linked_machine_source_cohort().is_ok();
    bridge::with_receiver_fluid_machine(
        api,
        local,
        site,
        network::Role::Constructor,
        cohort,
        |remote, net, link| {
            let targets = storage_policy::targets(api, remote, net, false)?;
            if targets.iter().any(storage_policy::Target::is_interface)
                || transfer::external_connections(remote, net, false)
                    .iter()
                    .any(|(_, policy)| policy.can_extract)
            {
                // Do not skip a higher-priority source we cannot quote in this tick.
                return None;
            }
            let dual = if cohort && link.receiver_has_storage(api, local)? {
                Some(Banks::owned(api, local, remote, net, link, false)?)
            } else {
                None
            };
            let sources = BucketTargets::digital(targets);
            let local_route = bridge::route_witnesses(local, [site, link.receiver_guard()])?;
            let local_guards = bridge::route_participants(&local_route);
            let remote_route = bridge::route_witnesses(remote, link.source_guards())?;
            run_schedule(local, site, state, work_seed(site, now), |filter| {
                let Filter::Fluid(fluid) = filter else {
                    return (DropResult::Skipped, ResultIndicator::None);
                };
                let Some(cue) = placement_cue(fluid) else {
                    return (DropResult::Skipped, ResultIndicator::None);
                };
                let target_edit = || LinkedNativeFluidCell {
                    position: target,
                    face: face ^ 1,
                    expected_state,
                    fluid: &fluid.id,
                    amount: fluid_storage::BUCKET as u32,
                    insert: true,
                };
                let paid = dual.as_ref().map_or(MachinePayment::FarOnly, |banks| {
                    banks.pay_machine(link, site, fluid, target_edit(), ACTOR)
                });
                let result = match paid {
                    MachinePayment::Paid => emit_fluid_placement(api, local, target, cue),
                    MachinePayment::Refused => DropResult::Missing,
                    MachinePayment::FarOnly => {
                        place_funded_fluid(
                            api,
                            local,
                            (remote, &sources),
                            target,
                            fluid,
                            cue,
                            |banks| {
                                placement.compare(
                                    local,
                                    target_edit(),
                                    &local_guards,
                                    remote,
                                    &bridge::with_route(banks, &remote_route),
                                )
                            },
                        )
                    }
                };
                let indicator = if result == DropResult::Missing {
                    ResultIndicator::Missing
                } else {
                    ResultIndicator::None
                };
                (result, indicator)
            });
            Some(())
        },
    );
}

fn run_schedule(
    world: World<'_>,
    site: Pos,
    mut state: Constructor,
    seed: u64,
    mut run: impl FnMut(Filter<'_>) -> (DropResult, ResultIndicator),
) {
    let index = state.index;
    let Some(snapshot) = world.entity_snapshot(site) else {
        return;
    };
    let mut attempted = Vec::new();
    state.execute(seed, |index, filter| {
        let (result, indicator) = run(filter);
        attempted.push((index, indicator));
        result == DropResult::Success
    });
    with_history(world, site, snapshot.incarnation, &state, |history| {
        for (index, indicator) in attempted {
            if let Some((_, result)) = history.tasks.get_mut(index) {
                *result = indicator;
            }
        }
    });
    if index != state.index {
        settings::update::<Constructor>(world, site, |current| {
            if current.scheduling != Scheduling::RoundRobin || current.index != index {
                return false;
            }
            current.index = state.index;
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_fluid_cues_keep_vanilla_and_reject_typed_sources() {
        let water = Fluid {
            id: "minecraft:water".into(),
            components: Compound::new(),
        };
        let lava = Fluid {
            id: "minecraft:lava".into(),
            components: Compound::new(),
        };
        let typed = Fluid {
            id: "alexscaves:acid".into(),
            components: Compound::from([("variant".into(), Value::Int(1))]),
        };
        assert_eq!(placement_cue(&water), Some("minecraft:item.bucket.empty"));
        assert_eq!(placement_cue(&lava), Some("minecraft:item.bucket.empty_lava"));
        assert!(placement_cue(&typed).is_none());
        assert!(registered_machine_cue(&typed).is_none());
    }

    #[test]
    fn constructor_keeps_old_bucket_items_and_compacts_new_typed_filters() {
        let old = fastnbt::to_bytes(&Compound::from([(
            KEY.into(),
            Value::Compound(Compound::from([
                ("signal".into(), Value::Byte(0)),
                ("fuzzy".into(), Value::Byte(0)),
                ("drop".into(), Value::Byte(0)),
                ("schedule".into(), Value::Byte(1)),
                ("index".into(), Value::Int(0)),
                (
                    "filters".into(),
                    Value::List(vec![Value::Compound(Compound::from([
                        ("id".into(), Value::String("minecraft:water_bucket".into())),
                        ("count".into(), Value::Int(1)),
                    ]))]),
                ),
                ("upgrades".into(), Value::List(Vec::new())),
            ])),
        )]))
        .unwrap();
        let mut config = Constructor::decode(&fastnbt::from_bytes(&old).unwrap()).unwrap();
        assert!(matches!(
            config.resources().next(),
            Some(Some(Filter::Item(item))) if item.id == "minecraft:water_bucket"
        ));

        // A water icon is not itself a fluid key. Convert only the new sample
        // explicitly selected by the player, leaving other saved item filters.
        let water_bucket = Stack::of("minecraft:water_bucket").unwrap();
        assert!(transfer::set_resource_filter(
            &mut config.filters,
            &mut config.fluid_filters,
            true,
            3,
            Some(&water_bucket),
        ));
        let mut saved = Compound::new();
        config.encode(&mut saved).unwrap();
        let mut config = Constructor::decode(&saved).unwrap();
        assert!(config.execute(0, |index, resource| {
            index == 0 && matches!(resource, Filter::Item(_))
        }));
        assert_eq!(config.index, 1);
        assert!(config.execute(0, |index, resource| {
            index == 1 && matches!(resource, Filter::Fluid(fluid) if fluid.id == "minecraft:water")
        }));
        assert_eq!(config.index, 0);

        let mut history = WorkHistory::default();
        history.reconcile(17, &config);
        history.tasks[0].1 = ResultIndicator::Crafting;
        history.tasks[1].1 = ResultIndicator::Missing;
        assert_eq!(history.indicators(&config)[0], ResultIndicator::Crafting);
        assert_eq!(history.indicators(&config)[3], ResultIndicator::Missing);
        assert!(transfer::set_resource_filter(
            &mut config.filters,
            &mut config.fluid_filters,
            true,
            0,
            Some(&water_bucket),
        ));
        history.reconcile(17, &config);
        assert_eq!(history.indicators(&config)[0], ResultIndicator::None);
        assert_eq!(history.indicators(&config)[3], ResultIndicator::Missing);
    }
}
