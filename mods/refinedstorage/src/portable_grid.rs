//! A Portable Grid owns one disk and its charge, wherever it is used.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::{self, ContentEvent, EntitySnapshot, NativeBlockDrop, NativeBlockLootResult, World},
    entities::Entity,
    interaction::{
        self, BlockItemPlaced, BlockUseResult, UseBlock, UseItem, UseOnBlock, UseResult,
    },
    inventory_menu::{Access, Action, ActionSlots, Control},
    player_transactions::{BlockEntityEdit, SlotEdit},
    services::stationary_energy::{RECEIVE, StoreQuote},
};

use crate::{
    MENU_SLOTS, NEXT_SESSION, OPERATIONS, RUNTIME, Runtime, SESSION_TTL, Stack, decorated,
    disk::{self, Disk},
    energy, fluid_storage, player_storage, release_catalog,
    settings::Compound,
    storage_policy::Redstone,
    within_reach,
};

pub(crate) const NORMAL: &str = "refinedstorage:portable_grid";
const CREATIVE: &str = "refinedstorage:creative_portable_grid";
const CAPACITY: i64 = 1000;
const ENERGY_COST: i64 = 5;
const CONTENTS: &str = "minecraft:block_entity_data";
const DISK: u64 = 8500;
const DEPOSIT: u64 = 8501;
const REDSTONE: u64 = 8502;
const PREVIOUS: u64 = 8503;
const NEXT: u64 = 8504;
const CONTENT: u64 = 8520;
const DISPLAY_SLOTS: usize = 45;

pub(crate) fn is_item(id: &str) -> bool {
    matches!(id, NORMAL | CREATIVE)
}

fn block_id(api: Runtime, state: u32) -> Option<&'static str> {
    release_catalog::portable_id(api.content, state)
}

#[derive(Clone)]
struct State {
    disk: Option<Stack>,
    energy: i64,
    redstone: Redstone,
}

impl State {
    fn read(root: &Compound) -> Option<Self> {
        let disk = match root.get("inv") {
            None => None,
            Some(Value::Compound(raw)) => {
                let stack = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
                disk::load_cartridge(&stack)?;
                Some(stack)
            }
            _ => return None,
        };
        let energy = match root.get("stored") {
            None => 0,
            Some(Value::Long(stored)) if *stored >= 0 => (*stored).min(CAPACITY),
            _ => return None,
        };
        let redstone = match root.get("rm") {
            None => Redstone::Ignore,
            Some(Value::Int(mode)) => Redstone::from_id(i8::try_from(*mode).ok()?)?,
            _ => return None,
        };
        Some(Self {
            disk,
            energy,
            redstone,
        })
    }

    fn write(&self, root: &mut Compound) -> Option<()> {
        if let Some(stack) = &self.disk {
            root.insert(
                "inv".into(),
                Value::Compound(fastnbt::from_bytes(&stack.raw).ok()?),
            );
        } else {
            root.remove("inv");
        }
        root.insert("stored".into(), Value::Long(self.energy));
        root.insert("rm".into(), Value::Int(self.redstone.id().into()));
        Some(())
    }

    fn active(&self, creative: bool, signal: Option<bool>) -> bool {
        self.disk.is_some()
            && (creative || !energy::required() || self.energy > 0)
            && signal.is_none_or(|signal| self.redstone.active(signal))
    }

    fn spend(&mut self, creative: bool) {
        if !creative {
            self.energy = self.energy.saturating_sub(ENERGY_COST).max(0);
        }
    }

    fn disk_changed(&mut self, disk: &Disk) -> Option<()> {
        self.disk = Some(disk::replace_cartridge_contents(self.disk.as_ref()?, disk)?);
        Some(())
    }
}

fn item_root(stack: &Stack) -> Option<Compound> {
    if !is_item(&stack.id) || stack.count != 1 {
        return None;
    }
    match stack.key.get("components") {
        None => Some(Compound::new()),
        Some(Value::Compound(components)) => match components.get(CONTENTS) {
            None => Some(Compound::new()),
            Some(Value::Compound(data))
                if data.get("id") == Some(&Value::String(stack.id.clone())) =>
            {
                Some(data.clone())
            }
            _ => None,
        },
        _ => None,
    }
}

fn item_with_state(stack: &Stack, state: &State) -> Option<Vec<u8>> {
    let mut root = item_root(stack)?;
    root.insert("id".into(), Value::String(stack.id.clone()));
    state.write(&mut root)?;
    let mut item = stack.key.clone();
    item.insert("count".into(), Value::Int(1));
    let Value::Compound(components) = item
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    components.insert(CONTENTS.into(), Value::Compound(root));
    let bytes = fastnbt::to_bytes(&item).ok()?;
    (bytes.len() <= moddedmc_api::stacks::MAX_STACK_BYTES).then_some(bytes)
}

#[derive(Clone)]
enum Carrier {
    Block { site: Pos, snapshot: EntitySnapshot },
    Item { slot: u32, stack: Stack },
}

impl Carrier {
    fn state(&self) -> Option<State> {
        let root = match self {
            Self::Block { snapshot, .. } => fastnbt::from_bytes(&snapshot.nbt).ok()?,
            Self::Item { stack, .. } => item_root(stack)?,
        };
        State::read(&root)
    }

    fn creative(&self, api: Runtime) -> bool {
        match self {
            Self::Block { snapshot, .. } => block_id(api, snapshot.state) == Some(CREATIVE),
            Self::Item { stack, .. } => stack.id == CREATIVE,
        }
    }

    fn signal(&self, world: World<'_>) -> Option<bool> {
        match self {
            Self::Block { site, .. } => Some(world.has_neighbor_signal(*site)),
            _ => None,
        }
    }

    fn slot(&self) -> Option<u32> {
        match self {
            Self::Item { slot, .. } => Some(*slot),
            _ => None,
        }
    }

    fn live(
        &self,
        api: Runtime,
        world: World<'_>,
        entity: Entity<'_>,
        player: &Player<'_>,
    ) -> Option<Self> {
        match self {
            Self::Block { site, snapshot }
                if within_reach(player, world.dimension_id()?, *site) =>
            {
                let current = world.entity_snapshot(*site)?;
                (current.incarnation == snapshot.incarnation
                    && current.nbt == snapshot.nbt
                    && block_id(api, current.state) == block_id(api, snapshot.state)
                    && block_id(api, current.state).is_some())
                .then_some(Self::Block {
                    site: *site,
                    snapshot: current,
                })
            }
            Self::Item { slot, stack } => {
                let current = Stack::parse(&entity.player_inventory_stack(*slot)?)?;
                (current.same_item(stack) && current.count == stack.count).then_some(Self::Item {
                    slot: *slot,
                    stack: current,
                })
            }
            _ => None,
        }
    }

    fn save(
        &self,
        api: Runtime,
        world: World<'_>,
        entity: Entity<'_>,
        state: &State,
        edits: Vec<SlotEdit<'_>>,
    ) -> Option<Self> {
        match self {
            Self::Block { site, snapshot } => {
                let mut root = fastnbt::from_bytes(&snapshot.nbt).ok()?;
                state.write(&mut root)?;
                if state.disk.is_some() {
                    item_with_state(&Stack::of(block_id(api, snapshot.state)?)?, state)?;
                }
                let bytes = fastnbt::to_bytes(&root).ok()?;
                let applied = if edits.is_empty() {
                    world.compare_entity(*site, snapshot, &bytes)
                } else {
                    api.player_transactions.compare(
                        world,
                        entity,
                        &edits,
                        Some(BlockEntityEdit {
                            position: *site,
                            expected: snapshot,
                            replacement: &bytes,
                        }),
                    )
                };
                applied.then_some(())?;
                let current = world.entity_snapshot(*site)?;
                refresh(api, world, *site, &current, state);
                Some(Self::Block {
                    site: *site,
                    snapshot: world.entity_snapshot(*site)?,
                })
            }
            Self::Item { slot, stack } => {
                let bytes = item_with_state(stack, state)?;
                if edits.iter().any(|edit| edit.slot == *slot) {
                    return None;
                }
                let mut edits = edits
                    .iter()
                    .map(|edit| SlotEdit {
                        slot: edit.slot,
                        expected: edit.expected,
                        replacement: edit.replacement,
                    })
                    .collect::<Vec<_>>();
                edits.push(SlotEdit {
                    slot: *slot,
                    expected: &stack.raw,
                    replacement: &bytes,
                });
                api.player_transactions
                    .compare(world, entity, &edits, None)
                    .then_some(Self::Item {
                        slot: *slot,
                        stack: Stack::parse(&bytes)?,
                    })
            }
        }
    }
}

#[derive(Clone)]
enum Entry {
    Inventory(u32, Stack),
    Stored(Stack, u64),
    Fluid(fluid_storage::Resource, u64),
}

#[derive(Clone)]
struct View {
    owner: String,
    dimension: String,
    created: u64,
    carrier: Carrier,
    deposit: bool,
    page: usize,
    entries: Vec<Entry>,
}

static VIEWS: LazyLock<Mutex<HashMap<u64, View>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn show(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    carrier: Carrier,
    deposit: bool,
    page: usize,
) -> Option<()> {
    let state = carrier.state()?;
    let creative = carrier.creative(api);
    let active = state.active(creative, carrier.signal(world));
    let contents = state.disk.as_ref().and_then(disk::load_cartridge);
    let mut entries: Vec<_> = if deposit {
        player.with_entity_context(|_, entity| {
            (0..36)
                .filter(|slot| Some(*slot) != carrier.slot())
                .filter_map(|slot| {
                    let stack = Stack::parse(&entity.player_inventory_stack(slot)?)?;
                    Some(Entry::Inventory(slot, stack))
                })
                .collect()
        })?
    } else if let Some(disk) = contents.filter(|_| active) {
        let prefs = crate::grid_preferences::get(world, player);
        let mut items = disk.items;
        let mut fluids = disk.fluids;
        fluids.sort_by(|a, b| {
            let order = match prefs.sort {
                crate::stack::Sort::Quantity => a.amount.cmp(&b.amount),
                _ => a.resource.id.cmp(&b.resource.id),
            };
            if prefs.direction == crate::stack::Direction::Descending {
                order.reverse()
            } else {
                order
            }
        });
        items.sort_by(|a, b| {
            let order = match prefs.sort {
                crate::stack::Sort::Quantity => a.count.cmp(&b.count),
                crate::stack::Sort::Name => a.sample.sort_name().cmp(&b.sample.sort_name()),
                _ => a.sample.id.cmp(&b.sample.id),
            };
            if prefs.direction == crate::stack::Direction::Descending {
                order.reverse()
            } else {
                order
            }
        });
        items
            .into_iter()
            .map(|record| Entry::Stored(record.sample, record.count))
            .chain(
                fluids
                    .into_iter()
                    .map(|record| Entry::Fluid(record.resource, record.amount)),
            )
            .collect()
    } else {
        Vec::new()
    };
    let page_count = entries.len().div_ceil(DISPLAY_SLOTS).max(1);
    let page = page.min(page_count - 1);
    let shown = entries
        .drain(page * DISPLAY_SLOTS..(page.saturating_add(1) * DISPLAY_SLOTS).min(entries.len()))
        .collect::<Vec<_>>();
    let mut slots = vec![None; MENU_SLOTS];
    let mut controls = Vec::new();
    for (i, entry) in shown.iter().enumerate() {
        slots[i] = match entry {
            Entry::Inventory(_, item) => Some(item.raw.clone()),
            Entry::Stored(item, count) => {
                let max = api.stacks.info(&item.raw).map_or(64, |info| info.max_count);
                item.with_count((*count).min(u64::from(max)) as u32)
            }
            Entry::Fluid(resource, amount) => Stack::of(
                fluid_storage::bucket_item(resource)
                    .as_deref()
                    .unwrap_or("minecraft:bucket"),
            )
            .and_then(|icon| {
                decorated(
                    &icon,
                    Some(&format!("{} ({} mB)", resource.id, amount)),
                    &[],
                    false,
                )
            }),
        };
        controls.push(Control {
            slot: i as u8,
            tag: CONTENT + i as u64,
        });
    }
    if let Some(disk) = &state.disk {
        slots[49] = Some(disk.raw.clone());
        controls.push(Control {
            slot: 49,
            tag: DISK,
        });
    }
    let mut control = |slot: u8, tag, icon, title: &str| {
        slots[usize::from(slot)] =
            Stack::of(icon).and_then(|stack| decorated(&stack, Some(title), &[], false));
        controls.push(Control { slot, tag });
    };
    control(
        47,
        DEPOSIT,
        "minecraft:hopper",
        if deposit {
            "Back to Grid"
        } else {
            "Deposit or Install Disk"
        },
    );
    if carrier.signal(world).is_some() {
        control(51, REDSTONE, state.redstone.icon(), state.redstone.name());
    }
    if page > 0 {
        control(45, PREVIOUS, "minecraft:arrow", "Previous Page");
    }
    if page + 1 < page_count {
        control(53, NEXT, "minecraft:arrow", "Next Page");
    }

    let title = if creative {
        "Creative Portable Grid".to_owned()
    } else {
        format!("Portable Grid - {} / {CAPACITY} FE", state.energy)
    };
    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let now = moddedmc_api::tick_count();
    let mut views = VIEWS.lock().ok()?;
    views.retain(|_, view| {
        view.owner != player.name() && now.saturating_sub(view.created) <= SESSION_TTL
    });
    views.insert(
        id,
        View {
            owner: player.name().into(),
            dimension: world.dimension_id()?.into(),
            created: now,
            carrier,
            deposit,
            page,
            entries: shown,
        },
    );
    drop(views);
    let opened = api.menus.open(
        player,
        api.kind,
        id,
        &title,
        ActionSlots {
            world,
            access: &[Access {
                take: false,
                insert: false,
            }; MENU_SLOTS],
            controls: &controls,
        },
        || Some(slots),
    );
    if !opened {
        VIEWS.lock().ok()?.remove(&id);
    }
    opened.then_some(())
}

pub(crate) fn action(api: Runtime, ctx: &Action<'_>) -> bool {
    let view = VIEWS
        .lock()
        .ok()
        .and_then(|views| views.get(&ctx.inventory).cloned());
    let Some(view) = view else {
        return false;
    };
    if view.owner != ctx.player.name()
        || ctx.world.dimension_id() != Some(view.dimension.as_str())
        || moddedmc_api::tick_count().saturating_sub(view.created) > SESSION_TTL
    {
        return true;
    }
    let Ok(_guard) = OPERATIONS.lock() else {
        return true;
    };
    let _ = ctx
        .player
        .with_entity_context(|_, entity| handle(api, ctx, entity, view));
    true
}

fn handle(api: Runtime, ctx: &Action<'_>, entity: Entity<'_>, view: View) -> Option<()> {
    let world = ctx.world;
    let carrier = view.carrier.live(api, world, entity, &ctx.player)?;
    let mut state = carrier.state()?;
    let mut deposit = view.deposit;
    let mut page = view.page;
    let next = match ctx.tag {
        PREVIOUS => {
            page = page.saturating_sub(1);
            carrier
        }
        NEXT => {
            page = page.saturating_add(1);
            carrier
        }
        DEPOSIT => {
            page = 0;
            deposit = !deposit;
            carrier
        }
        REDSTONE if carrier.signal(world).is_some() => {
            state.redstone = state.redstone.next();
            carrier.save(api, world, entity, &state, Vec::new())?
        }
        DISK => {
            let disk = state.disk.take()?;
            deliver(api, world, entity, &carrier, &state, &disk, false)?
        }
        tag => match view
            .entries
            .get(usize::try_from(tag.checked_sub(CONTENT)?).ok()?)?
        {
            Entry::Inventory(slot, stack) => {
                let mut amount = stack.count;
                let current = Stack::parse(&entity.player_inventory_stack(*slot)?)?;
                if !stack.same_item(&current) || stack.count != current.count {
                    return None;
                }
                if state.disk.is_none() && disk::load_cartridge(stack).is_some() {
                    state.disk = Some(stack.clone());
                } else {
                    if !state.active(carrier.creative(api), carrier.signal(world))
                        || is_item(&stack.id)
                    {
                        return None;
                    }
                    let mut disk = disk::load_cartridge(state.disk.as_ref()?)?;
                    if disk.tier.fluid() {
                        let resource = fluid_storage::from_bucket(stack)?;
                        if fluid_storage::change_disk(&mut disk, &resource, 1000, true) != 1000 {
                            return None;
                        }
                        state.disk_changed(&disk)?;
                        state.spend(carrier.creative(api));
                        let empty = Stack::of("minecraft:bucket")?;
                        let next = carrier.save(
                            api,
                            world,
                            entity,
                            &state,
                            vec![SlotEdit {
                                slot: *slot,
                                expected: &current.raw,
                                replacement: &empty.raw,
                            }],
                        )?;
                        return show(api, world, &ctx.player, next, deposit, page);
                    }
                    amount = disk.insert(stack, stack.count);
                    if amount == 0 {
                        return None;
                    }
                    state.disk_changed(&disk)?;
                    state.spend(carrier.creative(api));
                }
                let replacement = if amount == stack.count {
                    Vec::new()
                } else {
                    stack.with_count(stack.count - amount)?
                };
                carrier.save(
                    api,
                    world,
                    entity,
                    &state,
                    vec![SlotEdit {
                        slot: *slot,
                        expected: &current.raw,
                        replacement: &replacement,
                    }],
                )?
            }
            Entry::Stored(item, count) => {
                if !state.active(carrier.creative(api), carrier.signal(world)) {
                    return None;
                }
                let limit = api.stacks.info(&item.raw)?.max_count;
                let amount = (*count).min(u64::from(limit)) as u32;
                let item = item.with_count(amount).as_deref().and_then(Stack::parse)?;
                deliver(api, world, entity, &carrier, &state, &item, true)?
            }
            Entry::Fluid(resource, _) => {
                withdraw_bucket(api, world, entity, &carrier, state, resource)?
            }
        },
    };
    show(api, world, &ctx.player, next, deposit, page)
}

fn deliver(
    api: Runtime,
    world: World<'_>,
    entity: Entity<'_>,
    carrier: &Carrier,
    state: &State,
    item: &Stack,
    withdraw: bool,
) -> Option<Carrier> {
    let inventory: Vec<_> = (0..36)
        .map(|slot| entity.player_inventory_stack(slot))
        .collect();
    let (plan, amount) =
        player_storage::plan_up_to(&inventory, item, api.stacks.info(&item.raw)?.max_count)?;
    if !withdraw && amount != item.count {
        return None;
    }
    let mut state = State {
        disk: state.disk.clone(),
        ..*state
    };
    if withdraw {
        let mut disk = disk::load_cartridge(state.disk.as_ref()?)?;
        if disk.withdraw(item, amount) != amount {
            return None;
        }
        state.disk_changed(&disk)?;
        state.spend(carrier.creative(api));
    }
    let edits = plan
        .iter()
        .map(|edit| SlotEdit {
            slot: edit.slot,
            expected: &edit.before,
            replacement: &edit.after,
        })
        .collect();
    carrier.save(api, world, entity, &state, edits)
}

fn withdraw_bucket(
    api: Runtime,
    world: World<'_>,
    entity: Entity<'_>,
    carrier: &Carrier,
    mut state: State,
    resource: &fluid_storage::Resource,
) -> Option<Carrier> {
    if !state.active(carrier.creative(api), carrier.signal(world)) {
        return None;
    }
    let bucket = Stack::of(fluid_storage::bucket_item(resource)?.as_ref())?;
    let sample = Stack::of("minecraft:bucket")?;
    let mut disk = disk::load_cartridge(state.disk.as_ref()?)?;
    if fluid_storage::change_disk(&mut disk, resource, 1000, false) != 1000 {
        return None;
    }
    let inventory: Vec<_> = (0..36)
        .map(|slot| entity.player_inventory_stack(slot))
        .collect();
    let (slot, empty) = inventory
        .iter()
        .enumerate()
        .filter_map(|(slot, bytes)| {
            let stack = Stack::parse(bytes.as_deref()?)?;
            stack.same_item(&sample).then_some((slot as u32, stack))
        })
        .min_by_key(|(_, stack)| stack.count)?;
    state.disk_changed(&disk)?;
    state.spend(carrier.creative(api));
    if empty.count == 1 {
        return carrier.save(
            api,
            world,
            entity,
            &state,
            vec![SlotEdit {
                slot,
                expected: &empty.raw,
                replacement: &bucket.raw,
            }],
        );
    }
    let remaining = empty.with_count(empty.count - 1)?;
    let (output, _) = player_storage::plan_up_to(&inventory, &bucket, 1)?;
    let mut edits: Vec<_> = output
        .iter()
        .map(|edit| SlotEdit {
            slot: edit.slot,
            expected: &edit.before,
            replacement: &edit.after,
        })
        .collect();
    edits.push(SlotEdit {
        slot,
        expected: &empty.raw,
        replacement: &remaining,
    });
    carrier.save(api, world, entity, &state, edits)
}

fn open(api: Runtime, world: World<'_>, entity: Entity<'_>, carrier: Carrier) -> Option<()> {
    let player = entity.as_player()?;
    let mut state = carrier.state()?;
    let carrier = if !carrier.creative(api) && state.energy > 0 {
        state.spend(false);
        carrier.save(api, world, entity, &state, Vec::new())?
    } else {
        carrier
    };
    show(api, world, &player, carrier, false, 0)
}

pub(crate) fn use_block(api: Runtime, ctx: &UseBlock<'_>) -> Option<BlockUseResult> {
    block_id(api, ctx.state)?;
    let entity = ctx.player?;
    if ctx.with_item && ctx.sneaking {
        return None;
    }
    let snapshot = ctx.world.entity_snapshot(ctx.position)?;
    open(
        api,
        ctx.world,
        entity,
        Carrier::Block {
            site: ctx.position,
            snapshot,
        },
    )?;
    Some(BlockUseResult::Success)
}

fn open_item(
    world: World<'_>,
    actor: Option<Entity<'_>>,
    hand: &mut interaction::Stack<'_>,
) -> Option<()> {
    let api = RUNTIME.get().copied()?;
    let entity = actor?;
    let expected = Stack::parse(&hand.read()?)?;
    let mut matching = [
        entity.player_selected_slot().filter(|slot| *slot < 9),
        Some(40),
    ]
    .into_iter()
    .flatten()
    .filter_map(|slot| {
        let stack = Stack::parse(&entity.player_inventory_stack(slot)?)?;
        (stack.same_item(&expected) && stack.count == 1).then_some((slot, stack))
    });
    let (slot, mut stack) = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    let player = entity.as_player()?;
    let mut state = State::read(&item_root(&stack)?)?;
    if stack.id != CREATIVE && state.energy > 0 {
        state.spend(false);
        let replacement = item_with_state(&stack, &state)?;
        stack = Stack::parse(&replacement)?;
        // The host owns the staged hand during item use and writes it back after the callback.
        hand.write(&replacement).then_some(())?;
    }
    show(api, world, &player, Carrier::Item { slot, stack }, false, 0)
}

pub(crate) fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    if !is_item(ctx.item) {
        return UseResult::Pass;
    }
    if open_item(ctx.world, ctx.player, &mut ctx.stack).is_some() {
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

pub(crate) fn use_on(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if !is_item(ctx.item) || ctx.sneaking {
        return UseResult::Pass;
    }
    if open_item(ctx.world, ctx.player, &mut ctx.stack).is_some() {
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

fn refresh(api: Runtime, world: World<'_>, site: Pos, saved: &EntitySnapshot, state: &State) {
    let creative = block_id(api, saved.state) == Some(CREATIVE);
    let active = state.active(creative, Some(world.has_neighbor_signal(site)));
    if let Some(next) = release_catalog::active_state(api.content, saved.state, active)
        && next != saved.state
    {
        world.compare_state(site, saved.state, next);
    }
}

pub(crate) fn charge_access(world: World<'_>, site: Pos, face: u8) -> u8 {
    if face >= 6 {
        return 0;
    }
    let found = RUNTIME
        .get()
        .copied()
        .zip(world.entity_snapshot(site))
        .is_some_and(|(api, snapshot)| block_id(api, snapshot.state) == Some(NORMAL));
    if found { RECEIVE } else { 0 }
}

pub(crate) fn charge_quote(
    world: World<'_>,
    site: Pos,
    face: u8,
    receive: bool,
) -> Option<StoreQuote> {
    (receive && charge_access(world, site, face) != 0).then_some(())?;
    let state = State::read(&fastnbt::from_bytes(&world.entity_snapshot(site)?.nbt).ok()?)?;
    Some(StoreQuote {
        pos: site,
        slot: 0,
        available: CAPACITY - state.energy,
    })
}

pub(crate) fn charged(
    world: World<'_>,
    site: Pos,
    face: u8,
    requested: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    let transfer = || {
        let api = RUNTIME.get().copied()?;
        let saved = world.entity_snapshot(site)?;
        if face >= 6 || !receive || requested <= 0 || block_id(api, saved.state) != Some(NORMAL) {
            return None;
        }
        let mut root = fastnbt::from_bytes(&saved.nbt).ok()?;
        let mut state = State::read(&root)?;
        let accepted = requested.min(CAPACITY - state.energy);
        if accepted == 0 || simulate {
            return Some(accepted);
        }
        state.energy += accepted;
        state.write(&mut root)?;
        world
            .compare_entity(site, &saved, &fastnbt::to_bytes(&root).ok()?)
            .then_some(())?;
        refresh(api, world, site, &saved, &state);
        Some(accepted)
    };
    transfer().unwrap_or(0)
}

pub(crate) fn drop_item(
    api: Runtime,
    context: &NativeBlockDrop<'_>,
) -> Option<NativeBlockLootResult> {
    let id = block_id(api, context.state)?;
    let item = Stack::parse(context.stack)?;
    if item.id != id {
        return None;
    }
    let state = State::read(&fastnbt::from_bytes(context.block_entity?).ok()?)?;
    Some(NativeBlockLootResult::Replace(item_with_state(
        &item, &state,
    )?))
}

pub(crate) fn placed(api: Runtime, context: &BlockItemPlaced<'_>) -> Option<()> {
    let id = block_id(api, context.state)?;
    let item = Stack::parse(context.original)?;
    if item.id != id {
        return None;
    }
    let state = State::read(&item_root(&item)?)?;
    let saved = context.world.entity_snapshot(context.position)?;
    let mut root = fastnbt::from_bytes(&saved.nbt).ok()?;
    state.write(&mut root)?;
    context
        .world
        .compare_entity(context.position, &saved, &fastnbt::to_bytes(&root).ok()?)
        .then_some(())?;
    refresh(api, context.world, context.position, &saved, &state);
    Some(())
}

type Sites = HashMap<usize, HashSet<Pos>>;
static SITES: LazyLock<Mutex<Sites>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_SITES: AtomicBool = AtomicBool::new(false);

pub(crate) fn tick(api: Runtime, world: World<'_>, now: u64, events: &[ContentEvent]) {
    if events.is_empty() && (!now.is_multiple_of(20) || !HAS_SITES.load(Ordering::Acquire)) {
        return;
    }
    let sites = {
        let Ok(mut all) = SITES.lock() else {
            return;
        };
        if !events.is_empty() {
            let sites = all.entry(world.id()).or_default();
            for event in events {
                if event.reason != content::UNLOADED && block_id(api, event.state).is_some() {
                    sites.insert(event.position);
                } else {
                    sites.remove(&event.position);
                }
            }
            HAS_SITES.store(
                all.values().any(|positions| !positions.is_empty()),
                Ordering::Release,
            );
        }
        if !now.is_multiple_of(20) {
            return;
        }
        let Some(sites) = all.get(&world.id()) else {
            return;
        };
        if sites.is_empty() {
            return;
        }
        sites.iter().copied().collect::<Vec<_>>()
    };
    for site in sites {
        if let Some(saved) = world.entity_snapshot(site)
            && block_id(api, saved.state).is_some()
            && let Some(state) = fastnbt::from_bytes(&saved.nbt)
                .ok()
                .and_then(|root| State::read(&root))
        {
            refresh(api, world, site, &saved, &state);
        }
    }
}
