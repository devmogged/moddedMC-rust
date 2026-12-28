use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::{LazyLock, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::ENTITY_ALIVE,
    content::{ContentEvent, World},
    entities::{self, EntitiesExtension},
    inventory_menu::{self, Access, Action, Control},
};

use crate::{
    API, MENU, STORAGE_ACCESS, automation,
    double_chests::Container,
    filter_menu,
    inventory::{Compound, Inventory, stack_limit},
    open_view,
    sort_order::SortBy,
};

pub(crate) const MAX_MENU_SLOTS: usize = 54;
// Two 180-slot cells with ten upgrades require nine pages.
pub(crate) const PAIR_PAGE_OFFSET: u64 = 16;
// The virtual partition needs an independent immutable menu layout.
pub(crate) const COMPRESSION_OFFSET: u64 = PAIR_PAGE_OFFSET * 2;
pub(crate) const ID_STRIDE: u64 = COMPRESSION_OFFSET * 2;
pub(crate) const TANK_PAGE: u64 = ID_STRIDE - 1;
const ITEMS_PER_PAGE: usize = 45;
const NEXT_SLOT: usize = MAX_MENU_SLOTS - 1;
const SORT_TAG: u64 = 1 << 63;
const ORDER_TAG: u64 = 1 << 62;
const FILTER_TAG: u64 = 1 << 61;
// Beyond the compressed slot actions (1..=54), distinct from its Memory control.
const UPGRADE_FILTER_TAG: u64 = 63 << 58;

#[derive(Clone, Copy)]
enum ControlAction {
    NextPage,
    Sort,
    ChangeOrder,
    EditFilters,
    EditUpgradeFilters,
}

#[derive(Clone, Copy)]
pub(crate) struct Page {
    pub(crate) index: u8,
    capacity: usize,
    upgrades: usize,
    sortable: bool,
}

fn extra_slots(upgrades: usize, sortable: bool) -> usize {
    2 * usize::from(sortable) + usize::from(upgrades != 0)
}

impl Page {
    pub(crate) fn new(capacity: usize, upgrades: usize, sortable: bool, index: u8) -> Option<Self> {
        let page = Self {
            index,
            capacity,
            upgrades,
            sortable,
        };
        (usize::from(index) < page.count()).then_some(page)
    }

    pub(crate) fn containing(
        capacity: usize,
        upgrades: usize,
        sortable: bool,
        slot: usize,
    ) -> Option<Self> {
        if slot >= capacity {
            return None;
        }
        let page = Self::new(capacity, upgrades, sortable, 0)?;
        Self::new(
            capacity,
            upgrades,
            sortable,
            if page.count() > 1 {
                u8::try_from(slot / page.items_per_page()).ok()?
            } else {
                0
            },
        )
    }

    fn items_per_page(self) -> usize {
        ITEMS_PER_PAGE
            .min(MAX_MENU_SLOTS - self.upgrades - extra_slots(self.upgrades, self.sortable) - 1)
    }

    pub(crate) fn upgrade_slots(self) -> usize {
        self.upgrades
    }

    fn count(self) -> usize {
        if self.capacity + self.upgrades + extra_slots(self.upgrades, self.sortable)
            > MAX_MENU_SLOTS
        {
            self.capacity.div_ceil(self.items_per_page())
        } else {
            1
        }
    }

    pub(crate) fn range(self) -> Range<usize> {
        if self.count() > 1 {
            let size = self.items_per_page();
            let start = usize::from(self.index) * size;
            start..(start + size).min(self.capacity)
        } else {
            0..self.capacity
        }
    }

    pub(crate) fn item_count(self) -> usize {
        self.range().len()
    }

    pub(crate) fn menu_slots(self) -> usize {
        if self.count() > 1 {
            MAX_MENU_SLOTS
        } else {
            (self.capacity + self.upgrades + extra_slots(self.upgrades, self.sortable)).div_ceil(9)
                * 9
        }
    }

    pub(crate) fn title(self, name: &str) -> String {
        if self.count() == 1 {
            name.to_owned()
        } else {
            format!("{name} ({}/{})", self.index + 1, self.count())
        }
    }

    pub(crate) fn access(self) -> Vec<Access> {
        let count = self.item_count();
        (0..self.menu_slots())
            .map(|slot| {
                if slot < count {
                    STORAGE_ACCESS
                } else {
                    Access {
                        take: false,
                        insert: false,
                    }
                }
            })
            .collect()
    }

    pub(crate) fn stacks(self, inventory: &Inventory) -> Option<Vec<Option<Vec<u8>>>> {
        let mut stacks = inventory.page_stacks(self.range())?;
        stacks.resize_with(self.menu_slots(), || None);
        if self.count() > 1 {
            stacks[NEXT_SLOT] = Some(control_stack("minecraft:arrow", "Next page")?);
        }
        if let Some(slot) = self.sort_slot() {
            let (item, label) = SortBy::load(inventory.entity_data()).control();
            stacks[slot] = Some(control_stack("minecraft:hopper", "Sort")?);
            stacks[slot - 1] = Some(control_stack(item, label)?);
        }
        if let Some(slot) = self.filter_slot() {
            stacks[slot] = Some(control_stack(
                "minecraft:redstone",
                "Upgrade Settings (shift-click for Slot Memory)",
            )?);
        }
        Some(stacks)
    }

    pub(crate) fn limits(self, base_limit: u32) -> Vec<u32> {
        let mut limits = vec![base_limit; self.menu_slots()];
        if self.count() > 1 {
            limits[NEXT_SLOT] = 0;
        }
        if let Some(slot) = self.sort_slot() {
            limits[slot - 1..=slot].fill(0);
        }
        if let Some(slot) = self.filter_slot() {
            limits[slot] = 0;
        }
        limits
    }

    fn sort_slot(self) -> Option<usize> {
        self.sortable
            .then(|| self.menu_slots() - 1 - usize::from(self.count() > 1))
    }

    pub(crate) fn filter_slot(self) -> Option<usize> {
        (self.upgrades != 0).then(|| {
            self.menu_slots() - 1 - usize::from(self.count() > 1) - 2 * usize::from(self.sortable)
        })
    }

    pub(crate) fn next_control(self, pos: Pos) -> Option<Control> {
        (self.count() > 1).then(|| Control {
            slot: NEXT_SLOT as u8,
            tag: pack_position(pos),
        })
    }

    pub(crate) fn compression_memory_control(self, pos: Pos) -> Option<Control> {
        Some(Control {
            slot: self.filter_slot()? as u8,
            tag: pack_position(pos) ^ FILTER_TAG,
        })
    }

    pub(crate) fn compression_filter_control(self, pos: Pos) -> Option<Control> {
        Some(Control {
            slot: self.sort_slot()? as u8,
            tag: pack_position(pos) ^ UPGRADE_FILTER_TAG,
        })
    }

    pub(crate) fn set_compression_controls(self, stacks: &mut [Option<Vec<u8>>]) -> Option<()> {
        if let Some(slot) = self.sort_slot() {
            stacks[slot - 1..=slot].fill(None);
            stacks[slot] = Some(control_stack("minecraft:book", "Upgrade Settings")?);
        }
        if let Some(slot) = self.filter_slot() {
            stacks[slot] = Some(control_stack("minecraft:redstone", "Slot Memory Settings")?);
        }
        Some(())
    }

    pub(crate) fn controls(self, pos: Pos) -> Vec<Control> {
        let tag = pack_position(pos);
        let mut controls = Vec::with_capacity(4);
        controls.extend(self.next_control(pos));
        if let Some(slot) = self.sort_slot() {
            controls.push(Control {
                slot: slot as u8,
                tag: tag ^ SORT_TAG,
            });
            controls.push(Control {
                slot: (slot - 1) as u8,
                tag: tag ^ ORDER_TAG,
            });
        }
        if let Some(slot) = self.filter_slot() {
            controls.push(Control {
                slot: slot as u8,
                tag: tag ^ FILTER_TAG,
            });
        }
        controls
    }
}

pub(crate) fn control_stack(id: &str, label: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:item_name".into(),
                Value::String(label.into()),
            )])),
        ),
    ]))
    .ok()
}

// Minecraft's packed BlockPos layout: signed 26-bit X and Z, signed 12-bit Y.
pub(crate) fn pack_position(p: Pos) -> u64 {
    const HORIZONTAL: u64 = (1 << 26) - 1;
    const VERTICAL: u64 = (1 << 12) - 1;
    ((p.x as u64 & HORIZONTAL) << 38) | ((p.z as u64 & HORIZONTAL) << 12) | (p.y as u64 & VERTICAL)
}

fn unpack_position(bits: u64) -> Pos {
    let bits = bits as i64;
    Pos {
        x: (bits >> 38) as i32,
        y: ((bits << 52) >> 52) as i32,
        z: ((bits << 26) >> 38) as i32,
    }
}

struct PendingAction {
    tag: u64,
    menu: u64,
    quick: bool,
    // V13 may deliver the actual offhand (40) through the same physical slot planner.
    hotbar: Option<(u8, Vec<u8>, Option<inventory_menu::HotbarDebitTicket>)>,
}

type WorldRequests = HashMap<usize, HashMap<String, PendingAction>>;
static REQUESTS: LazyLock<Mutex<WorldRequests>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_REQUESTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
type Refreshes = HashMap<usize, HashSet<Pos>>;
static REFRESHES: LazyLock<Mutex<Refreshes>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_REFRESHES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
type ModeChanges = HashMap<usize, HashMap<[u8; 16], crate::View>>;
static MODE_CHANGES: LazyLock<Mutex<ModeChanges>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_MODE_CHANGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn schedule_view_mode(world: World<'_>, player: [u8; 16], old: crate::View) {
    if let Ok(mut changes) = MODE_CHANGES.lock() {
        changes.entry(world.id()).or_default().insert(player, old);
        HAS_MODE_CHANGES.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Keep the actor's old view alive only until the controlled mode switch.
/// Stale edits still fail the exact View check in change_inventory.
pub(crate) fn switching_mode(
    world: World<'_>,
    player: &moddedmc_api::Player<'_>,
    old: crate::View,
) -> bool {
    if !HAS_MODE_CHANGES.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    let Some(uuid) = moddedmc_api::mobs::require().ok().and_then(|mobs| {
        player
            .with_entity_context(|_, entity| mobs.uuid(entity))
            .flatten()
    }) else {
        return false;
    };
    MODE_CHANGES.lock().ok().is_some_and(|changes| {
        changes.get(&world.id()).and_then(|views| views.get(&uuid)) == Some(&old)
    })
}

fn reopen_changed_modes(world: World<'_>) {
    if !HAS_MODE_CHANGES.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let pending = MODE_CHANGES.lock().ok().and_then(|mut changes| {
        let pending = changes.remove(&world.id());
        if changes.is_empty() {
            HAS_MODE_CHANGES.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        pending
    });
    let (Some(mut changes), Ok(entities), Ok(mobs), Ok(cursor), Some(&menu)) = (
        pending,
        entities::require(),
        moddedmc_api::mobs::require(),
        inventory_menu::require_cursor(),
        MENU.get(),
    ) else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |entity| {
            let Some((old, player)) = mobs
                .uuid(entity)
                .and_then(|uuid| changes.remove(&uuid))
                .zip(entity.as_player())
            else {
                return;
            };
            // A new screen must not collect an unrelated cursor or replace a
            // different menu the player opened after settlement. A player
            // holding a remainder can close and reopen normally instead.
            if cursor
                .get(&player, menu, old.menu_id())
                .is_none_or(|value| !value.is_empty())
            {
                return;
            }
            let Some(container) = Container::load(world, old.position) else {
                return;
            };
            let Some(page) = container.page(old.page) else {
                return;
            };
            let now = container.view(page);
            if now.switches_compression(old) && !container.lid_blocked(world) {
                open_view(world, &player, page, &container);
            }
        });
        if changes.is_empty() {
            break;
        }
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::Players)?;
    inventory_menu::require_cursor().map(|_| ())
}

pub(crate) fn action(action: Action<'_>) {
    // A physical Compression cursor control must settle in the actual click
    // callback, while the originating native handler is still current.
    // Its deterministic backing menu ID can be reused after closing and
    // reopening the same page. A queued click must never reinterpret a paid
    // nonempty offer as a later empty-cursor withdrawal.
    if !action.quick_move
        && action.hotbar().is_none()
        && action.offhand().is_none()
        && (COMPRESSION_OFFSET..TANK_PAGE).contains(&(action.inventory % ID_STRIDE))
        && !editor_action(action.inventory)
        && target(action.world, action.tag, action.inventory).is_none()
        && action.player.with_entity_context(|world, actor| {
            if world.id() != action.world.id() || actor.flags() & ENTITY_ALIVE == 0 {
                return false;
            }
            let Some((container, page, slot)) =
                compression_target(world, &action.player, action.inventory, action.tag)
            else {
                return false;
            };
            // Preserve the existing latest-action rule: this actual click
            // supersedes an older deferred navigation for the same player.
            // Never hold the request map while settling physical custody.
            if retire_request(world, action.player.name()).is_none() {
                return true;
            }
            let _ = crate::compression::exchange(
                world,
                &action.player,
                actor,
                &container,
                page,
                slot,
                crate::compression::Gesture::Cursor(action.cursor_debit_ticket()),
            );
            // Even a refused or stale native payment is a handled click:
            // there is no second attempt against a later screen.
            true
        }) == Some(true)
    {
        return;
    }
    // Screen navigation and the other existing editor handlers remain queued.
    if let Ok(mut requests) = REQUESTS.lock() {
        requests.entry(action.world.id()).or_default().insert(
            action.player.name().to_owned(),
            PendingAction {
                tag: action.tag,
                menu: action.inventory,
                quick: action.quick_move,
                hotbar: action.hotbar().or_else(|| action.offhand()).map(|press| {
                    (
                        press.slot,
                        press.stack.to_vec(),
                        action.hotbar_debit_ticket(),
                    )
                }),
            },
        );
        HAS_REQUESTS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(crate) fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    reopen_changed_modes(world);
    if HAS_REFRESHES.load(std::sync::atomic::Ordering::Relaxed) {
        let refreshes = REFRESHES.lock().ok().and_then(|mut queue| {
            let removed = queue.remove(&world.id());
            if queue.is_empty() {
                HAS_REFRESHES.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            removed
        });
        for pos in refreshes.into_iter().flatten() {
            refresh(world, pos);
        }
    }

    if !HAS_REQUESTS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Ok(mut requests) = REQUESTS.lock() else {
        return;
    };
    let removed = requests.remove(&world.id());
    if requests.is_empty() {
        HAS_REQUESTS.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    drop(requests);
    let Some(mut pending) = removed else {
        return;
    };
    let (Ok(entities), Ok(cursor), Some(&menu)) = (
        entities::require(),
        inventory_menu::require_cursor(),
        MENU.get(),
    ) else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |entity| {
            let Some(player) = entity.as_player() else {
                return;
            };
            let Some(PendingAction {
                tag,
                menu: current_id,
                quick,
                hotbar,
            }) = pending.remove(player.name())
            else {
                return;
            };
            if crate::infinity::is_view(current_id) {
                if entity.flags() & ENTITY_ALIVE != 0 {
                    let _ = crate::infinity::action(
                        world,
                        &player,
                        entity,
                        current_id,
                        tag,
                        quick,
                        hotbar
                            .as_ref()
                            .map(|(slot, stack, _)| (*slot, stack.as_slice())),
                    );
                }
                return;
            }
            if let Some((slot, stack, ticket)) = hotbar {
                if entity.flags() & ENTITY_ALIVE != 0 {
                    apply_compression_action(
                        world,
                        &player,
                        entity,
                        current_id,
                        tag,
                        crate::compression::Gesture::Hotbar {
                            press: inventory_menu::HotbarPress {
                                slot,
                                stack: &stack,
                            },
                            ticket,
                        },
                    );
                }
                return;
            }
            if crate::decoration::is_menu(current_id) {
                if entity.flags() & ENTITY_ALIVE != 0 {
                    let _ =
                        crate::decoration::action(world, &player, entity, tag, current_id, quick);
                }
                return;
            }
            if crate::workstation::is_editor(current_id) {
                if entity.flags() & ENTITY_ALIVE != 0 {
                    let _ =
                        crate::workstation::action(world, &player, entity, tag, current_id, quick);
                }
                return;
            }
            if crate::upgrade_menu::is_editor(current_id) {
                let _ = crate::upgrade_menu::action(world, &player, tag, current_id);
                return;
            }
            if crate::memory::is_editor(current_id) {
                if entity.flags() & ENTITY_ALIVE != 0 {
                    let _ = crate::memory::action(world, &player, entity, current_id, tag, quick);
                }
                return;
            }
            if crate::templates::is_editor(current_id) {
                let _ = crate::templates::action(world, &player, entity, current_id, tag, quick);
                return;
            }
            if filter_menu::is_editor(current_id) {
                let _ = filter_menu::action(world, &player, entity, tag, current_id);
                return;
            }
            if entity.flags() & ENTITY_ALIVE == 0 || cursor.get(&player, menu, current_id).is_none()
            {
                return;
            }
            if current_id % ID_STRIDE == TANK_PAGE {
                let gauge_pos = unpack_position(tag ^ crate::tanks::menu::GAUGE_TAG);
                if crate::tanks::menu::visible_view(world, gauge_pos)
                    .is_some_and(|v| v.menu_id() == current_id)
                {
                    if !quick {
                        let _ = crate::tanks::menu::exchange_cursor(
                            world, &player, entity, gauge_pos, current_id,
                        );
                    }
                    return;
                }
                let pos = unpack_position(tag);
                if crate::tanks::menu::visible_view(world, pos)
                    .is_some_and(|view| view.menu_id() == current_id)
                {
                    filter_menu::open_from_tank(world, &player, pos);
                }
                return;
            }
            let Some((container, page, action)) = target(world, tag, current_id) else {
                // Physical cursor controls settle only in their actual native
                // click callback. A missing target cannot be retried later.
                return;
            };
            match action {
                ControlAction::NextPage => {
                    let next = Page {
                        index: ((usize::from(page.index) + 1) % page.count()) as u8,
                        ..page
                    };
                    open_view(world, &player, next, &container);
                }
                ControlAction::Sort | ControlAction::ChangeOrder => {
                    let _ = apply_sort_action(world, &container, page, action);
                }
                ControlAction::EditUpgradeFilters => {
                    if cursor
                        .get(&player, menu, current_id)
                        .is_some_and(|stack| stack.is_empty())
                    {
                        filter_menu::open_from_storage(world, &player, &container, page);
                    }
                }
                ControlAction::EditFilters => {
                    if cursor
                        .get(&player, menu, current_id)
                        .is_none_or(|stack| !stack.is_empty())
                    {
                        return;
                    }
                    if quick || container.view(page).compression {
                        let _ = crate::memory::open(world, &player, container.view(page));
                    } else {
                        filter_menu::open_from_storage(world, &player, &container, page);
                    }
                }
            }
        });
        if pending.is_empty() {
            break;
        }
    }
}

fn retire_request(world: World<'_>, player: &str) -> Option<()> {
    let mut requests = REQUESTS.lock().ok()?;
    if let Some(pending) = requests.get_mut(&world.id()) {
        pending.remove(player);
        if pending.is_empty() {
            requests.remove(&world.id());
        }
    }
    if requests.is_empty() {
        HAS_REQUESTS.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    Some(())
}

fn editor_action(id: u64) -> bool {
    crate::infinity::is_view(id)
        || crate::decoration::is_menu(id)
        || crate::workstation::is_editor(id)
        || crate::upgrade_menu::is_editor(id)
        || crate::memory::is_editor(id)
        || crate::templates::is_editor(id)
        || filter_menu::is_editor(id)
}

fn compression_target(
    world: World<'_>,
    player: &moddedmc_api::Player<'_>,
    id: u64,
    tag: u64,
) -> Option<(Container, Page, usize)> {
    for slot in 0..MAX_MENU_SLOTS {
        let pos = unpack_position(tag ^ crate::compression::action_mask(slot));
        if !crate::within_storage_reach(player, pos) {
            continue;
        }
        if let Some(container) = Container::load(world, pos)
            && let Some(page) = container.page((id % PAIR_PAGE_OFFSET) as u8)
            && container.view(page).compression
            && container.view(page).menu_id() == id
        {
            return Some((container, page, slot));
        }
    }
    None
}

fn apply_compression_action(
    world: World<'_>,
    player: &moddedmc_api::Player<'_>,
    actor: moddedmc_api::entities::Entity<'_>,
    id: u64,
    tag: u64,
    gesture: crate::compression::Gesture<'_>,
) {
    if let Some((container, page, slot)) = compression_target(world, player, id, tag) {
        let _ = crate::compression::exchange(world, player, actor, &container, page, slot, gesture);
    }
}

fn target(world: World<'_>, tag: u64, current: u64) -> Option<(Container, Page, ControlAction)> {
    // A control can use the full BlockPos range. The current menu identifies
    // the unique block incarnation even if another candidate is loaded.
    [
        (0, ControlAction::NextPage),
        (SORT_TAG, ControlAction::Sort),
        (ORDER_TAG, ControlAction::ChangeOrder),
        (FILTER_TAG, ControlAction::EditFilters),
        (UPGRADE_FILTER_TAG, ControlAction::EditUpgradeFilters),
    ]
    .into_iter()
    .find_map(|(mask, action)| {
        let position = unpack_position(tag ^ mask);
        let container = Container::load(world, position)?;
        let page = container.page((current % PAIR_PAGE_OFFSET) as u8)?;
        let view = container.view(page);
        let available = match action {
            ControlAction::NextPage => page.count() > 1,
            ControlAction::Sort | ControlAction::ChangeOrder => page.sortable && !view.compression,
            ControlAction::EditFilters => page.filter_slot().is_some(),
            ControlAction::EditUpgradeFilters => view.compression && page.sort_slot().is_some(),
        };
        (available && view.menu_id() == current).then_some((container, page, action))
    })
}

fn apply_sort_action(
    world: World<'_>,
    container: &Container,
    page: Page,
    action: ControlAction,
) -> Option<()> {
    let mut inventory = container.inventory()?;
    let order = SortBy::load(inventory.entity_data());
    match action {
        ControlAction::NextPage
        | ControlAction::EditFilters
        | ControlAction::EditUpgradeFilters => return None,
        ControlAction::Sort => {
            let api = API.get()?;
            let base_limit = container.view(page).base_limit;
            inventory.sort(|id, bytes, total| {
                let info = api.stacks.info(bytes)?;
                let limit = stack_limit(base_limit, bytes, info.max_count);
                Some((order.key(id, bytes, info, total)?, limit))
            })?;
        }
        ControlAction::ChangeOrder => order.advance(inventory.entity_data_mut()),
    }
    if automation::persist_inventory(
        world,
        container,
        inventory,
        page.range().start,
        |inventory| container.commit(world, inventory),
    )? && page.count() > 1
    {
        refresh(world, container.position);
    }
    Some(())
}

pub(crate) fn schedule_refresh(world: World<'_>, position: Pos) {
    if let Ok(mut queue) = REFRESHES.lock() {
        queue.entry(world.id()).or_default().insert(position);
        HAS_REFRESHES.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn refresh(world: World<'_>, position: Pos) {
    let Some(container) = Container::load(world, position) else {
        crate::tanks::menu::refresh(world, position);
        return;
    };
    let Some(inventory) = container.inventory() else {
        return;
    };
    for page in (0..).map_while(|index| container.page(index)) {
        let view = container.view(page);
        let Some(stacks) = view.menu_stacks(Some(world), page, &inventory) else {
            return;
        };
        if automation::refresh_page(
            world,
            view,
            page,
            &stacks,
            automation::Recovery::Refresh,
            || container.unchanged(world),
        ) == Some(false)
        {
            schedule_refresh(world, position);
            return;
        }
    }
}
