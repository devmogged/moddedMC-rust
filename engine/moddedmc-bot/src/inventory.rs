use std::collections::HashMap;

use pumpkin_data::{
    data_component_impl::{ItemModelImpl, LodestoneTrackerImpl, Rarity},
    item::Item,
    packet::{CURRENT_MC_VERSION, PacketId, clientbound::play as p},
};
use pumpkin_protocol::{
    codec::item_stack_seralizer::ItemStackSerializer,
    ser::{NetworkReadExt as _, ReadingError},
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stack {
    item: &'static str,
    model: Option<Box<str>>,
    count: u8,
    rarity: Rarity,
    tracker: Option<LodestoneTrackerImpl>,
}

impl Stack {
    fn check(&self, name: &str, expected: &str, count: u8) -> Result<String, String> {
        // Keep carrier assertions available. A namespaced custom ID checks the wire model.
        let (item, observed) = if let Some(item) = Item::from_registry_key(expected) {
            (item.registry_key, self.item)
        } else if expected.contains(':') && !expected.starts_with("minecraft:") {
            (expected, self.model.as_deref().unwrap_or(self.item))
        } else {
            return Err(format!("unknown vanilla item {expected}"));
        };
        if observed == item && self.count == count {
            Ok(format!("{name} {observed} {}", self.count))
        } else {
            Err(format!(
                "expected bot {name} {item} {count}, got {observed} {}",
                self.count
            ))
        }
    }
}

#[derive(Default)]
pub struct Inventory {
    player: HashMap<i16, Stack>,
    menu: HashMap<i16, Stack>,
    menu_slots: i16,
    menu_generation: u64,
    menu_mark: Option<u64>,
    cursor: Option<Stack>,
    selected: i16,
}

impl Inventory {
    pub fn observe(
        &mut self,
        packet: i32,
        mut bytes: &[u8],
        window: i32,
    ) -> Result<(), ReadingError> {
        match PacketId(packet) {
            p::OPEN_SCREEN | p::MOUNT_SCREEN_OPEN => self.opened_menu(),
            p::CONTAINER_CLOSE => self.close_menu(),
            p::CONTAINER_SET_CONTENT => {
                let id = bytes.get_container_id(&CURRENT_MC_VERSION)?.0;
                bytes.get_var_int()?;
                let count = bytes.get_var_int()?.0;
                if !(0..=4096).contains(&count) {
                    return Err(ReadingError::Message("invalid inventory slot count".into()));
                }
                if id == 0 || id == window {
                    self.slots(id).clear();
                    if id != 0 {
                        self.menu_slots = count as i16;
                    }
                    for slot in 0..count as i16 {
                        self.insert(id, slot, stack(&mut bytes)?);
                    }
                    let cursor = stack(&mut bytes)?;
                    if id == window {
                        self.cursor = Some(cursor);
                    }
                }
            }
            p::CONTAINER_SET_SLOT => {
                let id = bytes.get_container_id(&CURRENT_MC_VERSION)?.0;
                bytes.get_var_int()?;
                let slot = bytes.get_i16_be()?;
                if (id == 0 || id == window) && (0..4096).contains(&slot) {
                    self.insert(id, slot, stack(&mut bytes)?);
                }
            }
            p::SET_PLAYER_INVENTORY => {
                let raw = bytes.get_var_int()?.0;
                let slot = match raw {
                    0..=8 => raw + 36,
                    9..=35 => raw,
                    36..=39 => 44 - raw,
                    40 => 45,
                    _ => return Ok(()),
                };
                self.player.insert(slot as i16, stack(&mut bytes)?);
            }
            p::SET_CURSOR_ITEM => self.cursor = Some(stack(&mut bytes)?),
            p::SET_HELD_SLOT => {
                let selected = bytes.get_var_int()?.0;
                if (0..=8).contains(&selected) {
                    self.selected = selected as i16;
                }
            }
            p::RESPAWN => *self = Self::default(),
            _ => {}
        }
        Ok(())
    }

    pub const fn select(&mut self, slot: i16) {
        self.selected = slot;
    }

    pub fn holds(&self, item: &'static Item) -> bool {
        [36 + self.selected, 45].into_iter().any(|slot| {
            self.player
                .get(&slot)
                .is_some_and(|stack| stack.item == item.registry_key && stack.count > 0)
        })
    }

    pub fn find_player_item(&self, id: &str, window: i32) -> Result<i16, String> {
        let item = Item::from_registry_key(id)
            .ok_or_else(|| format!("expected a slot number or vanilla item ID, got {id}"))?;
        let (slots, first) = if window == 0 {
            (&self.player, 9)
        } else if self.menu_slots >= 36 {
            (&self.menu, self.menu_slots - 36)
        } else {
            return Err(format!(
                "no player inventory slots received for menu {window}"
            ));
        };
        (first..first + 36)
            .find(|slot| {
                slots
                    .get(slot)
                    .is_some_and(|stack| stack.item == item.registry_key && stack.count > 0)
            })
            .ok_or_else(|| format!("no {id} in the player's inventory"))
    }

    // Only actual clientbound open packets advance the generation.
    fn opened_menu(&mut self) {
        self.menu_generation = self.menu_generation.saturating_add(1);
        self.close_menu();
    }

    pub fn mark_menu(&mut self, window: i32) -> Result<(), String> {
        if window != 0 && self.menu_slots == 0 {
            return Err("cannot mark a menu before its initial contents".into());
        }
        self.menu_mark = Some(self.menu_generation);
        Ok(())
    }

    pub fn close_menu(&mut self) {
        self.menu.clear();
        self.menu_slots = 0;
        self.cursor = None;
    }

    pub fn stonecutter_input(&self) -> Result<u16, String> {
        self.menu
            .get(&0)
            .filter(|stack| stack.count > 0)
            .and_then(|stack| Item::from_registry_key(stack.item))
            .map(|item| item.id)
            .ok_or_else(|| "no stonecutter input received".into())
    }

    pub fn predict_empty_cursor(&mut self) {
        self.cursor = Some(Stack {
            item: Item::AIR.registry_key,
            model: None,
            count: 0,
            rarity: Rarity::Common,
            tracker: None,
        });
    }

    fn insert(&mut self, id: i32, slot: i16, stack: Stack) {
        self.slots(id).insert(slot, stack.clone());
        // Standard container menus end with the same 27 inventory and nine hotbar slots.
        let player_start = self.menu_slots - 36;
        if id != 0 && player_start >= 0 && (player_start..self.menu_slots).contains(&slot) {
            self.player.insert(9 + slot - player_start, stack);
        }
    }

    const fn slots(&mut self, id: i32) -> &mut HashMap<i16, Stack> {
        if id == 0 {
            &mut self.player
        } else {
            &mut self.menu
        }
    }

    fn check_menu(&self, window: i32, count: &str) -> Result<String, String> {
        let count = count
            .parse::<i16>()
            .ok()
            .filter(|&n| (1..=4096).contains(&n))
            .ok_or("invalid menu slot count")?;
        // OPEN_SCREEN arrives before the initial contents. Player slots alone
        // must not satisfy an assertion about a newly opened container.
        if window == 0 || self.menu_slots != count {
            return Err(format!(
                "expected a menu with {count} slots, got window {window} with {}",
                self.menu_slots
            ));
        }
        Ok(format!("menu {count}"))
    }

    fn check_menu_next(&self, window: i32, count: &str) -> Result<String, String> {
        let mark = self.menu_mark.ok_or("menu-next requires menu-mark")?;
        if self.menu_generation <= mark {
            return Err(format!(
                "no new server menu after generation {mark}: window {window}, generation {}, {} slots",
                self.menu_generation, self.menu_slots
            ));
        }
        self.check_menu(window, count)?;
        Ok(format!(
            "menu-next {count}, window {window}, generation {} (after {mark})",
            self.menu_generation
        ))
    }

    pub fn check(&self, args: &str, window: i32) -> Result<String, String> {
        let args = args.split_whitespace().collect::<Vec<_>>();
        if let ["tracker", slot, expected @ ..] = args.as_slice() {
            let slot = slot.parse::<i16>().map_err(|_| "invalid tracker slot")?;
            let stack = self
                .player
                .get(&slot)
                .ok_or("server did not send tracker slot")?;
            match expected {
                ["absent"] if stack.tracker.is_none() => {
                    return Ok(format!("tracker {slot} absent"));
                }
                ["none"]
                    if stack
                        .tracker
                        .as_ref()
                        .and_then(|t| t.target.as_ref())
                        .is_none() =>
                {
                    return Ok(format!("tracker {slot} none"));
                }
                [dimension, x, z] | [dimension, x, _, z] => {
                    let x = x.parse::<i32>().map_err(|_| "invalid tracker x")?;
                    let z = z.parse::<i32>().map_err(|_| "invalid tracker z")?;
                    let y = if expected.len() == 4 {
                        Some(
                            expected[2]
                                .parse::<i32>()
                                .map_err(|_| "invalid tracker y")?,
                        )
                    } else {
                        None
                    };
                    if let Some(tracker) = &stack.tracker
                        && !tracker.tracked
                        && let Some(target) = &tracker.target
                        && target.dimension == *dimension
                        && target.x == x
                        && target.z == z
                        && y.is_none_or(|y| target.y == y)
                    {
                        return Ok(y.map_or_else(
                            || format!("tracker {slot} {dimension} {x} {z}"),
                            |y| format!("tracker {slot} {dimension} {x} {y} {z}"),
                        ));
                    }
                }
                _ => {}
            }
            return Err(format!(
                "unexpected tracker in slot {slot}: {:?}",
                stack.tracker
            ));
        }
        let (args, rarity) = match args.as_slice() {
            [args @ .., "rarity", value] => (
                args,
                Some(Rarity::from_name(value).ok_or("invalid rarity")?),
            ),
            args => (args, None),
        };
        let (name, expected_item, expected_count, actual) = match args {
            ["menu", count] if rarity.is_none() => return self.check_menu(window, count),
            ["menu-next", count] if rarity.is_none() => return self.check_menu_next(window, count),
            ["cursor", item, count] => ("cursor".to_owned(), item, count, self.cursor.as_ref()),
            ["slot", slot, item, count] => {
                let slot = slot
                    .parse::<i16>()
                    .ok()
                    .filter(|&slot| (0..4096).contains(&slot))
                    .ok_or("invalid inventory slot")?;
                let slots = if window == 0 {
                    &self.player
                } else {
                    &self.menu
                };
                (format!("slot {slot}"), item, count, slots.get(&slot))
            }
            _ => {
                return Err(
                    "expect requires slot <index> <item> <count> or cursor <item> <count>".into(),
                );
            }
        };
        let count = expected_count
            .parse::<u8>()
            .map_err(|_| "invalid expected item count")?;
        let actual =
            actual.ok_or_else(|| format!("server did not send {name} for menu {window}"))?;
        let item = actual.check(&name, expected_item, count)?;
        if let Some(expected) = rarity {
            if actual.rarity != expected {
                return Err(format!(
                    "expected bot {item} rarity {}, got {}",
                    expected.to_name(),
                    actual.rarity.to_name()
                ));
            }
            return Ok(format!("{item} rarity {}", expected.to_name()));
        }
        Ok(item)
    }
}

fn stack(bytes: &mut &[u8]) -> Result<Stack, ReadingError> {
    let stack = ItemStackSerializer::read_with_version(bytes, &CURRENT_MC_VERSION)?.0;
    Ok(Stack {
        item: stack.get_item().registry_key,
        model: stack
            .get_data_component::<ItemModelImpl>()
            .filter(|model| !model.id.starts_with("minecraft:"))
            .map(|model| Box::from(model.id.as_ref())),
        count: stack.item_count,
        rarity: stack.get_rarity(),
        tracker: stack.get_data_component::<LodestoneTrackerImpl>().cloned(),
    })
}

#[cfg(test)]
mod readiness_tests {
    use super::Inventory;

    #[test]
    fn next_menu_requires_observed_open_and_full_contents() {
        let mut inventory = Inventory::default();
        inventory.opened_menu();
        assert!(inventory.mark_menu(1).is_err());
        inventory.menu_slots = 90;
        assert!(inventory.check("menu-next 90", 1).is_err());
        assert!(inventory.mark_menu(1).is_ok());
        assert!(inventory.check("menu 90", 1).is_ok());
        assert!(inventory.check("menu-next 90", 1).is_err());
        // A replacement with the same native slot count is not ready on open alone.
        inventory.opened_menu();
        assert!(inventory.check("menu-next 90", 2).is_err());
        inventory.menu_slots = 90;
        assert!(inventory.check("menu-next 90", 2).is_ok());
        inventory.close_menu();
        assert!(inventory.check("menu-next 90", 0).is_err());
    }
}
