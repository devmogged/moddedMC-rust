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
pub(crate) const ID_STRIDE: u64 = PAIR_PAGE_OFFSET * 2;
const ITEMS_PER_PAGE: usize = 45;
const NEXT_SLOT: usize = MAX_MENU_SLOTS - 1;
const SORT_TAG: u64 = 1 << 63;
const ORDER_TAG: u64 = 1 << 62;
const FILTER_TAG: u64 = 1 << 61;

#[derive(Clone, Copy)]
enum ControlAction {
    NextPage,
    Sort,
    ChangeOrder,
    EditFilters,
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
            stacks[slot] = Some(control_stack("minecraft:redstone", "Upgrade Settings")?);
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

    fn filter_slot(self) -> Option<usize> {
        (self.upgrades != 0).then(|| {
            self.menu_slots() - 1 - usize::from(self.count() > 1) - 2 * usize::from(self.sortable)
        })
    }

    pub(crate) fn controls(self, pos: Pos) -> Vec<Control> {
        let tag = pack_position(pos);
        let mut controls = Vec::with_capacity(4);
        if self.count() > 1 {
            controls.push(Control {
                slot: NEXT_SLOT as u8,
                tag,
            });
        }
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
fn pack_position(p: Pos) -> u64 {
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

type WorldRequests = HashMap<usize, HashMap<String, (u64, u64, bool)>>;
static REQUESTS: LazyLock<Mutex<WorldRequests>> = LazyLock::new(|| Mutex::new(HashMap::new()));
type Refreshes = HashMap<usize, HashSet<Pos>>;
static REFRESHES: LazyLock<Mutex<Refreshes>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::Players)?;
    inventory_menu::require_cursor().map(|_| ())
}

pub(crate) fn action(action: Action<'_>) {
    // The host invokes this while processing the old menu. Open the next page on the world tick.
    if let Ok(mut requests) = REQUESTS.lock() {
        requests.entry(action.world.id()).or_default().insert(
            action.player.name().to_owned(),
            (action.tag, action.inventory, action.quick_move),
        );
    }
}

pub(crate) fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    let refreshes = REFRESHES
        .lock()
        .ok()
        .and_then(|mut queue| queue.remove(&world.id()));
    for pos in refreshes.into_iter().flatten() {
        refresh(world, pos);
    }

    let Ok(mut requests) = REQUESTS.lock() else {
        return;
    };
    let Some(mut pending) = requests.remove(&world.id()) else {
        return;
    };
    drop(requests);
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
            let Some((tag, current_id, quick)) = pending.remove(player.name()) else {
                return;
            };
            if crate::stonecutter::is_editor(current_id) {
                if entity.flags() & ENTITY_ALIVE != 0 {
                    let _ =
                        crate::stonecutter::action(world, &player, entity, tag, current_id, quick);
                }
                return;
            }
            if crate::cooking_menu::is_editor(current_id) {
                let _ = crate::cooking_menu::action(world, &player, tag, current_id);
                return;
            }
            if filter_menu::is_editor(current_id) {
                let _ = filter_menu::action(world, &player, tag, current_id);
                return;
            }
            if entity.flags() & ENTITY_ALIVE == 0 || cursor.get(&player, menu, current_id).is_none()
            {
                return;
            }
            let Some((container, page, action)) = target(world, tag, current_id) else {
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
                ControlAction::EditFilters => {
                    filter_menu::open_from_storage(world, &player, &container, page);
                }
            }
        });
        if pending.is_empty() {
            break;
        }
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
    ]
    .into_iter()
    .find_map(|(mask, action)| {
        let position = unpack_position(tag ^ mask);
        let container = Container::load(world, position)?;
        let page = container.page((current % PAIR_PAGE_OFFSET) as u8)?;
        let available = match action {
            ControlAction::NextPage => page.count() > 1,
            ControlAction::Sort | ControlAction::ChangeOrder => page.sortable,
            ControlAction::EditFilters => page.filter_slot().is_some(),
        };
        (available && container.view(page).menu_id() == current)
            .then_some((container, page, action))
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
        ControlAction::NextPage | ControlAction::EditFilters => return None,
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
    }
}

fn refresh(world: World<'_>, position: Pos) {
    let Some(container) = Container::load(world, position) else {
        return;
    };
    let Some(inventory) = container.inventory() else {
        return;
    };
    for page in (0..).map_while(|index| container.page(index)) {
        let view = container.view(page);
        let Some(stacks) = view.menu_stacks(page, &inventory) else {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_upgrade_slots_leave_controls_and_all_items_reachable() {
        let mut reached = 0;
        for index in 0..7 {
            let page = Page::new(264, 10, true, index).unwrap();
            assert_eq!(page.range().start, reached);
            assert!(page.item_count() + 10 <= page.filter_slot().unwrap());
            reached = page.range().end;
            assert_eq!(
                Page::containing(264, 10, true, reached - 1).unwrap().index,
                index
            );
        }
        assert_eq!(reached, 264);
        assert!(Page::new(264, 10, true, 7).is_none());
        let zero = Page::new(4, 0, false, 0).unwrap();
        assert_eq!(zero.menu_slots(), 9);
        assert!(zero.controls(Pos::default()).is_empty());
    }

    #[test]
    fn largest_configured_pair_reaches_ninth_page_without_id_overlap() {
        let mut reached = 0;
        for index in 0..9 {
            let page = Page::new(360, 10, true, index).unwrap();
            assert_eq!(page.range().start, reached);
            assert!(page.item_count() + 10 <= page.filter_slot().unwrap());
            reached = page.range().end;
            assert_eq!(
                Page::containing(360, 10, true, reached - 1).unwrap().index,
                index
            );
            assert!(u64::from(index) < PAIR_PAGE_OFFSET);
        }
        assert_eq!(reached, 360);
        assert!(Page::new(360, 10, true, 9).is_none());
        assert_eq!(
            Page::containing(360, 10, true, 359).unwrap().range(),
            320..360
        );
    }

    #[test]
    fn the_last_netherite_page_has_exactly_forty_two_items_and_a_control() {
        let page = Page::containing(132, 5, true, 131).expect("last slot is in bounds");
        assert_eq!(page.range(), 90..132);
        assert_eq!(page.item_count(), 42);
        assert!(page.access()[41].insert);
        assert!(!page.access()[42].insert);
        assert_eq!(page.controls(Pos::default())[0].slot, 53);
        assert_eq!(page.limits(128)[53], 0);
        assert!(Page::new(132, 5, true, 3).is_none());
    }

    #[test]
    fn actions_preserve_signed_block_coordinates() {
        let position = Pos {
            x: -29_999_981,
            y: -63,
            z: 29_999_981,
        };
        assert_eq!(unpack_position(pack_position(position)), position);
    }
}
