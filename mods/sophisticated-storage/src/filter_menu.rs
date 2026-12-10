use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::World,
    inventory_menu::{self, Access, Control, ManagedSlots, Validity},
    tags,
};

use crate::{
    API, MENU, View, auto_cooking, compacting, cooking,
    double_chests::Container,
    feeding, filters, hopper_menu, hopper_upgrades,
    inventory::{Compound, decode_stack},
    limited::Direction,
    magnets, open_view,
    pages::{Page, control_stack},
    stack_upgrades, tanks, voiding, xp_pump,
};

const MENU_FLAG: u64 = 1 << 63;
const ROWS: usize = 5;
const SLOTS: usize = ROWS * 9;
const FIRST_TAG: usize = 18;
const TAGS_PER_PAGE: usize = 18;
const RETURN: usize = 36;
const PREVIOUS_FILTER: usize = 37;
const NEXT_FILTER: usize = 38;
const MODE: usize = 39;
const DIRECTION: usize = 40;
const ENABLED: usize = 41;
const PRIMARY: usize = 42;
const COMPONENTS: usize = 43;
const DURABILITY: usize = 44;
const TAG_MODE: usize = 16;
const NEXT_TAG_PAGE: usize = 17;
const TAG_SAMPLE: usize = 0;
const GUI: usize = 45;
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<u64, Session>>> = LazyLock::new(Mutex::default);

#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    Filter,
    Compacting,
    Hopper,
    Void,
    Magnet,
    Pickup,
    XpPump,
    Feeding,
    CookingInput,
    CookingFuel,
}

impl Kind {
    fn decode(kind: u8) -> Option<Self> {
        match kind {
            0 => Some(Self::Filter),
            1 => Some(Self::Compacting),
            2 => Some(Self::Hopper),
            3 => Some(Self::Void),
            4 => Some(Self::Magnet),
            5 => Some(Self::Pickup),
            6 => Some(Self::XpPump),
            7 => Some(Self::Feeding),
            8 => Some(Self::CookingInput),
            9 => Some(Self::CookingFuel),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Editor {
    view: View,
    upgrade: u8,
    kind: Kind,
    id: u64,
}

/// The tag selection sample is temporary menu state, not an upgrade component.
/// A private managed view prevents one player's sample from appearing in another's menu.
#[derive(Clone)]
struct Session {
    editor: Editor,
    world: usize,
    owner: String,
    opened: bool,
    sample: Option<Compound>,
    tag_page: usize,
    sample_slots: usize,
    hopper_sample_slots: [usize; 2],
}

impl Session {
    fn matches(&self, world: World<'_>, player: &Player<'_>) -> bool {
        self.world == world.id() && self.owner == player.name()
    }

    fn tags(&self, settings: &Compound) -> Vec<String> {
        candidate_tags(settings, self.sample.as_ref())
    }

    fn count(&self, upgrade: &Compound) -> Option<usize> {
        Some(
            self.sample_slots
                .max(self.editor.filter_count(Some(upgrade))?),
        )
    }

    fn hopper_counts(&self, upgrade: &Compound, hopper: hopper_upgrades::Hopper) -> [usize; 2] {
        let counts = hopper_menu::sample_counts(hopper, filters::settings(upgrade));
        std::array::from_fn(|index| counts[index].max(self.hopper_sample_slots[index]))
    }

    fn clamp_page(&mut self, upgrades: &[Option<Compound>]) {
        let pages = upgrades
            .get(usize::from(self.editor.upgrade))
            .and_then(Option::as_ref)
            .and_then(|upgrade| self.editor.settings(upgrade))
            .filter(|settings| filters::string(settings, "primary_match", "item") == "tags")
            .map_or(0, |settings| {
                self.tags(settings).len().div_ceil(TAGS_PER_PAGE)
            });
        self.tag_page = self.tag_page.min(pages.saturating_sub(1));
    }
}

impl Editor {
    fn cooking_filter(self) -> Option<bool> {
        match self.kind {
            Kind::CookingInput => Some(false),
            Kind::CookingFuel => Some(true),
            _ => None,
        }
    }

    fn settings(self, upgrade: &Compound) -> Option<&Compound> {
        if let Some(fuel) = self.cooking_filter() {
            Some(auto_cooking::settings(upgrade, fuel))
        } else {
            filters::settings(upgrade)
        }
    }

    fn settings_mut(self, upgrade: &mut Compound) -> Option<&mut Compound> {
        if let Some(fuel) = self.cooking_filter() {
            auto_cooking::settings_mut(upgrade, fuel)
        } else {
            filters::settings_mut(upgrade)
        }
    }

    fn contents_filter(self) -> bool {
        matches!(self.kind, Kind::Filter | Kind::Magnet | Kind::Pickup)
    }

    fn tank_magnet(self) -> bool {
        self.kind == Kind::Magnet && self.view.page == u8::MAX
    }

    fn filter_count(self, upgrade: Option<&Compound>) -> Option<usize> {
        if let Some(fuel) = self.cooking_filter() {
            return auto_cooking::slots(upgrade?, fuel);
        }
        capacity(upgrade).map(|count| if self.tank_magnet() { 0 } else { count })
    }

    fn advanced(self, upgrade: &Compound) -> bool {
        if let Some(fuel) = self.cooking_filter() {
            return !fuel;
        }
        !self.tank_magnet() && filters::item_id(upgrade).is_some_and(filters::advanced)
    }

    fn encode(self) -> [u8; View::CONTEXT_LEN + 10] {
        let mut context = [0; View::CONTEXT_LEN + 10];
        context[..View::CONTEXT_LEN].copy_from_slice(&self.view.encode());
        context[View::CONTEXT_LEN] = self.upgrade;
        context[View::CONTEXT_LEN + 1] = self.kind as u8;
        context[View::CONTEXT_LEN + 2..].copy_from_slice(&self.id.to_le_bytes());
        context
    }

    fn decode(context: &[u8]) -> Option<Self> {
        let (view, tail) = context.split_at_checked(View::CONTEXT_LEN)?;
        let &[upgrade, kind, ref id @ ..] = tail else {
            return None;
        };
        Some(Self {
            view: View::decode(view)?,
            upgrade,
            kind: Kind::decode(kind)?,
            id: u64::from_le_bytes(id.try_into().ok()?),
        })
    }

    fn slots(self) -> usize {
        SLOTS
            + if matches!(
                self.kind,
                Kind::Compacting | Kind::Void | Kind::Magnet | Kind::Feeding
            ) {
                9
            } else {
                0
            }
    }

    fn inventory(self) -> u64 {
        MENU_FLAG | self.id
    }
}

pub(crate) fn is_editor(inventory: u64) -> bool {
    inventory & MENU_FLAG != 0
}

pub(crate) fn valid_menu(event: &Validity<'_>) -> bool {
    let Some(editor) = Editor::decode(event.context) else {
        return false;
    };
    editor.inventory() == event.inventory
        && SESSIONS.lock().is_ok_and(|sessions| {
            sessions.get(&event.inventory).is_some_and(|session| {
                session.editor == editor && session.matches(event.world, &event.player)
            })
        })
        && editor.view.reachable(&event.player)
        && load(event.world, editor).is_some()
}

pub(crate) fn open_from_storage(
    world: World<'_>,
    player: &Player<'_>,
    container: &Container,
    page: Page,
) {
    let open_editor = || {
        let inventory = container.inventory()?;
        let upgrades = stack_upgrades::read_slots(inventory.entity_data(), page.upgrade_slots())?;
        let index = upgrades
            .iter()
            .position(|item| capacity(item.as_ref()).is_some())?;
        let editor = Editor {
            view: container.view(page),
            upgrade: index as u8,
            kind: kind(upgrades[index].as_ref()),
            id: 0,
        };
        Some(open(world, player, editor, &upgrades))
    };
    if open_editor() != Some(true) {
        player.action_bar("Install an upgrade with configurable settings.");
    }
}

pub(crate) fn open_cooking_filter(
    world: World<'_>,
    player: &Player<'_>,
    view: View,
    upgrade: u8,
    fuel: bool,
    upgrades: &[Option<Compound>],
) -> bool {
    if !upgrades
        .get(usize::from(upgrade))
        .and_then(Option::as_ref)
        .is_some_and(cooking::automatic)
    {
        return false;
    }
    open(
        world,
        player,
        Editor {
            view,
            upgrade,
            kind: if fuel {
                Kind::CookingFuel
            } else {
                Kind::CookingInput
            },
            id: 0,
        },
        upgrades,
    )
}

pub(crate) fn open_from_tank(world: World<'_>, player: &Player<'_>, position: Pos) -> bool {
    (|| {
        let (view, _, data) = tanks::upgrade_view(world, position)?;
        let upgrades = stack_upgrades::read_slots(&data, usize::from(view.upgrade_slots))?;
        let index = upgrades
            .iter()
            .position(|item| capacity(item.as_ref()).is_some())?;
        let editor = Editor {
            view,
            upgrade: index as u8,
            kind: kind(upgrades[index].as_ref()),
            id: 0,
        };
        Some(view.reachable(player) && open(world, player, editor, &upgrades))
    })() == Some(true)
}

enum Backing {
    Inventory(Container, crate::inventory::Inventory),
    Tank(moddedmc_api::content::EntitySnapshot, Compound),
}

impl Backing {
    fn commit(self, world: World<'_>, position: Pos, upgrades: Vec<Option<Compound>>) -> bool {
        match self {
            Self::Inventory(container, mut inventory) => {
                stack_upgrades::write_slots(inventory.entity_data_mut(), upgrades);
                container.commit(world, inventory)
            }
            Self::Tank(saved, mut data) => {
                stack_upgrades::write_slots(&mut data, upgrades);
                fastnbt::to_bytes(&data)
                    .is_ok_and(|replacement| world.compare_entity(position, &saved, &replacement))
            }
        }
    }
}

fn capacity(stack: Option<&Compound>) -> Option<usize> {
    hopper(stack)
        .map(|hopper| hopper.filter_slots(false).max(hopper.filter_slots(true)))
        .or_else(|| {
            let stack = stack?;
            let id = filters::item_id(stack)?;
            if id == xp_pump::ID
                || crate::cooking::kind(id).is_some()
                || id == crate::stonecutter::ID
            {
                Some(0)
            } else {
                let count = filters::slot_count(id)?;
                Some(
                    filters::settings(stack)
                        .map_or(count, |settings| filters::item_slots(count, settings)),
                )
            }
        })
}

fn hopper(stack: Option<&Compound>) -> Option<hopper_upgrades::Hopper> {
    hopper_upgrades::kind(filters::item_id(stack?)?)
}

pub(crate) fn editable(stack: Option<&Compound>) -> bool {
    capacity(stack).is_some()
}

pub(crate) fn open_adjacent(
    world: World<'_>,
    player: &Player<'_>,
    view: View,
    current: u8,
    forward: bool,
    upgrades: &[Option<Compound>],
) -> Option<()> {
    let start = usize::from(current);
    let step = if forward {
        1
    } else {
        upgrades.len().checked_sub(1)?
    };
    let next = (1..upgrades.len())
        .map(|offset| (start + offset * step) % upgrades.len())
        .find(|&index| capacity(upgrades[index].as_ref()).is_some())?;
    let editor = Editor {
        view,
        upgrade: next as u8,
        kind: kind(upgrades[next].as_ref()),
        id: 0,
    };
    open(world, player, editor, upgrades).then_some(())
}

fn direction(world: World<'_>, position: Pos) -> Option<Direction> {
    let mut state = [moddedmc_api::content::UNLOADED_STATE];
    world.read(&[position], &mut state).then_some(())?;
    Direction::read(state[0])
}

fn kind(stack: Option<&Compound>) -> Kind {
    match stack.and_then(filters::item_id) {
        Some(id) if compacting::label(id).is_some() => Kind::Compacting,
        Some(id) if hopper_upgrades::kind(id).is_some() => Kind::Hopper,
        Some(id) if voiding::label(id).is_some() => Kind::Void,
        Some(id) if magnets::label(id).is_some() => Kind::Magnet,
        Some(id) if magnets::pickup_label(id).is_some() => Kind::Pickup,
        Some(id) if feeding::label(id).is_some() => Kind::Feeding,
        Some(xp_pump::ID) => Kind::XpPump,
        _ => Kind::Filter,
    }
}

fn load(world: World<'_>, editor: Editor) -> Option<(Backing, Vec<Option<Compound>>)> {
    let (view, backing) = if editor.view.page == u8::MAX {
        let (view, saved, data) = tanks::upgrade_view(world, editor.view.position)?;
        (view, Backing::Tank(saved, data))
    } else {
        let container = Container::load(world, editor.view.position)?;
        let view = container.view(container.page(editor.view.page)?);
        let inventory = container.inventory()?;
        (view, Backing::Inventory(container, inventory))
    };
    if view != editor.view {
        return None;
    }
    let (data, slots) = match &backing {
        Backing::Inventory(container, inventory) => (
            inventory.entity_data(),
            crate::upgrade_slots::count(container.storage, inventory.entity_data()),
        ),
        Backing::Tank(_, data) => (data, usize::from(view.upgrade_slots)),
    };
    let upgrades = stack_upgrades::read_slots(data, slots)?;
    let upgrade = upgrades.get(usize::from(editor.upgrade))?.as_ref();
    if editor.cooking_filter().is_some() {
        if !upgrade.is_some_and(cooking::automatic) {
            return None;
        }
    } else if kind(upgrade) != editor.kind {
        return None;
    }
    capacity(upgrade)?;
    Some((backing, upgrades))
}

fn open(
    world: World<'_>,
    player: &Player<'_>,
    mut editor: Editor,
    upgrades: &[Option<Compound>],
) -> bool {
    if editor.cooking_filter().is_none()
        && upgrades
            .get(usize::from(editor.upgrade))
            .and_then(Option::as_ref)
            .and_then(filters::item_id)
            == Some(crate::stonecutter::ID)
    {
        return crate::stonecutter::open(world, player, editor.view, editor.upgrade);
    }
    if editor.cooking_filter().is_none()
        && let Some(kind) = upgrades
            .get(usize::from(editor.upgrade))
            .and_then(Option::as_ref)
            .and_then(crate::cooking::kind_for_upgrade)
    {
        return crate::cooking_menu::open(world, player, editor.view, editor.upgrade, kind);
    }
    let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
        return false;
    };
    editor.id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let upgrade = upgrades[usize::from(editor.upgrade)].as_ref();
    let count = editor.filter_count(upgrade).unwrap_or(0);
    let session = Session {
        editor,
        world: world.id(),
        owner: player.name().to_owned(),
        opened: false,
        sample: None,
        tag_page: 0,
        sample_slots: count,
        hopper_sample_slots: hopper(upgrade).map_or([0; 2], |hopper| {
            hopper_menu::sample_counts(hopper, upgrade.and_then(filters::settings))
        }),
    };
    let Some(stacks) = render(world, &session, upgrades) else {
        return false;
    };
    let title = if let Some(fuel) = editor.cooking_filter() {
        if fuel {
            "Fuel Filter"
        } else {
            "Ingredient Filter"
        }
    } else {
        upgrade
            .and_then(filters::item_id)
            .and_then(|id| {
                compacting::label(id)
                    .or_else(|| voiding::label(id))
                    .or_else(|| magnets::label(id))
                    .or_else(|| magnets::pickup_label(id))
                    .or_else(|| feeding::label(id))
                    .or_else(|| (id == xp_pump::ID).then_some("XP Pump Upgrade"))
            })
            .or_else(|| hopper(upgrade).map(hopper_upgrades::Hopper::title))
            .unwrap_or(
                if upgrade
                    .and_then(filters::item_id)
                    .is_some_and(filters::advanced)
                {
                    "Advanced Filter Upgrade"
                } else {
                    "Filter Upgrade"
                },
            )
    };
    // Keeping slot actions fixed lets the host refresh the projection in place.
    let controls = (0..editor.slots())
        .map(|slot| Control {
            slot: slot as u8,
            tag: slot as u64,
        })
        .collect::<Vec<_>>();
    let context = editor.encode();
    let access = vec![
        Access {
            take: false,
            insert: false,
        };
        editor.slots()
    ];
    {
        let Ok(mut sessions) = SESSIONS.lock() else {
            return false;
        };
        sessions.insert(editor.inventory(), session);
    }
    let opened = api.menus.open(
        player,
        menu,
        editor.inventory(),
        title,
        ManagedSlots {
            world,
            access: &access,
            context: &context,
            controls: &controls,
        },
        || Some(stacks),
    );
    if opened && let Ok(cursor) = inventory_menu::require_cursor() {
        // A parallel viewer may restore a high saved sample while this menu
        // is open. The callback checks the current logical sample bounds.
        let mask = hopper(upgrade).map_or_else(
            || {
                if count == 0 {
                    0
                } else {
                    (1 << filters::MAX_FILTER_SLOTS) - 1
                }
            },
            |_| hopper_menu::sampling_mask(),
        );
        cursor.accept(player, menu, editor.inventory(), mask);
    }
    if let Ok(mut sessions) = SESSIONS.lock() {
        if opened {
            if let Some(session) = sessions.get_mut(&editor.inventory()) {
                session.opened = true;
            }
        } else {
            sessions.remove(&editor.inventory());
        }
    }
    opened
}

fn render(
    world: World<'_>,
    session: &Session,
    upgrades: &[Option<Compound>],
) -> Option<Vec<Option<Vec<u8>>>> {
    let editor = session.editor;
    let upgrade = upgrades.get(usize::from(editor.upgrade))?.as_ref()?;
    let count = session.count(upgrade)?;
    let advanced = editor.advanced(upgrade);
    let mut stacks = vec![None; editor.slots()];
    let defaults = Compound::new();
    let mut settings = editor.settings(upgrade).cloned().unwrap_or(defaults);
    let is_tank = editor.view.page == u8::MAX;
    let void_mode = if editor.kind == Kind::Void {
        let storage = if is_tank {
            None
        } else {
            Some(Container::load(world, editor.view.position)?.storage)
        };
        settings.entry("is_allow_list".into()).or_insert_with(|| {
            Value::Byte(i8::from(storage.is_none_or(|storage| {
                filters::flag(voiding::defaults(storage), "is_allow_list")
            })))
        });
        Some(storage.map_or("always", voiding::default_mode))
    } else {
        None
    };
    if editor.contents_filter() {
        filters::normalize_contents_mode(&mut settings);
    }
    let settings = &settings;
    let samples = filters::compound(settings, "filter_items");
    let tag_mode = advanced && filters::string(settings, "primary_match", "item") == "tags";
    let fluid_slots = filters::item_id(upgrade)
        .and_then(filters::slot_count)
        .unwrap_or(0);

    if tag_mode {
        stacks[TAG_SAMPLE] = session
            .sample
            .as_ref()
            .and_then(|sample| fastnbt::to_bytes(sample).ok());
        stacks[1] = control_stack(
            "minecraft:book",
            "Sample an item in the first slot to choose its tags",
        );
    } else if editor.kind != Kind::Hopper
        && (!editor.contents_filter() || !filters::flag(settings, "filter_by_storage"))
    {
        for (slot, visible) in stacks.iter_mut().enumerate().take(count) {
            if editor.kind == Kind::Void
                && slot < fluid_slots
                && let Some(Value::String(fluid)) = filters::compound(settings, "filter_fluids")
                    .and_then(|data| data.get(&slot.to_string()))
            {
                *visible = Some(tanks::fluid_filter_icon(fluid)?);
                continue;
            }
            if let Some(sample) =
                samples.and_then(|data| filters::compound(data, &slot.to_string()))
            {
                *visible = Some(fastnbt::to_bytes(sample).ok()?);
            }
        }
    }
    let mut button = |slot: usize, item, title: &str| -> Option<()> {
        stacks[slot] = Some(control_stack(item, title)?);
        Some(())
    };

    if !is_tank {
        button(
            RETURN,
            "minecraft:barrel",
            if editor.cooking_filter().is_some() {
                "Back to Furnace"
            } else {
                "Back to Storage"
            },
        )?;
    }
    if editor.cooking_filter().is_none()
        && upgrades
            .iter()
            .filter(|stack| capacity(stack.as_ref()).is_some())
            .count()
            > 1
    {
        button(PREVIOUS_FILTER, "minecraft:arrow", "Previous Filter")?;
        button(NEXT_FILTER, "minecraft:arrow", "Next Filter")?;
    }
    if editor.kind == Kind::XpPump {
        for (slot, item, title) in xp_pump::controls(settings) {
            button(slot, item, &title)?;
        }
        return Some(stacks);
    }
    if let Some(hopper) = hopper(Some(upgrade)) {
        hopper_menu::render(
            settings,
            hopper,
            direction(world, editor.view.position)?,
            &mut stacks,
            session.hopper_counts(upgrade, hopper),
        )?;
        return Some(stacks);
    }
    if editor.tank_magnet() {
        button(
            DIRECTION,
            "minecraft:experience_bottle",
            if settings.get(magnets::PICKUP_XP) == Some(&Value::Byte(0)) {
                "Experience Pickup Off"
            } else {
                "Experience Pickup On"
            },
        )?;
        button(
            ENABLED,
            "minecraft:redstone",
            if settings.get("enabled") == Some(&Value::Byte(0)) {
                "Disabled"
            } else {
                "Enabled"
            },
        )?;
        return Some(stacks);
    }
    let (mode_item, mode_text) = if filters::flag(settings, "filter_by_storage") {
        ("minecraft:chest", "Filter by Storage")
    } else if filters::flag(settings, "is_allow_list") {
        ("minecraft:lime_dye", "Allow List")
    } else {
        ("minecraft:red_dye", "Block List")
    };
    button(MODE, mode_item, mode_text)?;
    if editor.kind == Kind::Compacting {
        button(
            DIRECTION,
            "minecraft:iron_block",
            if filters::flag(settings, compacting::COMPACT_NON_UNCRAFTABLE) {
                "Compact Anything"
            } else {
                "Only Reversible Recipes"
            },
        )?;
        button(
            GUI,
            "minecraft:chest",
            if filters::flag(settings, compacting::WORK_IN_GUI) {
                "Compact During Inventory Clicks"
            } else {
                "Compact During Automation"
            },
        )?;
    } else if let Some(default_mode) = void_mode {
        let always = voiding::always_enabled(filters::item_id(upgrade)?);
        let title = match voiding::effective_mode(settings, default_mode, always) {
            "slot_overflow" => "Void Slot Overflow",
            "storage_overflow" => "Void Storage Overflow",
            _ if is_tank => "Void Matching Fluids",
            _ => "Void Matching Items",
        };
        button(
            DIRECTION,
            "minecraft:lava_bucket",
            &if always {
                title.to_owned()
            } else {
                format!("{title} (Always Disabled)")
            },
        )?;
        button(
            GUI,
            "minecraft:chest",
            if filters::flag(settings, voiding::WORK_IN_GUI) {
                "Void During Inventory Clicks"
            } else {
                "Void During Automation"
            },
        )?;
    } else if editor.kind == Kind::Magnet {
        button(
            DIRECTION,
            "minecraft:experience_bottle",
            if settings.get(magnets::PICKUP_XP) == Some(&Value::Byte(0)) {
                "Experience Pickup Off"
            } else {
                "Experience Pickup On"
            },
        )?;
        button(
            GUI,
            "minecraft:hopper",
            if settings.get(magnets::PICKUP_ITEMS) == Some(&Value::Byte(0)) {
                "Item Pickup Disabled"
            } else {
                "Item Pickup Enabled"
            },
        )?;
    } else if editor.kind == Kind::Feeding {
        if advanced {
            button(
                DIRECTION,
                "minecraft:bread",
                match feeding::level(settings) {
                    "any" => "Feed at Any Hunger",
                    "full" => "Feed at Full Nutrition",
                    _ => "Feed at Half Nutrition",
                },
            )?;
            button(
                GUI,
                "minecraft:golden_apple",
                if feeding::immediately_when_hurt(settings) {
                    "Feed Immediately When Hurt"
                } else {
                    "Ignore Health"
                },
            )?;
        }
    } else if editor.kind != Kind::Pickup && editor.cooking_filter().is_none() {
        let direction = filters::string(settings, "direction", "both");
        let direction_text = match direction {
            "input" => "Input Only",
            "output" => "Output Only",
            _ => "Input and Output",
        };
        button(DIRECTION, "minecraft:hopper", direction_text)?;
    }
    let enabled = settings.get("enabled") != Some(&Value::Byte(0));
    if editor.cooking_filter().is_none() {
        button(
            ENABLED,
            "minecraft:redstone",
            if enabled { "Enabled" } else { "Disabled" },
        )?;
    }
    if advanced {
        let primary = filters::string(settings, "primary_match", "item");
        button(
            PRIMARY,
            "minecraft:comparator",
            match primary {
                "mod" => "Match Mod",
                "tags" => "Match Tags",
                _ => "Match Item",
            },
        )?;
        if primary != "tags" {
            button(
                COMPONENTS,
                "minecraft:paper",
                if filters::flag(settings, "match_components") {
                    "Match Components"
                } else {
                    "Ignore Components"
                },
            )?;
            button(
                DURABILITY,
                "minecraft:iron_pickaxe",
                if filters::flag(settings, "match_durability") {
                    "Match Durability"
                } else {
                    "Ignore Durability"
                },
            )?;
        }
        if primary == "tags" {
            let candidates = session.tags(settings);
            let selected = filters::tag_keys(settings);
            let offset = session.tag_page * TAGS_PER_PAGE;
            for (slot, tag) in candidates
                .iter()
                .skip(offset)
                .take(TAGS_PER_PAGE)
                .enumerate()
            {
                let mark = selected
                    .iter()
                    .any(|found| matches!(found, Value::String(value) if value == tag));
                button(
                    FIRST_TAG + slot,
                    if mark {
                        "minecraft:lime_dye"
                    } else {
                        "minecraft:name_tag"
                    },
                    tag,
                )?;
            }
            button(
                TAG_MODE,
                "minecraft:comparator",
                if filters::any_tag(settings) {
                    "Match Any Tag"
                } else {
                    "Match All Tags"
                },
            )?;
            if candidates.len() > TAGS_PER_PAGE {
                button(NEXT_TAG_PAGE, "minecraft:arrow", "Next Tags")?;
            }
        }
    }
    Some(stacks)
}

fn candidate_tags(settings: &Compound, sample: Option<&Compound>) -> Vec<String> {
    let Some(tags) = tags::require().ok() else {
        return Vec::new();
    };
    let mut keys = sample
        .and_then(filters::item_id)
        .into_iter()
        .flat_map(|id| tags.memberships("item", id).unwrap_or_default())
        .chain(
            filters::tag_keys(settings)
                .iter()
                .filter_map(|key| match key {
                    Value::String(tag) => Some(tag.clone()),
                    _ => None,
                }),
        )
        .collect::<Vec<_>>();
    keys.sort_unstable();
    keys.dedup();
    keys
}

fn remember(session: Session) -> Option<()> {
    SESSIONS
        .lock()
        .ok()?
        .insert(session.editor.inventory(), session);
    Some(())
}

fn project(
    world: World<'_>,
    mut session: Session,
    upgrades: &[Option<Compound>],
    persist: impl FnOnce() -> bool,
) -> Option<()> {
    let (api, &menu) = (API.get()?, MENU.get()?);
    let upgrade = upgrades
        .get(usize::from(session.editor.upgrade))?
        .as_ref()?;
    session.sample_slots = session.count(upgrade)?;
    if let Some(hopper) = hopper(Some(upgrade)) {
        session.hopper_sample_slots = session.hopper_counts(upgrade, hopper);
    }
    session.clamp_page(upgrades);
    let projection = render(world, &session, upgrades)?;
    let access = vec![
        Access {
            take: false,
            insert: false
        };
        session.editor.slots()
    ];
    api.menus
        .mutate(
            world,
            menu,
            session.editor.inventory(),
            &access,
            &projection,
            persist,
        )
        .then_some(())?;
    remember(session)
}

/// Drop closed private views; their temporary tag samples must never survive reopening.
pub(crate) fn prune(world: World<'_>) {
    let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
        return;
    };
    let ids = SESSIONS
        .lock()
        .map(|sessions| {
            sessions
                .iter()
                .filter_map(|(&id, session)| {
                    (session.opened && session.world == world.id()).then_some(id)
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let closed = ids
        .into_iter()
        .filter(|&id| !api.menus.is_open(world, menu, id))
        .collect::<Vec<_>>();
    if let Ok(mut sessions) = SESSIONS.lock() {
        for id in closed {
            sessions.remove(&id);
        }
    }
}

/// Persistent settings belong to the storage, while every viewer has its own sample.
fn refresh_other_views(world: World<'_>, changed: Editor) {
    let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
        return;
    };
    let others = SESSIONS
        .lock()
        .map(|sessions| {
            sessions
                .values()
                .filter(|session| {
                    session.world == world.id()
                        && session.opened
                        && session.editor.id != changed.id
                        && session.editor.view.position == changed.view.position
                        && session.editor.view.incarnation == changed.view.incarnation
                        && session.editor.view.partner == changed.view.partner
                })
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for session in others {
        if api.menus.is_open(world, menu, session.editor.inventory())
            && let Some((_, upgrades)) = load(world, session.editor)
        {
            let _ = project(world, session, &upgrades, || true);
        }
    }
}

pub(crate) fn action(
    world: World<'_>,
    player: &Player<'_>,
    tag: u64,
    inventory: u64,
) -> Option<()> {
    let mut session = SESSIONS.lock().ok()?.get(&inventory)?.clone();
    let editor = session.editor;
    let view = editor.view;
    let position = view.position;
    let slot = usize::try_from(tag).ok()?;
    if slot >= editor.slots() || !session.matches(world, player) || !view.reachable(player) {
        return None;
    }
    let &menu = MENU.get()?;
    let cursor = inventory_menu::require_cursor()
        .ok()?
        .get(player, menu, inventory)?;
    let (backing, mut upgrades) = load(world, editor)?;
    let storage = match &backing {
        Backing::Inventory(container, _) => Some(container.storage),
        Backing::Tank(..) => None,
    };
    match slot {
        RETURN => {
            if editor.cooking_filter().is_some() {
                let upgrade = upgrades.get(usize::from(editor.upgrade))?.as_ref()?;
                return crate::cooking_menu::open(
                    world,
                    player,
                    view,
                    editor.upgrade,
                    cooking::kind_for_upgrade(upgrade)?,
                )
                .then_some(());
            }
            let Backing::Inventory(container, _) = backing else {
                return None;
            };
            open_view(world, player, container.page(view.page)?, &container);
            return Some(());
        }
        PREVIOUS_FILTER | NEXT_FILTER => {
            if editor.cooking_filter().is_some() {
                return None;
            }
            return open_adjacent(
                world,
                player,
                view,
                editor.upgrade,
                slot == NEXT_FILTER,
                &upgrades,
            );
        }
        _ => {}
    }
    let current = upgrades.get(usize::from(editor.upgrade))?.as_ref()?;
    let count = session.count(current)?;
    let advanced = editor.advanced(current);
    let defaults = Compound::new();
    let settings = editor.settings(current).unwrap_or(&defaults);
    let tag_mode = advanced && filters::string(settings, "primary_match", "item") == "tags";
    if let Some(fuel) = editor.cooking_filter()
        && slot < count
        && !cursor.is_empty()
    {
        let item = decode_stack(&cursor)?;
        if !cooking::accepts_slot(
            world,
            cooking::kind_for_upgrade(current)?,
            usize::from(fuel),
            &item,
        ) {
            return None;
        }
    }
    if tag_mode && slot == TAG_SAMPLE {
        session.sample = if cursor.is_empty() {
            None
        } else {
            let mut sample = decode_stack(&cursor)?;
            if editor.kind == Kind::Feeding && !feeding::edible(&cursor) {
                return None;
            }
            let id = filters::item_id(&sample)?;
            if tags::require().ok()?.memberships("item", id)?.is_empty() {
                return None;
            }
            sample.insert("count".into(), Value::Int(1));
            Some(sample)
        };
        session.tag_page = 0;
        return project(world, session, &upgrades, || true);
    }
    if tag_mode && !cursor.is_empty() {
        return None;
    }
    if tag_mode && slot == NEXT_TAG_PAGE {
        let pages = session.tags(settings).len().div_ceil(TAGS_PER_PAGE);
        if pages > 1 {
            session.tag_page = (session.tag_page + 1) % pages;
            return project(world, session, &upgrades, || true);
        }
        return None;
    }
    let upgrade = upgrades.get_mut(usize::from(editor.upgrade))?.as_mut()?;
    let hopper = hopper(Some(upgrade));
    let hopper_counts = hopper.map_or([0; 2], |hopper| session.hopper_counts(upgrade, hopper));
    let void_always = filters::item_id(upgrade).is_none_or(voiding::always_enabled);
    let settings = editor.settings_mut(upgrade)?;
    if editor.kind == Kind::XpPump {
        if xp_pump::manual(world, position, player, settings, slot).is_some() {
            return Some(());
        }
        xp_pump::change(settings, slot)?;
    } else if let Some(hopper) = hopper {
        hopper_menu::change(
            settings,
            hopper,
            direction(world, editor.view.position)?,
            slot,
            &cursor,
            hopper_counts,
        )?;
    } else {
        if editor.kind == Kind::Void {
            settings.entry("is_allow_list".into()).or_insert_with(|| {
                Value::Byte(i8::from(storage.is_none_or(|storage| {
                    filters::flag(voiding::defaults(storage), "is_allow_list")
                })))
            });
        }
        change(
            settings,
            slot,
            (count, advanced),
            &cursor,
            &session,
            storage.map_or("always", voiding::default_mode),
            void_always,
        )?;
    }
    project(world, session, &upgrades, || {
        backing.commit(world, position, upgrades.clone())
    })?;
    refresh_other_views(world, editor);
    if editor.cooking_filter().is_some() {
        cooking::changed(world, position);
        crate::cooking_menu::refresh(world, position);
        crate::pages::schedule_refresh(world, position);
    }
    if storage.is_none() {
        crate::upgrade_visual::refresh(world, position);
    }
    if hopper.is_some() {
        hopper_upgrades::changed(world, position);
    }
    if matches!(editor.kind, Kind::Magnet | Kind::Pickup) {
        magnets::changed(world, position);
    }
    if editor.kind == Kind::Feeding {
        feeding::changed(world, position);
    }
    Some(())
}

fn change(
    settings: &mut Compound,
    slot: usize,
    (count, advanced): (usize, bool),
    cursor: &[u8],
    session: &Session,
    default_void_mode: &str,
    void_always: bool,
) -> Option<()> {
    let editor = session.editor;
    if editor.tank_magnet() && !matches!(slot, DIRECTION | ENABLED) {
        return None;
    }
    if editor.contents_filter() {
        filters::normalize_contents_mode(settings);
    }
    let value = |data: bool| Value::Byte(i8::from(data));
    let enabled = settings.get("enabled") != Some(&Value::Byte(0));
    let mode = filters::string(settings, "direction", "both");
    let primary = filters::string(settings, "primary_match", "item");
    let all_tags = !filters::any_tag(settings);
    let cycle = match slot {
        s if s < count && !(advanced && primary == "tags") => {
            if editor.contents_filter() && filters::flag(settings, "filter_by_storage") {
                return None;
            }
            let key = s.to_string();
            // Item and explicit fluid filters share a slot in the release.
            // An item edit (including clearing the slot) must also remove the
            // old direct fluid sample or it would continue voiding invisibly.
            if editor.kind == Kind::Void && settings.contains_key("filter_fluids") {
                filters::make_compound(settings, "filter_fluids")?.remove(&key);
            }
            let entries = filters::make_compound(settings, "filter_items")?;
            if cursor.is_empty() {
                entries.remove(&key);
            } else {
                if editor.kind == Kind::Feeding && !feeding::edible(cursor) {
                    return None;
                }
                let mut stack = decode_stack(cursor)?;
                stack.insert("count".into(), Value::Int(1));
                entries.insert(key, Value::Compound(stack));
            }
            return Some(());
        }
        MODE => {
            let content_filter = editor.contents_filter();
            let storage = filters::flag(settings, "filter_by_storage");
            let allow = filters::flag(settings, "is_allow_list");
            let tags = primary == "tags";
            settings.insert(
                "filter_by_storage".into(),
                value(content_filter && !tags && !allow && !storage),
            );
            settings.insert(
                "is_allow_list".into(),
                value(if content_filter && !tags {
                    storage
                } else {
                    !allow
                }),
            );
            return Some(());
        }
        DIRECTION if editor.kind == Kind::Compacting => (
            compacting::COMPACT_NON_UNCRAFTABLE,
            value(!filters::flag(
                settings,
                compacting::COMPACT_NON_UNCRAFTABLE,
            )),
        ),
        GUI if editor.kind == Kind::Compacting => (
            compacting::WORK_IN_GUI,
            value(!filters::flag(settings, compacting::WORK_IN_GUI)),
        ),
        DIRECTION if editor.kind == Kind::Void => (
            voiding::MODE,
            Value::String(voiding::next_mode(settings, default_void_mode, void_always).into()),
        ),
        GUI if editor.kind == Kind::Void => (
            voiding::WORK_IN_GUI,
            value(!filters::flag(settings, voiding::WORK_IN_GUI)),
        ),
        DIRECTION if editor.kind == Kind::Magnet => (
            magnets::PICKUP_XP,
            value(settings.get(magnets::PICKUP_XP) == Some(&Value::Byte(0))),
        ),
        GUI if editor.kind == Kind::Magnet => (
            magnets::PICKUP_ITEMS,
            value(settings.get(magnets::PICKUP_ITEMS) == Some(&Value::Byte(0))),
        ),
        DIRECTION if editor.kind == Kind::Feeding && advanced => (
            feeding::LEVEL,
            Value::String(
                match feeding::level(settings) {
                    "any" => "half",
                    "half" => "full",
                    _ => "any",
                }
                .into(),
            ),
        ),
        GUI if editor.kind == Kind::Feeding && advanced => (
            feeding::HURT,
            value(!feeding::immediately_when_hurt(settings)),
        ),
        DIRECTION if editor.kind == Kind::Filter => (
            "direction",
            Value::String(
                match mode {
                    "input" => "output",
                    "output" => "both",
                    _ => "input",
                }
                .into(),
            ),
        ),
        ENABLED if editor.cooking_filter().is_none() => ("enabled", value(!enabled)),
        PRIMARY if advanced => (
            "primary_match",
            Value::String(
                match primary {
                    "mod" => "tags",
                    "tags" => "item",
                    _ => "mod",
                }
                .into(),
            ),
        ),
        COMPONENTS if advanced && primary != "tags" => (
            "match_components",
            value(!filters::flag(settings, "match_components")),
        ),
        DURABILITY if advanced && primary != "tags" => (
            "match_durability",
            value(!filters::flag(settings, "match_durability")),
        ),
        TAG_MODE if advanced && primary == "tags" => ("match_any_tag", value(all_tags)),
        s if (FIRST_TAG..RETURN).contains(&s) && advanced && primary == "tags" => {
            let tags = session.tags(settings);
            let tag = tags.get(session.tag_page * TAGS_PER_PAGE + s - FIRST_TAG)?;
            let mut selected = filters::tag_keys(settings).to_vec();
            let key = Value::String(tag.clone());
            if let Some(index) = selected.iter().position(|value| value == &key) {
                selected.remove(index);
            } else {
                selected.push(key);
            }
            ("tag_keys", Value::List(selected))
        }
        _ => return None,
    };
    settings.insert(cycle.0.into(), cycle.1);
    if editor.contents_filter() {
        filters::normalize_contents_mode(settings);
    }
    Some(())
}
