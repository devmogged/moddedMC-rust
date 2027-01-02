use std::collections::HashMap;

use pumpkin_data::{
    packet::{CURRENT_MC_VERSION, PacketId, clientbound::play as p},
    screen::WindowType,
};
use pumpkin_protocol::{
    VarInt,
    codec::item_stack_seralizer::OptionalItemStackHash,
    java::server::play::{
        ActionType, SAttack, SClickSlot, SClientCommand, SClientTickEnd, SCloseContainer,
        SContainerButtonClick, SCustomPayload, SInteract, SPlaceRecipe, SPlayerPosition,
        SPlayerRotation, SSetHeldItem, SlotActionType,
    },
    ser::NetworkReadExt as _,
};
use pumpkin_util::math::vector3::Vector3;
use tokio::sync::Mutex;

use crate::{
    Writer, bot::send_framed_packet, inventory::Inventory, movement::Player, send, worn_cargo,
};

struct CatalogueInsert {
    menu: i32,
    generation: u64,
    search_token: u64,
    input: Option<CatalogueInput>,
}

struct CatalogueInput {
    token: u64,
    rows: u64,
    sequence: u32,
}

struct PhysicalSearch {
    menu: i32,
    generation: u64,
    token: u64,
    limit: u16,
    sequence: u32,
}

fn valid_physical_search_text(text: &str, limit: u16) -> bool {
    (1..=256).contains(&limit)
        && text.len() <= 3 * usize::from(limit)
        && text.encode_utf16().count() <= usize::from(limit)
        && !text.chars().any(char::is_control)
}

/// Test-only observation of a real single incremental recipe-book add.
#[derive(Default)]
struct RecipeProbe {
    window: i32,
    armed: bool,
    expected_type: i32,
    display: Option<i32>,
}

#[derive(Default)]
pub struct State {
    window: i32,
    revisions: HashMap<i32, VarInt>,
    inventory: Inventory,
    inventory_error: Option<String>,
    menu_generation: u64,
    open_generation: Option<u64>,
    complete_generation: Option<u64>,
    marked_generation: Option<u64>,
    stonecutter: bool,
    chest_slots: Option<i16>,
    recipe_menu: bool,
    recipe_probe: RecipeProbe,
    recipe_inputs: Vec<u8>,
    physical_search: Option<PhysicalSearch>,
    last_physical_search_token: u64,
    catalogue_insert_enabled: bool,
    catalogue_insert: Option<CatalogueInsert>,
    last_catalogue_token: u64,
    worn: worn_cargo::Session,
}

impl State {
    pub fn prepare_worn(&mut self, item: &str) -> Result<(), String> {
        let owner = self.inventory.worn_matches(item);
        self.worn.prepare(item, self.window, owner)
    }

    pub fn clear_worn_request(&mut self) {
        self.worn.clear_request();
    }

    pub fn worn_payload(&mut self, data: &[u8]) -> Result<Option<Vec<u8>>, String> {
        let inventory = &self.inventory;
        match self
            .worn
            .receive(data, self.window, |item| inventory.worn_matches(item))?
        {
            worn_cargo::Event::Send(reply) => Ok(Some(reply)),
            worn_cargo::Event::Accept(window) => {
                self.window = window;
                self.physical_search = None;
                self.catalogue_insert = None;
                self.open_generation = None;
                self.complete_generation = None;
                self.stonecutter = false;
                self.chest_slots = None;
                self.recipe_menu = false;
                self.recipe_probe = RecipeProbe::default();
                self.revisions.remove(&window);
                self.inventory.open_worn(window);
                // The real following CONTAINER_SET_CONTENT establishes 73
                // slots and the cursor. Until then the bot cannot click.
                Ok(None)
            }
            worn_cargo::Event::Exit(window) => {
                debug_assert_eq!(self.window, window);
                // The real subsequent native close and base frame own
                // the physical cursor and player inventory transition.
                Ok(None)
            }
            worn_cargo::Event::Ignore => Ok(None),
        }
    }

    pub fn enable_catalogue_insert(&mut self) -> Result<(), String> {
        if self.window != 0 {
            return Err("enable catalogue insertion before opening a menu".into());
        }
        self.catalogue_insert_enabled = true;
        Ok(())
    }

    /// Bind the existing ordinary catalogue search and its insertion grant to
    /// the current observed chest generation. A panel or unrelated payload
    /// does not create an ordinary insertion grant.
    pub fn observe_catalogue_insert(&mut self, data: &[u8]) -> Result<bool, String> {
        if !self.catalogue_insert_enabled {
            return Ok(false);
        }
        let (Some(generation), Some(slots)) = (self.open_generation, self.chest_slots) else {
            return Ok(false);
        };
        if let Some(body) = data.strip_prefix(&[1, 5]) {
            if body.len() > 4096 {
                return Err("oversized catalogue search open".into());
            }
            let value: serde_json::Value =
                serde_json::from_slice(body).map_err(|_| "invalid catalogue search open")?;
            let fields = value.as_object().ok_or("invalid catalogue search open")?;
            let (Some(menu), Some(token), Some(text), Some(limit)) = (
                fields.get("menu").and_then(serde_json::Value::as_u64),
                fields.get("token").and_then(serde_json::Value::as_u64),
                fields.get("input").and_then(serde_json::Value::as_str),
                fields.get("limit").and_then(serde_json::Value::as_u64),
            ) else {
                return Err("invalid catalogue search fields".into());
            };
            let menu = u8::try_from(menu).map_err(|_| "invalid catalogue search menu")?;
            let limit = u16::try_from(limit).map_err(|_| "invalid catalogue search limit")?;
            if self.window != i32::from(menu) || token <= self.last_catalogue_token {
                return Ok(false);
            }
            if fields.len() != 4 || menu == 0 || !valid_physical_search_text(text, limit) {
                return Err("invalid catalogue search binding".into());
            }
            // The owner serializes exactly this four-field struct in this
            // order. A Value alone would silently accept duplicate keys.
            let input = serde_json::to_string(text).map_err(|_| "invalid catalogue search text")?;
            let canonical =
                format!(r#"{{"menu":{menu},"token":{token},"input":{input},"limit":{limit}}}"#);
            if body != canonical.as_bytes() {
                return Err("noncanonical catalogue search open".into());
            }
            if self.catalogue_insert.is_some() {
                return Err("catalogue search already bound to this generation".into());
            }
            self.last_catalogue_token = token;
            self.catalogue_insert = Some(CatalogueInsert {
                menu: self.window,
                generation,
                search_token: token,
                input: None,
            });
            return Ok(false);
        }
        let Some(body) = data.strip_prefix(&[1, 15]) else {
            return Ok(false);
        };
        if body.len() != 25 {
            return Err("invalid catalogue insertion open".into());
        }
        let menu = i32::from(body[0]);
        let search_token = u64::from_be_bytes(body[1..9].try_into().map_err(|_| "search token")?);
        let token = u64::from_be_bytes(body[9..17].try_into().map_err(|_| "input token")?);
        let rows = u64::from_be_bytes(body[17..25].try_into().map_err(|_| "row mask")?);
        let window = self.window;
        let Some(search) = self.catalogue_insert.as_mut().filter(|search| {
            search.menu == menu
                && menu == window
                && search.generation == generation
                && search.search_token == search_token
        }) else {
            return Ok(false);
        };
        if token <= self.last_catalogue_token {
            return Ok(false);
        }
        if search.input.is_some() || rows == 0 || rows >> slots != 0 {
            return Err("invalid catalogue insertion binding".into());
        }
        self.last_catalogue_token = token;
        search.input = Some(CatalogueInput {
            token,
            rows,
            sequence: 0,
        });
        Ok(true)
    }

    /// Submit only the existing managed catalogue insertion opcode. This is
    /// not a vanilla inventory click, and never predicts a paid cursor change.
    pub fn catalogue_insert_input(&mut self, args: &str) -> Result<Vec<u8>, String> {
        let parts: Vec<_> = args.split_whitespace().collect();
        let [slot, mode] = parts.as_slice() else {
            return Err("catalogue-insert requires slot and entire or single".into());
        };
        let slot = slot.parse::<u8>().map_err(|_| "invalid catalogue slot")?;
        let mode = match *mode {
            "entire" => 6,
            "single" => 7,
            _ => return Err("invalid catalogue insertion mode".into()),
        };
        let generation = self
            .complete_menu_generation()
            .ok_or("no complete ordinary menu for catalogue insertion")?;
        let slots = self.chest_slots.ok_or("no ordinary chest-like menu")?;
        if !self.inventory.catalogue_cursor_ready(slots + 36) {
            return Err("no current authoritative occupied catalogue cursor".into());
        }
        let revision = self
            .revisions
            .get(&self.window)
            .ok_or("no catalogue revision")?
            .0;
        let revision = u32::try_from(revision).map_err(|_| "invalid catalogue revision")?;
        let window = self.window;
        let input = self
            .catalogue_insert
            .as_mut()
            .filter(|search| search.menu == window && search.generation == generation)
            .and_then(|search| search.input.as_mut())
            .ok_or("no current catalogue insertion grant")?;
        if slot >= 64 || input.rows & (1u64 << slot) == 0 {
            return Err("slot is not an admitted catalogue result".into());
        }
        let sequence = input
            .sequence
            .checked_add(1)
            .ok_or("catalogue sequence exhausted")?;
        input.sequence = sequence;
        let mut data = vec![1, 16];
        data.extend_from_slice(&input.token.to_be_bytes());
        data.extend_from_slice(&sequence.to_be_bytes());
        data.extend_from_slice(&revision.to_be_bytes());
        data.extend_from_slice(&[slot, mode]);
        self.inventory.require_new_cursor_observation();
        Ok(data)
    }

    /// Only the existing physical-search open message may bind a search
    /// submission, and only to this bot's observed ordinary menu generation.
    pub fn observe_physical_search(&mut self, data: &[u8]) -> Result<bool, String> {
        let Some(body) = data.strip_prefix(&[1, 26]) else {
            return Ok(false);
        };
        if body.len() > 4096 {
            return Err("oversized physical search open".into());
        }
        let value: serde_json::Value =
            serde_json::from_slice(body).map_err(|_| "invalid physical search open")?;
        let open = value.as_object().ok_or("invalid physical search open")?;
        if open.len() != 5 {
            return Err("invalid physical search fields".into());
        }
        let (menu, token, input, limit, mask) = (
            open.get("menu").and_then(serde_json::Value::as_u64),
            open.get("token").and_then(serde_json::Value::as_u64),
            open.get("input").and_then(serde_json::Value::as_str),
            open.get("limit").and_then(serde_json::Value::as_u64),
            open.get("slots").and_then(serde_json::Value::as_u64),
        );
        let (Some(menu), Some(token), Some(input), Some(limit), Some(mask)) =
            (menu, token, input, limit, mask)
        else {
            return Err("invalid physical search fields".into());
        };
        let menu = u8::try_from(menu).map_err(|_| "invalid physical search menu")?;
        let limit = u16::try_from(limit).map_err(|_| "invalid physical search limit")?;
        let (Some(generation), Some(slots)) = (self.open_generation, self.chest_slots) else {
            return Ok(false);
        };
        if self.window != i32::from(menu) || token <= self.last_physical_search_token {
            return Ok(false);
        }
        if menu == 0 || mask == 0 || mask >> slots != 0 || !valid_physical_search_text(input, limit)
        {
            return Err("invalid physical search binding".into());
        }
        if self.physical_search.is_some() {
            return Err("physical search binding already exists for this generation".into());
        }
        self.last_physical_search_token = token;
        self.physical_search = Some(PhysicalSearch {
            menu: self.window,
            generation,
            token,
            limit,
            sequence: 0,
        });
        Ok(true)
    }

    pub fn physical_search_input(&mut self, text: &str) -> Result<Vec<u8>, String> {
        let generation = self
            .complete_menu_generation()
            .ok_or("no complete ordinary menu for physical search")?;
        let window = self.window;
        let search = self
            .physical_search
            .as_mut()
            .filter(|search| search.menu == window && search.generation == generation)
            .ok_or("no current physical search binding")?;
        if !valid_physical_search_text(text, search.limit) {
            return Err("invalid physical search text".into());
        }
        let sequence = search
            .sequence
            .checked_add(1)
            .ok_or("physical search sequence exhausted")?;
        search.sequence = sequence;
        let mut data = vec![1, 4];
        data.extend_from_slice(&search.token.to_be_bytes());
        data.extend_from_slice(&sequence.to_be_bytes());
        data.extend_from_slice(text.as_bytes());
        Ok(data)
    }

    pub fn menu_command(&self, command: &str) -> Result<String, String> {
        if self.window == 0 {
            return Err("no container is open".into());
        }
        if !command.contains("{menu}") {
            return Err("menu-cmd requires a {menu} placeholder".into());
        }
        Ok(command.replace("{menu}", &self.window.to_string()))
    }

    pub fn steering_item(&self) -> bool {
        self.inventory
            .holds(&pumpkin_data::item::Item::CARROT_ON_A_STICK)
    }

    pub fn observe(&mut self, kind: i32, mut payload: &[u8]) -> Result<(), String> {
        let inventory_payload = payload;
        match PacketId(kind) {
            p::OPEN_SCREEN | p::MOUNT_SCREEN_OPEN => {
                self.worn.replaced();
                self.physical_search = None;
                self.catalogue_insert = None;
                self.window = read_id(&mut payload)?.0;
                let menu_type = if PacketId(kind) == p::OPEN_SCREEN {
                    Some(read_id(&mut payload)?.0)
                } else {
                    None
                };
                self.stonecutter = menu_type == Some(WindowType::Stonecutter as i32);
                self.chest_slots = [
                    (WindowType::Generic9x1, 9),
                    (WindowType::Generic9x2, 18),
                    (WindowType::Generic9x3, 27),
                    (WindowType::Generic9x4, 36),
                    (WindowType::Generic9x5, 45),
                    (WindowType::Generic9x6, 54),
                ]
                .into_iter()
                .find_map(|(kind, slots)| (menu_type == Some(kind as i32)).then_some(slots));
                self.recipe_menu = menu_type == Some(WindowType::Crafting as i32)
                    || menu_type == Some(WindowType::Furnace as i32);
                self.recipe_probe = RecipeProbe::default();
                self.revisions.remove(&self.window);
                self.complete_generation = None;
                self.open_generation = if PacketId(kind) == p::OPEN_SCREEN && self.window > 0 {
                    self.menu_generation = self
                        .menu_generation
                        .checked_add(1)
                        .ok_or("inventory generation exhausted")?;
                    Some(self.menu_generation)
                } else {
                    None
                };
            }
            // Decode only when requested, so other scenarios can use arbitrary servers.
            p::UPDATE_RECIPES => self.recipe_inputs = payload.to_vec(),
            p::RECIPE_BOOK_ADD if self.recipe_probe.armed => {
                self.observe_recipe_display(payload)?;
            }
            p::CONTAINER_CLOSE => {
                let id = read_id(&mut payload)?.0;
                if self.window == id {
                    self.worn.closed(id);
                    self.physical_search = None;
                    self.catalogue_insert = None;
                    self.window = 0;
                    self.chest_slots = None;
                    self.open_generation = None;
                    self.complete_generation = None;
                    self.recipe_menu = false;
                    self.recipe_probe = RecipeProbe::default();
                }
                self.revisions.remove(&id);
            }
            p::CONTAINER_SET_CONTENT | p::CONTAINER_SET_SLOT => {
                let id = payload
                    .get_container_id(&CURRENT_MC_VERSION)
                    .map_err(|e| e.to_string())?;
                if PacketId(kind) == p::CONTAINER_SET_CONTENT
                    && id.0 == self.window
                    && self.open_generation.is_some()
                {
                    // A replacement frame must establish its own completeness;
                    // an older valid frame cannot certify malformed new contents.
                    self.complete_generation = None;
                }
                self.revisions.insert(id.0, read_id(&mut payload)?);
            }
            p::RESPAWN => {
                self.worn = worn_cargo::Session::default();
                self.physical_search = None;
                self.catalogue_insert = None;
                self.window = 0;
                self.chest_slots = None;
                self.recipe_menu = false;
                self.recipe_probe = RecipeProbe::default();
                self.revisions.clear();
                self.inventory_error = None;
                self.open_generation = None;
                self.complete_generation = None;
                self.marked_generation = None;
            }
            _ => {}
        }
        match self.inventory.observe(kind, inventory_payload, self.window) {
            Ok(true) => self.complete_generation = self.open_generation,
            Ok(false) => {}
            Err(error) => self.inventory_error = Some(error.to_string()),
        }
        Ok(())
    }

    fn complete_menu_generation(&self) -> Option<u64> {
        let opened = self.open_generation?;
        (self.window > 0
            && self.complete_generation == Some(opened)
            && self.revisions.contains_key(&self.window)
            && self.inventory_error.is_none())
        .then_some(opened)
    }

    /// Mark an observed ordinary `OPEN_SCREEN` plus its complete contents. This
    /// is a local observation only: no packet is sent and no revision guessed.
    pub fn mark_menu(&mut self) -> Result<String, String> {
        let generation = self
            .complete_menu_generation()
            .ok_or("no complete ordinary menu to mark")?;
        self.marked_generation = Some(generation);
        Ok(format!("window {} generation {generation}", self.window))
    }

    /// Mark the latest observed ordinary-open generation while locally
    /// closed. This is not evidence of a server close or a new frame:
    /// `menu-after` still requires a later actual `OPEN_SCREEN` and contents.
    pub fn mark_closed_menu(&mut self) -> Result<String, String> {
        if self.window != 0 || self.inventory_error.is_some() || !self.worn.can_click(0) {
            return Err("ordinary menu must be locally closed and decoded before marking".into());
        }
        self.marked_generation = Some(self.menu_generation);
        Ok(format!("closed generation {}", self.menu_generation))
    }

    pub fn check_inventory(&self, args: &str) -> Result<String, String> {
        if let Some(error) = &self.inventory_error {
            return Err(format!("could not decode inventory: {error}"));
        }
        if args.split_whitespace().nth(4) == Some("container-wire") {
            let slots = self
                .chest_slots
                .filter(|_| self.complete_menu_generation().is_some())
                .ok_or("waiting for a complete current ordinary chest menu")?;
            return self
                .inventory
                .check_container_wire(args, self.window, slots);
        }
        if let Some(slots) = args.strip_prefix("menu-after ") {
            let marked = self.marked_generation.ok_or("no menu generation marked")?;
            let current = self
                .complete_menu_generation()
                .filter(|generation| *generation > marked)
                .ok_or("waiting for a newer ordinary menu and its complete contents")?;
            let checked = self
                .inventory
                .check(&format!("menu {slots}"), self.window)?;
            return Ok(format!(
                "{checked} after generation {marked}: window {} generation {current}",
                self.window
            ));
        }
        if args == "physical-search" {
            let generation = self
                .complete_menu_generation()
                .ok_or("waiting for a complete ordinary menu")?;
            let search = self
                .physical_search
                .as_ref()
                .filter(|search| search.menu == self.window && search.generation == generation)
                .ok_or("waiting for the current physical search binding")?;
            return Ok(format!(
                "physical search menu {} generation {}",
                search.menu, search.generation
            ));
        }
        if let Some(id) = args.strip_prefix("item ") {
            return self
                .inventory
                .find_player_item(id, self.window)
                .map(|slot| format!("item {id} in slot {slot}"));
        }
        self.inventory.check(args, self.window)
    }

    fn click(&mut self, target: &str, button: &str) -> Result<SClickSlot, String> {
        if !self.worn.can_click(self.window) || !self.inventory.worn_ready(self.window) {
            return Err("worn cargo view is awaiting its real inventory frame or close".into());
        }
        if self.inventory.is_worn(self.window)
            && let Some(error) = &self.inventory_error
        {
            return Err(format!("could not decode actual worn inventory: {error}"));
        }
        let slot = if let Ok(slot) = target.parse::<i16>() {
            slot
        } else {
            if let Some(error) = &self.inventory_error {
                return Err(format!("could not decode inventory: {error}"));
            }
            self.inventory.find_player_item(target, self.window)?
        };
        if (slot < 0 && (slot != -999 || !matches!(button, "left" | "right")))
            || (self.inventory.is_worn(self.window) && slot >= 73)
        {
            return Err("invalid inventory slot".into());
        }
        let (button, mode) = match button {
            "left" => (0, SlotActionType::Pickup),
            "right" => (1, SlotActionType::Pickup),
            "shift-left" => (0, SlotActionType::QuickMove),
            "shift-right" => (1, SlotActionType::QuickMove),
            "double" => (0, SlotActionType::PickupAll),
            "drop" => (0, SlotActionType::Throw),
            "drop-stack" => (1, SlotActionType::Throw),
            "swap-offhand" => (40, SlotActionType::Swap),
            swap if swap.starts_with("swap-") => {
                (hotbar_slot(&swap[5..])? as i8, SlotActionType::Swap)
            }
            _ => return Err(format!("invalid inventory button {button}")),
        };
        let revision = self
            .revisions
            .get(&self.window)
            .copied()
            .or((self.window == 0).then_some(VarInt(0)))
            .ok_or_else(|| format!("no inventory revision received for window {}", self.window))?;
        let packet = SClickSlot {
            sync_id: self.window.into(),
            revision,
            slot,
            button,
            mode,
            length_of_array: 0.into(),
            // Leave slot prediction to the server and predict an empty cursor.
            array_of_changed_slots: Vec::new(),
            carried_item: OptionalItemStackHash(None),
        };
        self.inventory.predict_empty_cursor();
        Ok(packet)
    }

    fn stonecut(&self, output: &str, count: &str) -> Result<SContainerButtonClick, String> {
        if self.window == 0 || !self.stonecutter {
            return Err("no stonecutter is open".into());
        }
        if self.recipe_inputs.is_empty() {
            return Err("server has not sent the Java recipe list".into());
        }
        let input = self.inventory.stonecutter_input()?;
        let count = count
            .parse::<u8>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("invalid result count")?;
        Ok(SContainerButtonClick {
            window_id: VarInt(self.window),
            button_id: crate::stonecutting::button(&self.recipe_inputs, input, output, count)
                .map_err(|e| e.to_string())?,
        })
    }

    fn arm_recipe_book(&mut self, kind: &str) -> Result<(), String> {
        let expected_type = match kind {
            "shapeless" => 0,
            "shaped" => 1,
            "furnace" => 2,
            "stonecutter" => 3,
            _ => return Err("unsupported recipe display probe type".into()),
        };
        if self.recipe_probe.armed || self.recipe_probe.display.is_some() {
            return Err("previous recipe receipt was not consumed".into());
        }
        if self.window == 0
            || !self.recipe_menu
            || self.inventory.is_worn(self.window)
            || self.inventory_error.is_some()
            || !self.revisions.contains_key(&self.window)
        {
            return Err("no observed ordinary crafting or furnace screen".into());
        }
        self.recipe_probe = RecipeProbe {
            window: self.window,
            armed: true,
            expected_type,
            display: None,
        };
        Ok(())
    }

    fn observe_recipe_display(&mut self, payload: &[u8]) -> Result<(), String> {
        self.recipe_probe.armed = false;
        if self.recipe_probe.window != self.window || !self.recipe_menu {
            return Err("recipe-book screen changed during observation".into());
        }
        let (display, display_type) = single_recipe_display(payload)?;
        if display_type != self.recipe_probe.expected_type {
            return Err(format!("unexpected recipe display type {display_type}"));
        }
        self.recipe_probe.display = Some(display);
        report_observed_recipe_display(display, display_type);
        Ok(())
    }

    fn place_observed_recipe(&mut self) -> Result<SPlaceRecipe, String> {
        let display = self
            .recipe_probe
            .display
            .take()
            .ok_or("no unconsumed observed recipe display")?;
        if self.recipe_probe.window != self.window
            || !self.recipe_menu
            || self.inventory.is_worn(self.window)
            || self.inventory_error.is_some()
            || !self.revisions.contains_key(&self.window)
        {
            return Err("recipe-book screen changed before placement".into());
        }
        Ok(SPlaceRecipe {
            container_id: i8::try_from(self.window).map_err(|_| "invalid recipe window")?,
            recipe_display_id: VarInt(display),
            use_max_items: false,
        })
    }

    /// Exercise the actual native `RecipeBook` packet with a real vanilla
    /// display index from the same protocol catalog as the current server.
    /// The bot does not synthesize a grid/result or credit any inventory.
    fn worn_recipe_book(&self, key: &str) -> Result<SPlaceRecipe, String> {
        use pumpkin_protocol::java::client::play::vanilla_crafting_displays;
        if self.window == 0
            || !self.inventory.is_worn(self.window)
            || !self.worn.can_click(self.window)
            || !self.inventory.worn_ready(self.window)
        {
            return Err("no fully observed negotiated worn cargo".into());
        }
        let display = vanilla_crafting_displays()
            .position(|(_, id)| id == key)
            .ok_or_else(|| format!("unknown vanilla crafting display {key}"))?;
        Ok(SPlaceRecipe {
            container_id: i8::try_from(self.window).map_err(|_| "invalid worn window")?,
            recipe_display_id: VarInt(
                i32::try_from(display).map_err(|_| "invalid recipe display")?,
            ),
            use_max_items: false,
        })
    }

    /// Real delayed base-screen close after a negotiated extension. This
    /// harness diagnostic does not mutate local state or synthesize a reply.
    fn stale_worn_base_close(&self) -> Result<SCloseContainer, String> {
        if self.window == 0
            || !self.inventory.is_worn(self.window)
            || !self.worn.can_click(self.window)
            || !self.inventory.worn_ready(self.window)
        {
            return Err("no fully observed negotiated worn cargo".into());
        }
        Ok(SCloseContainer {
            window_id: VarInt(0),
        })
    }

    /// A real stale native revision on the acknowledged 73-slot window.
    /// This harness-only packet intentionally predicts nothing and leaves
    /// the locally observed payer untouched until the native reply.
    fn stale_worn_pickup(&self, target: &str) -> Result<SClickSlot, String> {
        if self.window == 0
            || !self.inventory.is_worn(self.window)
            || !self.worn.can_click(self.window)
            || !self.inventory.worn_ready(self.window)
        {
            return Err("no fully observed negotiated worn cargo".into());
        }
        let slot = target
            .parse::<i16>()
            .ok()
            .filter(|slot| (0..73).contains(slot))
            .ok_or("invalid worn-cargo diagnostic slot")?;
        let revision = self
            .revisions
            .get(&self.window)
            .copied()
            .ok_or("no real worn-cargo revision")?;
        Ok(SClickSlot {
            sync_id: self.window.into(),
            revision: VarInt(revision.0.wrapping_sub(1) & 32767),
            slot,
            button: 0,
            mode: SlotActionType::Pickup,
            length_of_array: 0.into(),
            array_of_changed_slots: Vec::new(),
            carried_item: OptionalItemStackHash(None),
        })
    }

    fn close(&mut self) -> Result<SCloseContainer, String> {
        let id = self.window;
        if id == 0 {
            return Err("no container is open".into());
        }
        self.physical_search = None;
        self.catalogue_insert = None;
        self.window = 0;
        self.chest_slots = None;
        self.recipe_menu = false;
        self.recipe_probe = RecipeProbe::default();
        self.revisions.remove(&id);
        self.worn.closed(id);
        if !self.inventory.close_worn(id) {
            self.inventory.close_menu();
        }
        Ok(SCloseContainer {
            window_id: VarInt(id),
        })
    }
}

fn harness_inventory_verb(verb: &str) -> bool {
    matches!(
        verb,
        "worn-cargo-stale-base-close"
            | "worn-cargo-stale-pickup"
            | "worn-cargo-recipe-book"
            | "recipe-book-arm"
            | "recipe-book-place"
    )
}

pub fn harness_inventory_command(verb: &str, args: &str) -> bool {
    match verb {
        "worn-cargo-stale-base-close" | "recipe-book-place" => args.is_empty(),
        _ => harness_inventory_verb(verb),
    }
}

async fn harness_inventory_action(
    state: &Mutex<State>,
    writer: &Writer,
    verb: &str,
    parts: &[&str],
) -> Result<(), String> {
    match (verb, parts) {
        ("recipe-book-arm", [kind]) => state.lock().await.arm_recipe_book(kind),
        ("recipe-book-place", []) => {
            let packet = state.lock().await.place_observed_recipe()?;
            send(writer, &packet).await
        }
        ("worn-cargo-stale-base-close", []) => {
            let packet = state.lock().await.stale_worn_base_close()?;
            send(writer, &packet).await
        }
        ("worn-cargo-stale-pickup", [slot]) => {
            let packet = state.lock().await.stale_worn_pickup(slot)?;
            send(writer, &packet).await
        }
        ("worn-cargo-recipe-book", [key]) => {
            let packet = state.lock().await.worn_recipe_book(key)?;
            send(writer, &packet).await
        }
        _ => Err(format!("invalid {verb} arguments")),
    }
}

/// Wait for an observed inventory state, without predicting a server response.
/// Live servers may be several ticks behind the bot's command stream.
pub async fn perform(
    state: &Mutex<State>,
    player: &Mutex<Player>,
    writer: &Writer,
    verb: &str,
    args: &str,
) -> Result<(), String> {
    let parts = args.split_whitespace().collect::<Vec<_>>();
    match (verb, parts.as_slice()) {
        ("move", coords) => {
            let position = vector(coords)?;
            let mut writer = writer.lock().await;
            player.lock().await.reposition(position);
            send_framed_packet(
                &mut *writer,
                &SPlayerPosition {
                    position,
                    collision: 0,
                },
            )
            .await?;
            send_framed_packet(&mut *writer, &SClientTickEnd).await
        }
        ("look", [yaw, pitch]) => {
            let yaw = yaw.parse().map_err(|_| "invalid yaw")?;
            let pitch = pitch.parse().map_err(|_| "invalid pitch")?;
            look(player, writer, yaw, pitch).await
        }
        ("look-at", coords) => {
            let target = vector(coords)?;
            let (yaw, pitch) = player.lock().await.angles_to(target);
            look(player, writer, yaw, pitch).await
        }
        ("attack", [name, coords @ ..]) => {
            let anchor = vector(coords)?;
            let entity_id = player.lock().await.entities.target(name, anchor)?;
            send(writer, &SAttack { entity_id }).await
        }
        ("attack-current", [name, coords @ ..]) => attack_live(player, writer, name, coords).await,
        ("attack-dragon-part", [part, coords @ ..]) => {
            let part = part
                .parse::<i32>()
                .ok()
                .filter(|part| (1..=8).contains(part))
                .ok_or("expected a dragon part ID offset from 1 to 8")?;
            let anchor = vector(coords)?;
            let parent = player
                .lock()
                .await
                .entities
                .target("minecraft:ender_dragon", anchor)?;
            let entity_id = VarInt(parent.0.wrapping_add(part));
            send(writer, &SAttack { entity_id }).await
        }
        ("interact" | "use-entity", [name, x, y, z, hand, hit @ ..]) => {
            let anchor = vector(&[x, y, z])?;
            let offset = if hit.is_empty() {
                Vector3::default()
            } else {
                vector(hit)?
            };
            use_entity(
                player,
                writer,
                name,
                anchor,
                crate::hand(hand)?,
                verb == "use-entity",
                offset,
            )
            .await
        }
        ("use-display", coords) => use_display(player, writer, coords).await,
        ("inventory-click", [slot, button]) => {
            let mut writer = writer.lock().await;
            let packet = state.lock().await.click(slot, button)?;
            send_framed_packet(&mut *writer, &packet).await
        }
        ("hotbar", [slot]) => {
            let slot = hotbar_slot(slot)?;
            state.lock().await.inventory.select(slot);
            send(writer, &SSetHeldItem { slot }).await
        }
        ("stonecut", [output, count]) => {
            let packet = state.lock().await.stonecut(output, count)?;
            send(writer, &packet).await
        }
        ("inventory-close", []) => {
            let packet = state.lock().await.close()?;
            send(writer, &packet).await
        }
        (verb, _) if harness_inventory_verb(verb) => {
            harness_inventory_action(state, writer, verb, parts.as_slice()).await
        }
        ("respawn", []) => {
            send(
                writer,
                &SClientCommand::new(SClientCommand::PERFORM_RESPAWN.into()),
            )
            .await
        }
        _ => Err(format!("invalid {verb} arguments")),
    }
}

#[expect(clippy::print_stdout, reason = "scenario packet observation")]
async fn attack_live(
    player: &Mutex<Player>,
    writer: &Writer,
    name: &str,
    coords: &[&str],
) -> Result<(), String> {
    let position = vector(coords)?;
    let (entity_id, uuid, observed) = {
        let player = player.lock().await;
        player.entities.current_target(name, position)?
    };
    send(writer, &SAttack { entity_id }).await?;
    println!("[bot] attack-current sent {name} {uuid} at {observed:?}");
    Ok(())
}

async fn look(player: &Mutex<Player>, writer: &Writer, yaw: f32, pitch: f32) -> Result<(), String> {
    if !yaw.is_finite() || !(-90.0..=90.0).contains(&pitch) {
        return Err("look requires finite yaw and pitch from -90 to 90".into());
    }
    let mut writer = writer.lock().await;
    let (ground, horizontal_collision) = player.lock().await.look(yaw, pitch);
    send_framed_packet(
        &mut *writer,
        &SPlayerRotation {
            yaw,
            pitch,
            ground,
            horizontal_collision,
        },
    )
    .await?;
    send_framed_packet(&mut *writer, &SClientTickEnd).await
}

async fn use_display(
    player: &Mutex<Player>,
    writer: &Writer,
    parts: &[&str],
) -> Result<(), String> {
    let id = {
        let player = player.lock().await;
        match parts {
            [x, y, z, mode @ ("offset" | "local"), dx, dy, dz] => {
                player.entities.target_display_offset(
                    vector(&[*x, *y, *z])?,
                    vector(&[*dx, *dy, *dz])?,
                    *mode == "local",
                )?
            }
            [coords @ .., state] if parts.len() == 4 => player.entities.target_state(
                "minecraft:block_display",
                vector(coords)?,
                Some(*state),
            )?,
            _ => player
                .entities
                .target_state("minecraft:block_display", vector(parts)?, None)?,
        }
    };
    send(
        writer,
        &SCustomPayload {
            channel: "moddedmc:player_actions",
            data: &[1, 0],
        },
    )
    .await?;
    send(
        writer,
        &SCustomPayload {
            channel: "moddedmc:block_display_use",
            data: &id.0.to_be_bytes(),
        },
    )
    .await
}

async fn use_entity(
    player: &Mutex<Player>,
    writer: &Writer,
    name: &str,
    anchor: Vector3<f64>,
    hand: VarInt,
    nearby: bool,
    offset: Vector3<f64>,
) -> Result<(), String> {
    let (entity_id, sneaking) = {
        let player = player.lock().await;
        let id = if nearby {
            player.entities.nearby_target(name, anchor)?
        } else {
            player.entities.target(name, anchor)?
        };
        (id, player.controls.shift_pressed())
    };
    send(
        writer,
        &SInteract {
            entity_id,
            r#type: VarInt(ActionType::InteractAt as i32),
            target_position: Some(offset),
            hand: Some(hand),
            sneaking,
        },
    )
    .await
}

fn hotbar_slot(value: &str) -> Result<i16, String> {
    value
        .parse::<i16>()
        .ok()
        .filter(|slot| (0..=8).contains(slot))
        .ok_or_else(|| format!("invalid hotbar slot {value}"))
}

#[expect(
    clippy::print_stdout,
    reason = "the harness reports the actual recipe receipt to the scenario runner"
)]
fn report_observed_recipe_display(display: i32, display_type: i32) {
    println!("[bot] observed incremental recipe display {display} type {display_type}");
}

/// The wire packet has count, display ID/entry, then a replace flag.
/// This probe reads the actual single incremental display ID and kind; it does
/// not decode or predict the recipe's ingredients, result, or server action.
fn single_recipe_display(mut payload: &[u8]) -> Result<(i32, i32), String> {
    if read_id(&mut payload)?.0 != 1 {
        return Err("expected one incremental recipe-book entry".into());
    }
    let display = read_id(&mut payload)?.0;
    let display_type = read_id(&mut payload)?.0;
    if display < 0
        || !(0..=3).contains(&display_type)
        || payload.len() < 3
        || payload.last() != Some(&0)
    {
        return Err("invalid incremental recipe display receipt".into());
    }
    Ok((display, display_type))
}

fn read_id(payload: &mut &[u8]) -> Result<VarInt, String> {
    payload.get_var_int().map_err(|e| e.to_string())
}

fn vector(parts: &[&str]) -> Result<Vector3<f64>, String> {
    let [x, y, z] = parts else {
        return Err("expected three coordinates".into());
    };
    let coordinate = |text: &str| {
        text.parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("invalid coordinate {text}"))
    };
    Ok(Vector3::new(coordinate(x)?, coordinate(y)?, coordinate(z)?))
}

#[cfg(test)]
mod menu_observation_tests {
    use super::*;

    fn open(state: &mut State, id: u8) -> Result<(), String> {
        // OPEN_SCREEN carries the window and registered type as VarInts.
        // State observes those actual packet fields, not a predicted view.
        let kind = u8::try_from(WindowType::Generic9x6 as i32).map_err(|e| e.to_string())?;
        state.observe(p::OPEN_SCREEN.0, &[id, kind])
    }

    fn contents(id: u8, slots: u8) -> Vec<u8> {
        // Current small container id, revision, length, then empty real stack
        // VarInts and one cursor. No invented content on the observer path.
        let mut frame = vec![id, 0, slots];
        frame.resize(3 + usize::from(slots) + 1, 0);
        frame
    }

    #[test]
    fn container_wire_requires_complete_current_chest_and_actual_changed_payload()
    -> Result<(), String> {
        use std::borrow::Cow;

        use pumpkin_data::{data_component_impl::ContainerImpl, item::Item, item_stack::ItemStack};
        use pumpkin_protocol::codec::item_stack_seralizer::ItemStackSerializer;

        fn carrier(count: u8) -> Result<Vec<u8>, String> {
            let mut stack = ItemStack::new(1, &Item::BLUE_SHULKER_BOX);
            let items = if count > 0 {
                vec![(0, ItemStack::new(count, &Item::OAK_LOG))]
            } else {
                Vec::new()
            };
            stack.set_data_component(ContainerImpl { items });
            let mut raw = Vec::new();
            ItemStackSerializer(Cow::Owned(stack))
                .write_with_version(&mut raw, &CURRENT_MC_VERSION)
                .map_err(|e| e.to_string())?;
            Ok(raw)
        }

        fn cradle(contents: &[u8], id: u8) -> Vec<u8> {
            let mut frame = vec![id, 0, 63];
            for slot in 0..63 {
                if slot == 3 || slot == 54 {
                    frame.extend_from_slice(contents);
                } else {
                    frame.push(0);
                }
            }
            frame.push(0);
            frame
        }

        let mut state = State::default();
        let chest = u8::try_from(WindowType::Generic9x3 as i32).map_err(|e| e.to_string())?;
        let expected = "slot 3 minecraft:blue_shulker_box 1 container-wire 0 minecraft:oak_log 8";
        assert!(state.check_inventory(expected).is_err());
        state.observe(p::OPEN_SCREEN.0, &[7, chest])?;
        assert!(state.check_inventory(expected).is_err());
        state.observe(p::CONTAINER_SET_CONTENT.0, &cradle(&carrier(0)?, 7))?;
        assert!(state.check_inventory(expected).is_err());

        let mut foreign = vec![8, 1, 0, 3];
        foreign.extend_from_slice(&carrier(8)?);
        state.observe(p::CONTAINER_SET_SLOT.0, &foreign)?;
        assert!(state.check_inventory(expected).is_err());

        let mut changed = vec![7, 1, 0, 3];
        changed.extend_from_slice(&carrier(8)?);
        state.observe(p::CONTAINER_SET_SLOT.0, &changed)?;
        assert_eq!(
            state.check_inventory(expected)?,
            "slot 3 blue_shulker_box 1 container-wire 0 oak_log 8"
        );
        let mut malformed_slot = changed.clone();
        malformed_slot.push(0);
        state.observe(p::CONTAINER_SET_SLOT.0, &malformed_slot)?;
        assert!(state.check_inventory(expected).is_err());
        // The older outer-only observer retains its original meaning.
        assert!(
            state
                .check_inventory("slot 3 minecraft:blue_shulker_box 1")
                .is_ok()
        );
        state.observe(p::CONTAINER_SET_SLOT.0, &changed)?;
        assert!(state.check_inventory(expected).is_ok());
        let mut player_slot = vec![7, 2, 0, 54];
        player_slot.extend_from_slice(&carrier(8)?);
        state.observe(p::CONTAINER_SET_SLOT.0, &player_slot)?;
        for wrong in [
            "slot 3 minecraft:blue_shulker_box 1 container-wire 1 minecraft:oak_log 8",
            "slot 3 minecraft:blue_shulker_box 1 container-wire 0 minecraft:birch_log 8",
            "slot 3 minecraft:blue_shulker_box 1 container-wire 0 minecraft:oak_log 9",
            "slot 3 minecraft:blue_shulker_box 1 container-wire 0 minecraft:oak_log 0",
            "slot 3 minecraft:blue_shulker_box 2 container-wire 0 minecraft:oak_log 8",
            "slot 3 minecraft:shulker_box 1 container-wire 0 minecraft:oak_log 8",
            "slot 54 minecraft:blue_shulker_box 1 container-wire 0 minecraft:oak_log 8",
        ] {
            assert!(state.check_inventory(wrong).is_err());
        }

        // Actual same id with new OPEN_SCREEN cannot retain the previous payload.
        state.observe(p::OPEN_SCREEN.0, &[7, chest])?;
        assert!(state.check_inventory(expected).is_err());
        state.observe(p::CONTAINER_SET_CONTENT.0, &cradle(&carrier(8)?, 7))?;
        assert!(state.check_inventory(expected).is_ok());
        let mut trailing = cradle(&carrier(8)?, 7);
        trailing.push(0);
        state.observe(p::CONTAINER_SET_CONTENT.0, &trailing)?;
        assert!(state.check_inventory(expected).is_err());

        // A different ordinary window type cannot claim chest slot ownership
        // merely by sending a same-size contents frame.
        let other = u8::try_from(WindowType::Hopper as i32).map_err(|e| e.to_string())?;
        state.observe(p::OPEN_SCREEN.0, &[8, other])?;
        state.observe(p::CONTAINER_SET_CONTENT.0, &cradle(&carrier(8)?, 8))?;
        assert!(state.check_inventory(expected).is_err());
        state.observe(p::CONTAINER_CLOSE.0, &[8])?;
        assert!(state.check_inventory(expected).is_err());
        Ok(())
    }

    #[test]
    fn menu_after_requires_a_new_open_and_exact_complete_current_contents() -> Result<(), String> {
        let mut state = State::default();
        assert!(state.mark_menu().is_err());
        assert!(state.check_inventory("menu-after 90").is_err());
        open(&mut state, 7)?;
        assert!(state.mark_menu().is_err());
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(7, 90))?;
        assert_eq!(state.mark_menu()?, "window 7 generation 1");
        assert!(state.check_inventory("menu-after 90").is_err());
        // Another full update of the same menu is not another OPEN_SCREEN.
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(7, 90))?;
        assert!(state.check_inventory("menu-after 90").is_err());
        open(&mut state, 7)?;
        assert!(state.check_inventory("menu-after 90").is_err());
        // An older/different window and the player inventory cannot satisfy it.
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(8, 90))?;
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(0, 46))?;
        assert!(state.check_inventory("menu-after 90").is_err());
        state.observe(p::CONTAINER_SET_SLOT.0, &[7, 1, 0, 49, 0])?;
        assert!(state.check_inventory("menu-after 90").is_err());
        // A reused numeric ID is fine only after an actual new open plus frame.
        let mut trailing = contents(7, 90);
        trailing.push(0);
        state.observe(p::CONTAINER_SET_CONTENT.0, &trailing)?;
        assert!(state.check_inventory("menu-after 90").is_err());
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(7, 90))?;
        assert_eq!(
            state.check_inventory("menu-after 90")?,
            "menu 90 after generation 1: window 7 generation 2"
        );
        assert!(state.check_inventory("menu-after 72").is_err());
        // A malformed replacement after a valid new frame must revoke that
        // frame's marker readiness until exact complete contents arrive again.
        state.observe(p::CONTAINER_SET_CONTENT.0, &trailing)?;
        assert!(state.check_inventory("menu-after 90").is_err());
        assert!(state.mark_menu().is_err());
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(7, 90))?;
        assert!(state.check_inventory("menu-after 90").is_ok());
        assert_eq!(state.mark_menu()?, "window 7 generation 2");
        assert!(state.check_inventory("menu-after 90").is_err());
        state.observe(p::CONTAINER_CLOSE.0, &[7])?;
        assert!(state.mark_menu().is_err());
        open(&mut state, 8)?;
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(8, 90))?;
        assert!(state.check_inventory("menu-after 90").is_ok());
        state.observe(p::RESPAWN.0, &[])?;
        assert!(state.check_inventory("menu-after 90").is_err());
        Ok(())
    }

    #[test]
    fn physical_search_requires_real_current_menu_token_and_bounded_text() -> Result<(), String> {
        let mut state = State::default();
        let binding = |menu: u8, token: u64, limit: u16, mask: u64| {
            let body = format!(
                r#"{{"menu":{menu},"token":{token},"input":"","limit":{limit},"slots":{mask}}}"#
            );
            let mut data = vec![1, 26];
            data.extend_from_slice(body.as_bytes());
            data
        };
        assert!(!state.observe_physical_search(&binding(7, 15, 8, 1))?);
        open(&mut state, 7)?;
        assert!(!state.observe_physical_search(&binding(8, 16, 8, 1))?);
        assert!(
            state
                .observe_physical_search(&binding(7, 16, 0, 1))
                .is_err()
        );
        assert!(
            state
                .observe_physical_search(&binding(7, 16, 8, 0))
                .is_err()
        );
        assert!(
            state
                .observe_physical_search(&binding(7, 16, 8, 1 << 54))
                .is_err()
        );
        assert!(state.observe_physical_search(&binding(7, 16, 8, 1))?);
        assert!(state.physical_search_input("Gem B").is_err());
        assert!(state.check_inventory("physical-search").is_err());
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(7, 90))?;
        assert_eq!(
            state.check_inventory("physical-search")?,
            "physical search menu 7 generation 1"
        );
        let mut expected = vec![1, 4];
        expected.extend_from_slice(&16u64.to_be_bytes());
        expected.extend_from_slice(&1u32.to_be_bytes());
        expected.extend_from_slice(b"Gem B");
        assert_eq!(state.physical_search_input("Gem B")?, expected);
        assert!(!state.observe_physical_search(&binding(7, 16, 8, 1))?);
        assert!(state.physical_search_input("123456789").is_err());
        assert!(state.physical_search_input("bad\n").is_err());
        let mut expected = vec![1, 4];
        expected.extend_from_slice(&16u64.to_be_bytes());
        expected.extend_from_slice(&2u32.to_be_bytes());
        assert_eq!(state.physical_search_input("")?, expected);
        open(&mut state, 7)?;
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(7, 90))?;
        assert!(!state.observe_physical_search(&binding(7, 16, 8, 1))?);
        assert!(state.physical_search_input("Gem B").is_err());
        assert!(state.check_inventory("physical-search").is_err());
        assert!(state.observe_physical_search(&binding(7, 17, 8, 1))?);
        state.observe(p::CONTAINER_CLOSE.0, &[7])?;
        assert!(state.physical_search_input("Gem B").is_err());
        Ok(())
    }

    #[test]
    fn catalogue_insert_requires_exact_search_grant_and_actual_occupied_cursor()
    -> Result<(), String> {
        use pumpkin_data::{item::Item, item_stack::ItemStack};
        use pumpkin_protocol::codec::item_stack_seralizer::ItemStackSerializer;
        use std::borrow::Cow;

        let search = |menu: u8, token: u64| {
            let mut data = vec![1, 5];
            data.extend_from_slice(
                format!(r#"{{"menu":{menu},"token":{token},"input":"","limit":16}}"#).as_bytes(),
            );
            data
        };
        let grant = |menu: u8, search: u64, token: u64, rows: u64| {
            let mut data = vec![1, 15, menu];
            data.extend_from_slice(&search.to_be_bytes());
            data.extend_from_slice(&token.to_be_bytes());
            data.extend_from_slice(&rows.to_be_bytes());
            data
        };
        let mut state = State::default();
        assert!(!state.observe_catalogue_insert(&search(7, 10))?);
        state.enable_catalogue_insert()?;
        open(&mut state, 7)?;
        assert!(state.enable_catalogue_insert().is_err());
        assert!(!state.observe_catalogue_insert(&grant(7, 10, 11, 1))?);
        assert!(!state.observe_catalogue_insert(&search(8, 10))?);
        let mut duplicate = vec![1, 5];
        duplicate.extend_from_slice(br#"{"menu":7,"token":9,"token":10,"input":"","limit":16}"#);
        assert!(state.observe_catalogue_insert(&duplicate).is_err());
        assert!(!state.observe_catalogue_insert(&search(7, 10))?);
        assert!(!state.observe_catalogue_insert(&grant(7, 9, 11, 1))?);
        assert!(
            state
                .observe_catalogue_insert(&grant(7, 10, 11, 0))
                .is_err()
        );
        assert!(
            state
                .observe_catalogue_insert(&grant(7, 10, 11, 1 << 54))
                .is_err()
        );
        assert!(state.observe_catalogue_insert(&grant(7, 10, 11, 1 << 3))?);
        assert!(state.catalogue_insert_input("3 entire").is_err());
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(7, 63))?;
        assert!(state.catalogue_insert_input("3 entire").is_err());
        let mut cursor = Vec::new();
        ItemStackSerializer(Cow::Owned(ItemStack::new(1, &Item::WATER_BUCKET)))
            .write_with_version(&mut cursor, &CURRENT_MC_VERSION)
            .map_err(|e| e.to_string())?;
        state.observe(p::SET_CURSOR_ITEM.0, &cursor)?;
        assert!(state.catalogue_insert_input("3 entire").is_err());
        let mut frame = contents(7, 90);
        frame[1] = 9;
        state.observe(p::CONTAINER_SET_CONTENT.0, &frame)?;
        assert!(state.catalogue_insert_input("3 entire").is_err());
        let mut malformed = cursor.clone();
        malformed.push(0);
        state.observe(p::SET_CURSOR_ITEM.0, &malformed)?;
        assert!(state.catalogue_insert_input("3 entire").is_err());
        state.observe(p::SET_CURSOR_ITEM.0, &cursor)?;
        assert!(state.catalogue_insert_input("4 entire").is_err());
        assert!(state.catalogue_insert_input("3 wrong").is_err());
        let mut expected = vec![1, 16];
        expected.extend_from_slice(&11u64.to_be_bytes());
        expected.extend_from_slice(&1u32.to_be_bytes());
        expected.extend_from_slice(&9u32.to_be_bytes());
        expected.extend_from_slice(&[3, 6]);
        assert_eq!(state.catalogue_insert_input("3 entire")?, expected);
        assert!(state.catalogue_insert_input("3 single").is_err());
        // The current slot packet carries a revision, but a trailing byte
        // must not authorize a new insertion even after a separate cursor ACK.
        state.observe(p::CONTAINER_SET_SLOT.0, &[7, 99, 0, 3, 0, 0])?;
        state.observe(p::SET_CURSOR_ITEM.0, &cursor)?;
        assert!(state.catalogue_insert_input("3 single").is_err());
        frame[1] = 10;
        state.observe(p::CONTAINER_SET_CONTENT.0, &frame)?;
        state.observe(p::SET_CURSOR_ITEM.0, &cursor)?;
        let mut expected = vec![1, 16];
        expected.extend_from_slice(&11u64.to_be_bytes());
        expected.extend_from_slice(&2u32.to_be_bytes());
        expected.extend_from_slice(&10u32.to_be_bytes());
        expected.extend_from_slice(&[3, 7]);
        assert_eq!(state.catalogue_insert_input("3 single")?, expected);
        state.observe(p::CONTAINER_CLOSE.0, &[7])?;
        open(&mut state, 7)?;
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(7, 90))?;
        assert!(!state.observe_catalogue_insert(&search(7, 10))?);
        assert!(!state.observe_catalogue_insert(&grant(7, 10, 11, 1 << 3))?);
        state.observe(p::SET_CURSOR_ITEM.0, &cursor)?;
        assert!(state.catalogue_insert_input("3 single").is_err());
        Ok(())
    }

    #[test]
    fn closed_marker_needs_new_ordinary_open_and_complete_frame() -> Result<(), String> {
        let mut state = State::default();
        assert!(state.mark_menu().is_err());
        assert_eq!(state.mark_closed_menu()?, "closed generation 0");
        assert!(state.check_inventory("menu-after 90").is_err());
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(0, 46))?;
        assert!(state.check_inventory("menu-after 90").is_err());

        open(&mut state, 7)?;
        assert!(state.mark_closed_menu().is_err());
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(8, 90))?;
        assert!(state.check_inventory("menu-after 90").is_err());
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(7, 63))?;
        assert_eq!(
            state.check_inventory("menu-after 63")?,
            "menu 63 after generation 0: window 7 generation 1"
        );
        assert!(state.check_inventory("menu-after 90").is_err());

        let closed = state.close()?;
        assert_eq!(closed.window_id.0, 7);
        assert!(state.mark_menu().is_err());
        assert_eq!(state.mark_closed_menu()?, "closed generation 1");
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(7, 63))?;
        assert!(state.check_inventory("menu-after 63").is_err());
        open(&mut state, 7)?;
        assert!(state.check_inventory("menu-after 90").is_err());
        state.observe(p::CONTAINER_SET_CONTENT.0, &contents(7, 90))?;
        assert_eq!(
            state.check_inventory("menu-after 90")?,
            "menu 90 after generation 1: window 7 generation 2"
        );

        state.observe(p::CONTAINER_CLOSE.0, &[7])?;
        let mut incomplete_base = contents(0, 46);
        incomplete_base.truncate(3);
        state.observe(p::CONTAINER_SET_CONTENT.0, &incomplete_base)?;
        assert!(state.mark_closed_menu().is_err());
        Ok(())
    }
}

#[cfg(test)]
mod recipe_probe_tests {
    use super::*;

    #[test]
    fn harness_inventory_dispatch_retains_empty_argument_guards() {
        for verb in ["recipe-book-place", "worn-cargo-stale-base-close"] {
            assert!(harness_inventory_command(verb, ""));
            assert!(!harness_inventory_command(verb, "unexpected"));
        }
        for verb in [
            "recipe-book-arm",
            "worn-cargo-stale-pickup",
            "worn-cargo-recipe-book",
        ] {
            assert!(harness_inventory_command(verb, "fixture"));
        }
        assert!(!harness_inventory_command("inventory-close", ""));
        assert!(!harness_inventory_command("unknown", ""));
    }

    #[test]
    fn observes_one_incremental_wire_id_and_rejects_full_or_multiple_entries() {
        // Header-only synthetic receipts: these are not valid full recipe displays.
        assert_eq!(single_recipe_display(&[1, 7, 3, 0, 0, 0]), Ok((7, 3)));
        assert!(single_recipe_display(&[2, 7, 3, 0, 0, 0]).is_err());
        assert!(single_recipe_display(&[1, 7, 3, 0, 0, 1]).is_err());
        assert!(single_recipe_display(&[1, 7, 3, 0]).is_err());
        assert!(single_recipe_display(&[1, 7, 4, 0, 0, 0]).is_err());
        assert!(single_recipe_display(&[1, 255, 255, 255, 255, 15, 0, 0, 0, 0]).is_err());
    }

    #[test]
    fn recipe_probe_is_single_use_and_bound_to_the_observed_window() -> Result<(), String> {
        let mut state = State {
            window: 4,
            recipe_menu: true,
            ..Default::default()
        };
        state.revisions.insert(4, VarInt(1));
        state.arm_recipe_book("shapeless")?;
        assert!(state.arm_recipe_book("stonecutter").is_err());
        assert!(state.observe_recipe_display(&[1, 7, 3, 0, 0, 0]).is_err());
        state.arm_recipe_book("shapeless")?;
        state.observe_recipe_display(&[1, 7, 0, 0, 0, 0])?;
        assert!(state.arm_recipe_book("furnace").is_err());
        let packet = state.place_observed_recipe()?;
        assert_eq!(packet.container_id, 4);
        assert_eq!(packet.recipe_display_id.0, 7);
        assert!(!packet.use_max_items);
        assert!(state.place_observed_recipe().is_err());

        state.arm_recipe_book("shapeless")?;
        state.observe_recipe_display(&[1, 9, 0, 0, 0, 0])?;
        state.window = 5;
        assert!(state.place_observed_recipe().is_err());
        Ok(())
    }
}
