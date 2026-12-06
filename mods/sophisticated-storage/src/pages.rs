use std::{
    collections::HashMap,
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
    MENU, STORAGE_ACCESS, View,
    blocks::{Family, storage},
    inventory::{Compound, Inventory},
    open_view,
};

pub(crate) const MAX_MENU_SLOTS: usize = 54;
pub(crate) const ID_STRIDE: u64 = 4;
const ITEMS_PER_PAGE: usize = 45;
const NEXT_SLOT: usize = MAX_MENU_SLOTS - 1;

#[derive(Clone, Copy)]
pub(crate) struct Page {
    pub(crate) index: u8,
    capacity: usize,
}

impl Page {
    pub(crate) fn new(capacity: usize, index: u8) -> Option<Self> {
        let page = Self { index, capacity };
        (usize::from(index) < page.count()).then_some(page)
    }

    pub(crate) fn containing(capacity: usize, slot: usize) -> Option<Self> {
        if slot >= capacity {
            return None;
        }
        Self::new(
            capacity,
            if capacity > MAX_MENU_SLOTS {
                u8::try_from(slot / ITEMS_PER_PAGE).ok()?
            } else {
                0
            },
        )
    }

    fn count(self) -> usize {
        if self.capacity > MAX_MENU_SLOTS {
            self.capacity.div_ceil(ITEMS_PER_PAGE)
        } else {
            1
        }
    }

    pub(crate) fn range(self) -> Range<usize> {
        if self.capacity > MAX_MENU_SLOTS {
            let start = usize::from(self.index) * ITEMS_PER_PAGE;
            start..(start + ITEMS_PER_PAGE).min(self.capacity)
        } else {
            0..self.capacity
        }
    }

    pub(crate) fn item_count(self) -> usize {
        self.range().len()
    }

    pub(crate) fn menu_slots(self) -> usize {
        self.capacity.min(MAX_MENU_SLOTS).div_ceil(9) * 9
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
            let icon = Compound::from([
                ("id".into(), Value::String("minecraft:arrow".into())),
                ("count".into(), Value::Int(1)),
                (
                    "components".into(),
                    Value::Compound(Compound::from([(
                        "minecraft:item_name".into(),
                        Value::String("Next page".into()),
                    )])),
                ),
            ]);
            stacks[NEXT_SLOT] = Some(fastnbt::to_bytes(&icon).ok()?);
        }
        Some(stacks)
    }

    pub(crate) fn limits(self, multiplier: u32) -> Vec<u32> {
        vec![64 * multiplier; self.menu_slots()]
    }

    pub(crate) fn controls(self, pos: Pos) -> Vec<Control> {
        if self.count() > 1 {
            vec![Control {
                slot: NEXT_SLOT as u8,
                tag: pack_position(pos),
            }]
        } else {
            Vec::new()
        }
    }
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

type WorldRequests = HashMap<usize, HashMap<String, (Pos, u64)>>;
static REQUESTS: LazyLock<Mutex<WorldRequests>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::Players)?;
    inventory_menu::require_cursor().map(|_| ())
}

pub(crate) fn action(action: Action<'_>) {
    // The host invokes this while processing the old menu. Open the next page on the world tick.
    if let Ok(mut requests) = REQUESTS.lock() {
        requests.entry(action.world.id()).or_default().insert(
            action.player.name().to_owned(),
            (unpack_position(action.tag), action.inventory),
        );
    }
}

pub(crate) fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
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
            let Some((position, current_id)) = pending.remove(player.name()) else {
                return;
            };
            if entity.flags() & ENTITY_ALIVE == 0 || cursor.get(&player, menu, current_id).is_none()
            {
                return;
            }
            let Some(snapshot) = world.entity_snapshot(position) else {
                return;
            };
            let Some(storage) = storage(snapshot.state) else {
                return;
            };
            let current = View {
                position,
                incarnation: snapshot.incarnation,
                page: (current_id % ID_STRIDE) as u8,
                reject_shulkers: storage.family == Family::Shulker,
                multiplier: storage.multiplier,
            };
            let Some(page) = Page::new(storage.slots, current.page) else {
                return;
            };
            if current_id != current.menu_id() || page.count() == 1 {
                return;
            }
            let next = View {
                page: ((usize::from(current.page) + 1) % page.count()) as u8,
                ..current
            };
            open_view(world, &player, next, storage, &snapshot);
        });
        if pending.is_empty() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_netherite_page_has_exactly_forty_two_items_and_a_control() {
        let page = Page::containing(132, 131).expect("last slot is in bounds");
        assert_eq!(page.range(), 90..132);
        assert_eq!(page.item_count(), 42);
        assert!(page.access()[41].insert);
        assert!(!page.access()[42].insert);
        assert_eq!(page.controls(Pos::default())[0].slot, 53);
        assert!(Page::new(132, 3).is_none());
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
