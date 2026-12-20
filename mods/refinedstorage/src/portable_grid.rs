//! A Portable Grid owns one disk and its charge, wherever it is used.

mod wheel;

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
    containers::CatalogueView,
    content::{self, ContentEvent, EntitySnapshot, NativeBlockDrop, NativeBlockLootResult, World},
    entities::Entity,
    interaction::{
        self, BlockItemPlaced, BlockUseResult, UseBlock, UseItem, UseOnBlock, UseResult,
    },
    inventory_menu::{Action, Control, GhostClick, GhostClickKind},
    multi_entity_cas::{self, Participant, PlayerMenuEdit},
    player_transactions::{self, BlockEntityEdit, SlotEdit, StackEdit},
    services::stationary_energy::{RECEIVE, StoreQuote, settlement},
};

use crate::{
    RUNTIME, Request, Runtime, Stack,
    autocrafting::now_millis,
    disk::{self, Disk},
    energy,
    fluid_storage::{self, ContainerSource, FluidClick},
    grid_preferences,
    grid_search::{
        self,
        catalogue::{self, Layout, Page, Target},
    },
    player_storage, release_catalog,
    settings::Compound,
    storage_policy::Redstone,
    wireless_energy::portable_energy,
    within_reach,
};

pub(crate) const NORMAL: &str = "refinedstorage:portable_grid";
const CREATIVE: &str = "refinedstorage:creative_portable_grid";
const CONTENTS: &str = "minecraft:block_entity_data";
const DISK: u64 = 8500;
const DEPOSIT: u64 = 8501;
const REDSTONE: u64 = 8502;
const CONTENT: u64 = 8520;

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
        let energy = stored_energy(root, portable_energy().capacity)?;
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

    fn spend(&mut self, creative: bool, cost: i64) {
        if !creative {
            self.energy = self.energy.saturating_sub(cost).max(0);
        }
    }

    fn disk_changed(&mut self, disk: &Disk) -> Option<()> {
        self.disk = Some(disk::replace_cartridge_contents(self.disk.as_ref()?, disk)?);
        Some(())
    }
}

fn stored_energy(root: &Compound, capacity: i64) -> Option<i64> {
    match root.get("stored") {
        None => Some(0),
        Some(Value::Long(stored)) if *stored >= 0 => Some((*stored).min(capacity)),
        _ => None,
    }
}

fn item_data<'a>(item: &'a Compound, id: &str) -> Option<Option<&'a Compound>> {
    match item.get("components") {
        None => Some(None),
        Some(Value::Compound(components)) => match components.get(CONTENTS) {
            None => Some(None),
            Some(Value::Compound(data)) if matches!(data.get("id"), Some(Value::String(known)) if known == id) => {
                Some(Some(data))
            }
            _ => None,
        },
        _ => None,
    }
}

fn item_root(stack: &Stack) -> Option<Compound> {
    if !is_item(&stack.id) || stack.count != 1 {
        return None;
    }
    Some(
        item_data(&stack.key, &stack.id)?
            .cloned()
            .unwrap_or_default(),
    )
}

pub(crate) fn item_energy(item: &Compound, capacity: i64) -> Option<i64> {
    if !matches!(item.get("id"), Some(Value::String(id)) if id == NORMAL)
        || item.get("count") != Some(&Value::Int(1))
    {
        return None;
    }
    item_data(item, NORMAL)?.map_or(Some(0), |data| stored_energy(data, capacity))
}

pub(crate) fn set_item_energy(item: &mut Compound, stored: i64) -> Option<()> {
    let Value::Compound(components) = item
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(data) = components.entry(CONTENTS.into()).or_insert_with(|| {
        Value::Compound(Compound::from([(
            "id".into(),
            Value::String(NORMAL.into()),
        )]))
    }) else {
        return None;
    };
    // Energy-only adapters never reserialize the contained disk or rewrite
    // unrelated portable flags. The existing item payload owns its contents.
    data.insert("stored".into(), Value::Long(stored));
    Some(())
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

fn block_replacement(api: Runtime, snapshot: &EntitySnapshot, state: &State) -> Option<Vec<u8>> {
    let mut root = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    state.write(&mut root)?;
    if state.disk.is_some() {
        item_with_state(&Stack::of(block_id(api, snapshot.state)?)?, state)?;
    }
    fastnbt::to_bytes(&root).ok()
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

    fn same_block(&self, api: Runtime, world: World<'_>) -> Option<Self> {
        let Self::Block { site, snapshot } = self else {
            return None;
        };
        let current = world.entity_snapshot(*site)?;
        let wanted = block_id(api, snapshot.state)?;
        (current.incarnation == snapshot.incarnation
            && block_id(api, current.state) == Some(wanted))
        .then_some(Self::Block {
            site: *site,
            snapshot: current,
        })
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
                let current = self.same_block(api, world)?;
                matches!(&current, Self::Block { snapshot: fresh, .. } if fresh.nbt == snapshot.nbt)
                    .then_some(current)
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
                let bytes = block_replacement(api, snapshot, state)?;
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
    Fluid(fluid_storage::Record),
}

#[derive(Clone)]
pub(crate) struct Grid {
    carrier: Carrier,
    pub deposit: bool,
    entries: Vec<Entry>,
}

fn show(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    carrier: Carrier,
    deposit: bool,
    page: usize,
    query: &str,
) -> Option<()> {
    let grid = Grid {
        carrier,
        deposit,
        entries: Vec::new(),
    };
    catalogue::open(api, world, player, Target::Portable(grid), page, query)
}

impl Grid {
    pub(crate) fn placed_at(&self, site: Pos) -> bool {
        matches!(self.carrier, Carrier::Block { site: open, .. } if open == site)
    }

    pub(crate) fn is_placed(&self) -> bool {
        matches!(self.carrier, Carrier::Block { .. })
    }

    // Keeping a view attached to the same device is not permission to spend
    // against a newer disk image. Actions still use Carrier::live.
    fn placed_view(&self, api: Runtime, world: World<'_>) -> Option<Carrier> {
        let Carrier::Block { snapshot, .. } = &self.carrier else {
            return None;
        };
        let current = self.carrier.same_block(api, world)?;
        let Carrier::Block {
            snapshot: fresh, ..
        } = &current
        else {
            return None;
        };
        if fresh.nbt != snapshot.nbt {
            let tier = |carrier: &Carrier| -> Option<Option<disk::Tier>> {
                Some(
                    carrier
                        .state()?
                        .disk
                        .and_then(|disk| disk::Tier::from_item(&disk.id)),
                )
            };
            // Item/Fluid and empty/installed views have different control masks.
            if tier(&self.carrier)? != tier(&current)? {
                return None;
            }
        }
        Some(current)
    }

    pub(crate) fn live_projection(&self, api: Runtime, world: World<'_>) -> Option<Self> {
        let Carrier::Block { snapshot, .. } = &self.carrier else {
            return None;
        };
        let carrier = self.placed_view(api, world)?;
        let Carrier::Block {
            snapshot: fresh, ..
        } = &carrier
        else {
            return None;
        };
        (fresh.nbt != snapshot.nbt || fresh.state != snapshot.state).then(|| Self {
            carrier,
            deposit: self.deposit,
            entries: Vec::new(),
        })
    }

    pub(crate) fn container_fluid(&self) -> bool {
        !self.deposit
            && (self.is_placed() || moddedmc_api::multi_entity_cas::require_menu_player().is_ok())
            && self
                .carrier
                .state()
                .and_then(|state| disk::Tier::from_item(&state.disk?.id))
                .is_some_and(disk::Tier::fluid)
    }

    pub(crate) fn item_catalogue(&self, api: Runtime) -> bool {
        !self.deposit
            && if self.is_placed() {
                api.registered_wheel && multi_entity_cas::require_catalogue_menu().is_ok()
            } else {
                multi_entity_cas::require_menu_player().is_ok()
            }
            && self
                .carrier
                .state()
                .and_then(|state| disk::Tier::from_item(&state.disk?.id))
                .is_some_and(|tier| !tier.fluid())
    }

    pub(crate) fn item_click(&self, api: Runtime, ctx: &GhostClick<'_>) {
        let _ = ctx
            .player
            .with_entity_context(|_, entity| self.settle_item_click(api, ctx, entity));
    }

    fn settle_item_click(
        &self,
        api: Runtime,
        ctx: &GhostClick<'_>,
        entity: Entity<'_>,
    ) -> Option<()> {
        let action = Action {
            player: ctx.player,
            world: ctx.world,
            inventory: ctx.inventory,
            tag: 0,
            quick_move: ctx.kind == GhostClickKind::QuickMove,
        };
        let carrier = self.carrier.live(api, ctx.world, entity, &ctx.player)?;
        let mut state = carrier.state()?;
        let creative = carrier.creative(api);
        let device = carrier.slot();
        let mut disk = disk::load_cartridge(state.disk.as_ref()?)?;
        if disk.tier.fluid() || !state.active(creative, carrier.signal(ctx.world)) {
            return None;
        }
        let saved = player_transactions::require_archive_transfers()
            .ok()?
            .snapshot(entity)?;
        let cursor = ctx.cursor.unwrap_or_default();
        if cursor != saved.cursor {
            return None;
        }
        let mut cursor_after = cursor.to_vec();
        let mut carried_edits = Vec::new();
        let source = ctx.player_slot;
        let row = ctx.slot.filter(|&row| row < catalogue::CAPACITY);
        let wheel = wheel::Mode::from_button(ctx.button);
        // A placed Grid's ordinary result accepts a matching partial cursor. Preserve
        // that control when the same rows are enrolled for physical scrolling.
        let insertion = wheel.map_or(
            source.is_some() || (device.is_some() && !cursor.is_empty()),
            wheel::Mode::inserts,
        );
        let touched = if let Some(mode) = wheel {
            let moved = self.plan_wheel(mode, ctx, &saved, &mut disk, device, api)?;
            cursor_after = moved.cursor;
            carried_edits = moved.slots;
            moved.resource
        } else if insertion {
            let before = if let Some(source) = source {
                if !action.quick_move || source >= 36 || Some(source as u32) == device {
                    return None;
                }
                let before = saved.slots.get(source)?.as_slice();
                (ctx.stack? == before).then_some(before)?
            } else {
                // Release Grid.canInsert checks the mouse button and carried
                // item, not Shift. Shift only routes an empty-cursor extraction.
                if row.is_none()
                    || !matches!(ctx.kind, GhostClickKind::Pickup | GhostClickKind::QuickMove)
                    || !matches!(ctx.button, 0 | 1)
                {
                    return None;
                }
                cursor
            };
            let incoming = Stack::parse(before)?;
            if is_item(&incoming.id) {
                return None;
            }
            let wanted = if source.is_none() && ctx.button == 1 {
                1
            } else {
                incoming.count
            };
            let moved = disk.insert(&incoming, wanted);
            if moved == 0 {
                return None;
            }
            let remaining = if moved == incoming.count {
                Vec::new()
            } else {
                incoming.with_count(incoming.count - moved)?
            };
            if let Some(source) = source {
                carried_edits.push(player_storage::Edit {
                    slot: source as u32,
                    before: before.to_vec(),
                    after: remaining,
                });
            } else {
                cursor_after = remaining;
            }
            incoming
        } else {
            let Entry::Stored(sample, shown) = self.entries.get(row?)? else {
                return None;
            };
            let limit = api.stacks.info(&sample.raw)?.max_count;
            let display = Stack::parse(ctx.stack?)?;
            let count = (*shown).min(u64::from(limit)) as u32;
            if !display.same_item(sample) || display.count != count || count == 0 {
                return None;
            }
            let wanted = match ctx.button {
                0 => count,
                1 => (count / 2).max(1),
                _ => return None,
            };
            let (result, moved) = if action.quick_move {
                if !cursor.is_empty() {
                    return None;
                }
                let inventory = saved
                    .slots
                    .get(..36)?
                    .iter()
                    .map(|before| (!before.is_empty()).then(|| before.clone()))
                    .collect::<Vec<_>>();
                let offered = Stack::parse(&sample.with_count(wanted)?)?;
                let (edits, moved) = player_storage::plan_up_to(&inventory, &offered, limit)?;
                carried_edits = edits;
                (offered, moved)
            } else {
                if ctx.kind != GhostClickKind::Pickup {
                    return None;
                }
                let before = if cursor.is_empty() {
                    0
                } else {
                    let current = Stack::parse(cursor)?;
                    current.same_item(sample).then_some(current.count)?
                };
                let moved = wanted.min(limit.checked_sub(before)?);
                if moved == 0 {
                    return None;
                }
                cursor_after = sample.with_count(before + moved)?;
                (sample.clone(), moved)
            };
            if disk.withdraw(&result, moved) != moved {
                return None;
            }
            result
        };
        disk.track(&touched, ctx.player.name(), now_millis());
        state.disk_changed(&disk)?;
        let costs = portable_energy();
        state.spend(
            creative,
            if insertion {
                costs.insert
            } else {
                costs.extract
            },
        );
        let changes = ItemGesture {
            cursor: StackEdit {
                expected: cursor,
                replacement: &cursor_after,
            },
            carried: &carried_edits,
            saved: &saved,
        };
        let next = changes.commit(api, &action, entity, &carrier, &state)?;
        catalogue::redraw_portable(
            api,
            &action,
            Self {
                carrier: next,
                deposit: false,
                entries: Vec::new(),
            },
        )
    }

    pub(crate) fn shift_container(&self, api: Runtime, ctx: &GhostClick<'_>) {
        let Some(source) = ContainerSource::shift(ctx) else {
            return;
        };
        let action = Action {
            player: ctx.player,
            world: ctx.world,
            inventory: ctx.inventory,
            tag: 0,
            quick_move: true,
        };
        let _ = ctx.player.with_entity_context(|_, entity| {
            self.container_click(api, &action, entity, source, None, FluidClick::Entire)
        });
    }

    fn container_click(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        entity: Entity<'_>,
        source: ContainerSource<'_>,
        record: Option<&fluid_storage::Record>,
        gesture: FluidClick,
    ) -> Option<()> {
        let world = ctx.world;
        let carrier = self.carrier.live(api, world, entity, &ctx.player)?;
        let mut state = carrier.state()?;
        let creative = carrier.creative(api);
        if !state.active(creative, carrier.signal(world)) {
            return None;
        }
        let movement = source.movement(record, gesture)?;
        let (amount, replacement, mut disk) = movement.prepare(|amount| {
            let mut disk = disk::load_cartridge(state.disk.as_ref()?)?;
            if gesture.deposit_only() && !record.is_some_and(|shown| disk.fluids.contains(shown)) {
                return None;
            }
            let moved = fluid_storage::change_disk(
                &mut disk,
                &movement.resource,
                u64::from(amount),
                movement.into_grid,
            );
            (moved > 0).then_some((u32::try_from(moved).ok()?, disk))
        })?;
        fluid_storage::track(
            &mut disk,
            &movement.resource,
            ctx.player.name(),
            now_millis(),
        );
        state.disk_changed(&disk)?;
        let costs = portable_energy();
        state.spend(
            creative,
            if movement.into_grid {
                costs.insert
            } else {
                costs.extract
            },
        );
        let mut next = self.clone();
        next.carrier = match carrier {
            Carrier::Block { site, snapshot } => {
                let bytes = block_replacement(api, &snapshot, &state)?;
                fluid_storage::settle_container_menu(
                    api,
                    ctx,
                    entity,
                    source,
                    &replacement,
                    &[Participant {
                        position: site,
                        expected: &snapshot,
                        replacement: &bytes,
                    }],
                    None,
                )?;
                let current = world.entity_snapshot(site)?;
                refresh(api, world, site, &current, &state);
                Carrier::Block {
                    site,
                    snapshot: world.entity_snapshot(site)?,
                }
            }
            Carrier::Item { slot, stack } => {
                let bytes = item_with_state(&stack, &state)?;
                let updated = Stack::parse(&bytes)?;
                fluid_storage::settle_held_container_menu(
                    api,
                    ctx,
                    entity,
                    source,
                    &replacement,
                    SlotEdit {
                        slot,
                        expected: &stack.raw,
                        replacement: &bytes,
                    },
                )?;
                Carrier::Item {
                    slot,
                    stack: updated,
                }
            }
        };
        ctx.player.action_bar(&if movement.into_grid {
            format!("Stored {amount} mB in fluid storage")
        } else {
            format!("Extracted {amount} mB from fluid storage")
        });
        catalogue::redraw_portable(api, ctx, next)
    }

    pub fn valid(
        &self,
        api: Runtime,
        world: World<'_>,
        player: &Player<'_>,
        opening: bool,
    ) -> bool {
        if let Carrier::Block { site, .. } = &self.carrier {
            return world.dimension_id().is_some_and(|dimension| {
                within_reach(player, dimension, *site) && self.placed_view(api, world).is_some()
            });
        }
        (opening && self.carrier.slot().is_some())
            || player
                .with_entity_context(|_, entity| {
                    self.carrier.live(api, world, entity, player).is_some()
                })
                .unwrap_or(false)
    }

    pub fn draw(
        &mut self,
        api: Runtime,
        world: World<'_>,
        player: &Player<'_>,
        page: &mut Page,
    ) -> Option<Layout> {
        let carrier = &self.carrier;
        let state = carrier.state()?;
        let creative = carrier.creative(api);
        let preferences = grid_preferences::get(world, player);
        let entries = if self.deposit {
            player.with_entity_context(|_, entity| {
                (0..36)
                    .filter(|slot| Some(*slot) != carrier.slot())
                    .filter_map(|slot| {
                        let stack = Stack::parse(&entity.player_inventory_stack(slot)?)?;
                        Some(Entry::Inventory(slot, stack))
                    })
                    .collect()
            })?
        } else if state.active(creative, carrier.signal(world)) && preferences.view.accepts(false) {
            let mut disk = disk::load_cartridge(state.disk.as_ref()?)?;
            if disk.tier.fluid() {
                fluid_storage::prepare_records(
                    api,
                    &mut disk.fluids,
                    preferences,
                    &disk.fluid_tracked,
                    &page.query,
                    &[],
                );
                disk.fluids.into_iter().map(Entry::Fluid).collect()
            } else {
                let mut items = disk
                    .items
                    .into_iter()
                    .map(|record| Request {
                        sample: record.sample,
                        total: record.count,
                        last_modified: 0,
                        registry_id: None,
                    })
                    .collect();
                grid_search::filter_items(api, &mut items, &page.query);
                grid_search::sort_items(api, &mut items, preferences, &disk.tracked);
                items
                    .into_iter()
                    .map(|record| Entry::Stored(record.sample, record.total))
                    .collect()
            }
        } else {
            Vec::new()
        };
        let (shown, mut layout) = page.select(entries, CONTENT);
        self.entries = shown;
        for (i, entry) in self.entries.iter().enumerate() {
            layout.slots[i] = match entry {
                Entry::Inventory(_, item) => Some(item.raw.clone()),
                Entry::Stored(item, count) => {
                    let max = api.stacks.info(&item.raw).map_or(64, |info| info.max_count);
                    item.with_count((*count).min(u64::from(max)) as u32)
                }
                Entry::Fluid(record) => record.icon(),
            };
        }
        if let Some(disk) = &state.disk {
            layout.slots[49] = Some(disk.raw.clone());
            layout.controls.push(Control {
                slot: 49,
                tag: DISK,
            });
        }
        layout.button(
            47,
            DEPOSIT,
            "minecraft:hopper",
            if self.deposit {
                "Back to Grid"
            } else {
                "Deposit or Install Disk"
            },
        );
        if !self.deposit {
            grid_preferences::buttons(
                preferences,
                &mut layout.slots,
                &mut layout.controls,
                [46, 48, 50],
            );
        }
        if carrier.slot().is_none() {
            layout.button(51, REDSTONE, state.redstone.icon(), state.redstone.name());
        }
        layout.title = if creative {
            "Creative Portable Grid".to_owned()
        } else {
            let label = format!(
                "Portable Grid - {} / {} FE",
                state.energy,
                portable_energy().capacity
            );
            if self.deposit {
                label
            } else {
                // The hopper is our own read-only mode button, never a player's
                // item. Publish the changing label on that same screen without
                // opening again (which would move the paid cursor).
                let mut button: Compound =
                    fastnbt::from_bytes(layout.slots[47].as_deref()?).ok()?;
                let Value::Compound(components) = button.get_mut("components")? else {
                    return None;
                };
                components.insert(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([(
                        "moddedmc:screen_state".into(),
                        Value::Compound(Compound::from([(
                            "search_title".into(),
                            Value::String(label.clone()),
                        )])),
                    )])),
                );
                layout.slots[47] = Some(fastnbt::to_bytes(&button).ok()?);
                format!("moddedmc:screen/moddedmc:search_status_47|{label}")
            }
        };
        Some(layout)
    }

    pub fn action(&self, api: Runtime, ctx: &Action<'_>, page: &Page) {
        let _ = ctx.player.with_entity_context(|_, entity| {
            self.handle(api, ctx, entity, page, FluidClick::Entire)
        });
    }

    pub(crate) fn fluid_catalogue_action(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        page: &Page,
        slot: usize,
        mode: FluidClick,
    ) {
        let action = Action {
            tag: CONTENT + slot as u64,
            ..*ctx
        };
        let _ = ctx
            .player
            .with_entity_context(|_, entity| self.handle(api, &action, entity, page, mode));
    }

    fn handle(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        entity: Entity<'_>,
        shown: &Page,
        gesture: FluidClick,
    ) -> Option<()> {
        let world = ctx.world;
        let cursor = if !self.deposit && ctx.tag >= CONTENT {
            api.cursor
                .get(&ctx.player, api.matrix_kind, ctx.inventory)?
        } else {
            Vec::new()
        };
        if cursor.is_empty() && gesture.deposit_only() {
            return None;
        }
        if self.container_fluid() && !cursor.is_empty() {
            if !ctx.quick_move
                && let Some(index) = ctx.tag.checked_sub(CONTENT).map(|index| index as usize)
                && index < catalogue::CAPACITY
            {
                let record = match self.entries.get(index) {
                    Some(Entry::Fluid(record)) => Some(record),
                    _ => None,
                };
                return self.container_click(
                    api,
                    ctx,
                    entity,
                    ContainerSource {
                        cursor: &cursor,
                        physical: None,
                        bucket_payment: None,
                    },
                    record,
                    gesture,
                );
            }
            return None;
        }
        if catalogue::typed_fluids(ctx.inventory)
            && let Some(index) = ctx.tag.checked_sub(CONTENT).map(|n| n as usize)
            && let Some(Entry::Fluid(record)) = self.entries.get(index)
        {
            // The only installed disk stores fluid, not spare item buckets.
            let bucket = fluid_storage::CarriedBucket::find(entity)?;
            return self.container_click(
                api,
                ctx,
                entity,
                bucket.for_gesture(ctx.quick_move),
                Some(record),
                gesture,
            );
        }
        let carrier = self.carrier.live(api, world, entity, &ctx.player)?;
        let mut state = carrier.state()?;
        let mut deposit = self.deposit;
        let mut page = shown.index;
        let next = match ctx.tag {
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
            tag => match self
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
                            if fluid_storage::change_disk(&mut disk, &resource, 1000, true) != 1000
                            {
                                return None;
                            }
                            fluid_storage::track(
                                &mut disk,
                                &resource,
                                ctx.player.name(),
                                now_millis(),
                            );
                            state.disk_changed(&disk)?;
                            state.spend(carrier.creative(api), portable_energy().insert);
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
                            return show(
                                api,
                                world,
                                &ctx.player,
                                next,
                                deposit,
                                page,
                                &shown.query,
                            );
                        }
                        amount = disk.insert(stack, stack.count);
                        if amount == 0 {
                            return None;
                        }
                        disk.track(stack, ctx.player.name(), now_millis());
                        state.disk_changed(&disk)?;
                        state.spend(carrier.creative(api), portable_energy().insert);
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
                    if !ctx.quick_move
                        && let Carrier::Block { site, snapshot } = &carrier
                    {
                        let carrier = withdraw_to_cursor(
                            api,
                            ctx,
                            (*site, snapshot),
                            state,
                            (item, *count),
                            &cursor,
                        )?;
                        // Reopening the menu returns the just-paid cursor to
                        // inventory. Refill the current view without replacing it.
                        return catalogue::redraw_portable(
                            api,
                            ctx,
                            Grid {
                                carrier,
                                deposit: false,
                                entries: Vec::new(),
                            },
                        );
                    }
                    // Held item and Shift still use the existing inventory path.
                    if !cursor.is_empty() {
                        return None;
                    }
                    let limit = api.stacks.info(&item.raw)?.max_count;
                    let amount = (*count).min(u64::from(limit)) as u32;
                    let item = item.with_count(amount).as_deref().and_then(Stack::parse)?;
                    deliver(api, world, entity, &carrier, &state, &item, true)?
                }
                Entry::Fluid(record) => {
                    if (gesture == fluid_storage::FluidClick::Right
                        && u64::from(gesture.available(record.amount)) < fluid_storage::BUCKET)
                        || ctx.quick_move
                        || !cursor.is_empty()
                    {
                        return None;
                    }
                    withdraw_bucket(api, world, entity, &carrier, state, &record.resource)?
                }
            },
        };
        show(api, world, &ctx.player, next, deposit, page, &shown.query)
    }
}

/// Physical player slots, cursor and carrier all settle against their opened preimages.
struct ItemGesture<'a> {
    saved: &'a player_transactions::InventorySnapshot,
    cursor: StackEdit<'a>,
    carried: &'a [player_storage::Edit],
}

impl ItemGesture<'_> {
    fn commit(
        self,
        api: Runtime,
        ctx: &Action<'_>,
        entity: Entity<'_>,
        carrier: &Carrier,
        state: &State,
    ) -> Option<Carrier> {
        let mut slots = self
            .carried
            .iter()
            .map(|edit| SlotEdit {
                slot: edit.slot,
                expected: &edit.before,
                replacement: &edit.after,
            })
            .collect::<Vec<_>>();
        let selected = u32::from(self.saved.selected);
        if !slots.iter().any(|e| e.slot == selected) && carrier.slot() != Some(selected) {
            let current = self.saved.slots.get(usize::from(self.saved.selected))?;
            slots.push(SlotEdit {
                slot: selected,
                expected: current,
                replacement: current,
            });
        }
        let menu = (api.matrix_kind, ctx.inventory);
        match carrier {
            Carrier::Item { slot, stack } => {
                let replacement = item_with_state(stack, state)?;
                let next = Stack::parse(&replacement)?;
                slots.push(SlotEdit {
                    slot: *slot,
                    expected: &stack.raw,
                    replacement: &replacement,
                });
                multi_entity_cas::require_menu_player()
                    .ok()?
                    .compare(
                        ctx.world,
                        entity,
                        PlayerMenuEdit {
                            menu,
                            selected: self.saved.selected,
                            cursor: self.cursor,
                            slots: &slots,
                        },
                    )
                    .then_some(Carrier::Item {
                        slot: *slot,
                        stack: next,
                    })
            }
            Carrier::Block { site, snapshot } => {
                let bytes = block_replacement(api, snapshot, state)?;
                let cell = Participant {
                    position: *site,
                    expected: snapshot,
                    replacement: &bytes,
                };
                multi_entity_cas::require_catalogue_menu()
                    .ok()?
                    .compare(
                        ctx.world,
                        entity,
                        multi_entity_cas::MenuEdit {
                            menu,
                            selected: self.saved.selected,
                            cursor: self.cursor,
                            slots: &slots,
                            cells: &[cell],
                            archive: None,
                            drops: &[],
                        },
                    )
                    .then_some(())?;
                let current = ctx.world.entity_snapshot(*site)?;
                refresh(api, ctx.world, *site, &current, state);
                Some(Carrier::Block {
                    site: *site,
                    snapshot: ctx.world.entity_snapshot(*site)?,
                })
            }
        }
    }
}

/// Only an exact, matching cursor can accept the placed Grid's ordinary
/// payout. The held Grid stays on its existing physical-slot transaction.
fn withdraw_to_cursor(
    api: Runtime,
    ctx: &Action<'_>,
    (site, before): (Pos, &EntitySnapshot),
    mut state: State,
    (sample, shown): (&Stack, u64),
    cursor: &[u8],
) -> Option<Carrier> {
    let max = api.stacks.info(&sample.raw)?.max_count;
    let space = if cursor.is_empty() {
        max
    } else {
        let held = Stack::parse(cursor)?;
        if !held.same_item(sample) {
            return None;
        }
        max.saturating_sub(held.count)
    };
    let amount = shown.min(u64::from(space)) as u32;
    if amount == 0 {
        return None;
    }
    let result = sample.with_count(amount)?;
    let mut disk = disk::load_cartridge(state.disk.as_ref()?)?;
    if disk.withdraw(sample, amount) != amount {
        return None;
    }
    disk.track(sample, ctx.player.name(), now_millis());
    state.disk_changed(&disk)?;
    state.spend(
        block_id(api, before.state) == Some(CREATIVE),
        portable_energy().extract,
    );
    let bytes = block_replacement(api, before, &state)?;
    let committed = api.result_transfer.withdraw_result(
        ctx.world,
        CatalogueView {
            player: &ctx.player,
            menu: (api.matrix_kind, ctx.inventory),
            cursor,
        },
        Participant {
            position: site,
            expected: before,
            replacement: &bytes,
        },
        &result,
        false,
        &[],
    );
    committed.then_some(())?;
    let snapshot = ctx.world.entity_snapshot(site)?;
    refresh(api, ctx.world, site, &snapshot, &state);
    Some(Carrier::Block {
        site,
        snapshot: ctx.world.entity_snapshot(site)?,
    })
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
        disk.track(item, entity.as_player()?.name(), now_millis());
        state.disk_changed(&disk)?;
        state.spend(carrier.creative(api), portable_energy().extract);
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
    fluid_storage::track(
        &mut disk,
        resource,
        entity.as_player()?.name(),
        now_millis(),
    );
    state.disk_changed(&disk)?;
    state.spend(carrier.creative(api), portable_energy().extract);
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
        state.spend(false, portable_energy().open);
        carrier.save(api, world, entity, &state, Vec::new())?
    } else {
        carrier
    };
    show(api, world, &player, carrier, false, 0, "")
}

pub(crate) fn use_block(api: Runtime, ctx: &UseBlock<'_>) -> Option<BlockUseResult> {
    block_id(api, ctx.state)?;
    let entity = ctx.player?;
    if ctx.with_item && ctx.sneaking {
        return None;
    }
    let player = entity.as_player()?;
    if catalogue::placed_portable_open(api, ctx.world, &player, ctx.position) {
        return Some(BlockUseResult::Success);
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
        state.spend(false, portable_energy().open);
        let replacement = item_with_state(&stack, &state)?;
        stack = Stack::parse(&replacement)?;
        // The host owns the staged hand during item use and writes it back after the callback.
        hand.write(&replacement).then_some(())?;
    }
    show(
        api,
        world,
        &player,
        Carrier::Item { slot, stack },
        false,
        0,
        "",
    )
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
        available: portable_energy().capacity - state.energy,
    })
}

pub(crate) fn charged(
    world: World<'_>,
    site: Pos,
    face: u8,
    requested: i64,
    simulate: bool,
    decision: Option<settlement::Decision<'_>>,
) -> i64 {
    let transfer = || {
        let api = RUNTIME.get().copied()?;
        let saved = world.entity_snapshot(site)?;
        if face >= 6 || requested <= 0 || block_id(api, saved.state) != Some(NORMAL) {
            return None;
        }
        let mut root = fastnbt::from_bytes(&saved.nbt).ok()?;
        let mut state = State::read(&root)?;
        let accepted = requested.min(portable_energy().capacity - state.energy);
        if accepted == 0 || simulate {
            return Some(accepted);
        }
        state.energy += accepted;
        state.write(&mut root)?;
        let bytes = fastnbt::to_bytes(&root).ok()?;
        match decision {
            Some(decision) => accepted == requested && decision.commit_port(&saved, &bytes),
            None => world.compare_entity(site, &saved, &bytes),
        }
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
