use std::collections::HashMap;

use pumpkin_data::{
    data_component_impl::{ConsumableImpl, ItemModelImpl, LodestoneTrackerImpl, Rarity},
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
    use_animation: Option<(&'static str, i32)>,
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
    worn_window: Option<i32>,
    closed_worn: Option<i32>,
    cursor: Option<Stack>,
    selected: i16,
}

impl Inventory {
    pub fn observe(
        &mut self,
        packet: i32,
        mut bytes: &[u8],
        window: i32,
    ) -> Result<bool, ReadingError> {
        // True only for a fully decoded, exact ordinary current menu frame.
        // Existing partial/foreign/worn inventory handling stays unchanged.
        let mut complete_menu = false;
        match PacketId(packet) {
            p::OPEN_SCREEN | p::MOUNT_SCREEN_OPEN => self.close_menu(),
            p::CONTAINER_CLOSE => {
                let id = bytes.get_var_int()?.0;
                if self.closed_worn == Some(id) {
                    self.closed_worn = None;
                } else if !self.close_worn(id) && self.worn_window.is_none() {
                    self.close_menu();
                }
            }
            p::CONTAINER_SET_CONTENT => {
                let id = bytes.get_container_id(&CURRENT_MC_VERSION)?.0;
                bytes.get_var_int()?;
                let count = bytes.get_var_int()?.0;
                if !(0..=4096).contains(&count) {
                    return Err(ReadingError::Message("invalid inventory slot count".into()));
                }
                if id == 0 || id == window {
                    if self.worn_window == Some(id) {
                        if count != 73 {
                            return Err(ReadingError::Message(
                                "worn player inventory must contain 73 native slots".into(),
                            ));
                        }
                        // Decode the complete real view before exposing any
                        // slots or cursor to scenario commands.
                        let received: Vec<_> = (0..count)
                            .map(|_| stack(&mut bytes))
                            .collect::<Result<_, _>>()?;
                        let cursor = stack(&mut bytes)?;
                        if !bytes.is_empty() {
                            return Err(ReadingError::Message(
                                "trailing worn inventory frame bytes".into(),
                            ));
                        }
                        self.menu.clear();
                        self.menu_slots = 73;
                        for (slot, item) in (0i16..73).zip(received) {
                            self.insert(id, slot, item);
                        }
                        self.cursor = Some(cursor);
                        return Ok(false);
                    }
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
                        complete_menu = id != 0 && bytes.is_empty();
                    }
                }
            }
            p::CONTAINER_SET_SLOT => {
                let id = bytes.get_container_id(&CURRENT_MC_VERSION)?.0;
                bytes.get_var_int()?;
                let slot = bytes.get_i16_be()?;
                if self.worn_window == Some(id) && !(0..73).contains(&slot) {
                    return Err(ReadingError::Message(
                        "invalid native worn inventory slot".into(),
                    ));
                }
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
                    _ => return Ok(false),
                };
                let stack = stack(&mut bytes)?;
                self.player.insert(slot as i16, stack.clone());
                if self.worn_window.is_some() && self.menu_slots == 73 {
                    self.menu.insert(slot as i16, stack);
                }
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
        Ok(complete_menu)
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
        } else if self.worn_window == Some(window) && self.menu_slots == 73 {
            // Real player layout: slots 9..45, not the end of the 73-slot
            // window. Cargo is 46..73 and is not a player-held payer.
            (&self.menu, 9)
        } else if self.worn_window == Some(window) {
            return Err("waiting for the native worn inventory image".into());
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

    pub fn worn_matches(&self, item: &str) -> bool {
        self.player.get(&6).is_some_and(|stack| {
            stack.count == 1 && stack.model.as_deref().unwrap_or(stack.item) == item
        })
    }

    pub fn open_worn(&mut self, window: i32) {
        self.menu.clear();
        self.menu_slots = 0;
        self.worn_window = Some(window);
        self.closed_worn = None;
        // No fake empty cursor: the real base cursor is carried until
        // the actual accepted 73-slot frame replaces it.
    }

    pub fn worn_ready(&self, window: i32) -> bool {
        !self.is_worn(window) || self.menu_slots == 73
    }

    pub fn is_worn(&self, window: i32) -> bool {
        self.worn_window == Some(window)
    }

    pub fn close_worn(&mut self, window: i32) -> bool {
        if self.worn_window != Some(window) {
            return false;
        }
        self.menu.clear();
        self.menu_slots = 0;
        self.worn_window = None;
        self.closed_worn = Some(window);
        // Actual owner-exit / native close retains the cursor until the
        // authoritative base frame; never infer payment from local close.
        true
    }

    pub fn close_menu(&mut self) {
        self.menu.clear();
        self.menu_slots = 0;
        self.worn_window = None;
        self.closed_worn = None;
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
            use_animation: None,
        });
    }

    fn insert(&mut self, id: i32, slot: i16, stack: Stack) {
        self.slots(id).insert(slot, stack.clone());
        if self.worn_window == Some(id) {
            // The exact genuine native player slots are unchanged at the
            // start of the view; cargo must never be mirrored as payment.
            if (0..46).contains(&slot) {
                self.player.insert(slot, stack);
            }
            return;
        }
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

    fn check_use_animation(
        &self,
        slot: &str,
        item: &str,
        count: &str,
        pose: &str,
        ticks: &str,
        window: i32,
    ) -> Result<String, String> {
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
        let actual = slots
            .get(&slot)
            .ok_or("server did not send animation slot")?;
        let count = count
            .parse::<u8>()
            .map_err(|_| "invalid expected item count")?;
        let ticks = ticks
            .parse::<i32>()
            .map_err(|_| "invalid animation duration")?;
        let item = actual.check(&format!("slot {slot}"), item, count)?;
        let expected = if pose == "absent" && ticks == 0 {
            None
        } else if pose != "absent" && ticks > 0 {
            Some((pose, ticks))
        } else {
            return Err("invalid animation expectation".into());
        };
        if actual.use_animation != expected {
            return Err(format!(
                "expected {item} use-animation {pose} {ticks}, got {:?}",
                actual.use_animation
            ));
        }
        Ok(format!("{item} use-animation {pose} {ticks}"))
    }

    pub fn check(&self, args: &str, window: i32) -> Result<String, String> {
        let args = args.split_whitespace().collect::<Vec<_>>();
        if let ["slot", slot, item, count, "use-animation", pose, ticks] = args.as_slice() {
            return self.check_use_animation(slot, item, count, pose, ticks, window);
        }
        self.check_inventory_args(&args, window)
    }

    fn check_inventory_args(&self, args: &[&str], window: i32) -> Result<String, String> {
        if let ["tracker", slot, expected @ ..] = args {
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
        let (args, rarity) = match args {
            [args @ .., "rarity", value] => (
                args,
                Some(Rarity::from_name(value).ok_or("invalid rarity")?),
            ),
            args => (args, None),
        };
        let (name, expected_item, expected_count, actual) = match args {
            ["menu", count] if rarity.is_none() => return self.check_menu(window, count),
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
        use_animation: stack
            .get_data_component::<ConsumableImpl>()
            .map(|value| (value.animation.to_str(), value.consume_ticks())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observed(item: &'static Item, model: Option<&str>, count: u8) -> Stack {
        Stack {
            item: item.registry_key,
            model: model.map(Box::from),
            count,
            rarity: Rarity::Common,
            tracker: None,
            use_animation: None,
        }
    }

    #[test]
    fn use_animation_requires_received_slot_identity_count_and_pose() {
        let mut inventory = Inventory::default();
        let bow = "slot 36 minecraft:paper 2 use-animation bow 100";
        assert!(inventory.check(bow, 0).is_err());
        let mut item = observed(&Item::PAPER, None, 2);
        item.use_animation = Some(("bow", 100));
        inventory.player.insert(36, item);
        assert!(inventory.check(bow, 0).is_ok());
        for wrong in [
            "slot 36 minecraft:paper 1 use-animation bow 100",
            "slot 36 minecraft:stick 2 use-animation bow 100",
            "slot 36 minecraft:paper 2 use-animation eat 100",
            "slot 36 minecraft:paper 2 use-animation bow 99",
            "slot 36 minecraft:paper 2 use-animation absent 0",
        ] {
            assert!(inventory.check(wrong, 0).is_err());
        }
        let plain = observed(&Item::PAPER, None, 2);
        inventory.player.insert(36, plain);
        assert!(
            inventory
                .check("slot 36 minecraft:paper 2 use-animation absent 0", 0)
                .is_ok()
        );
        assert!(inventory.check(bow, 0).is_err());
    }

    #[test]
    fn extended_player_slots_never_mirror_cargo_as_player_payment() {
        let mut inventory = Inventory::default();
        inventory
            .player
            .insert(6, observed(&Item::PAPER, Some("quark:backpack"), 1));
        assert!(inventory.worn_matches("quark:backpack"));
        inventory.open_worn(7);
        assert!(!inventory.worn_ready(7));
        inventory.menu_slots = 73;
        inventory.insert(7, 9, observed(&Item::DIAMOND, None, 3));
        inventory.insert(7, 46, observed(&Item::EMERALD, None, 8));
        assert_eq!(inventory.find_player_item("minecraft:diamond", 7), Ok(9));
        assert!(inventory.find_player_item("minecraft:emerald", 7).is_err());
        assert!(!inventory.player.contains_key(&18)); // ordinary last-36 mapping would credit this
        assert_eq!(inventory.menu.get(&46).map(|stack| stack.count), Some(8));
        inventory.cursor = Some(observed(&Item::DIAMOND, None, 1));
        assert!(inventory.close_worn(7));
        assert_eq!(inventory.cursor.as_ref().map(|stack| stack.count), Some(1));
        assert!(inventory.menu.is_empty());
    }
}
