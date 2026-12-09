use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::World,
    inventory_menu::{self, Access, Control, ManagedSlots, Validity},
    tags,
};

use crate::{
    API, MENU, View, compacting,
    double_chests::Container,
    filters, hopper_menu, hopper_upgrades,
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
const GUI: usize = 45;
const PAGE_STRIDE: u64 = 2048;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    Filter,
    Compacting,
    Hopper,
    Void,
    Magnet,
    Pickup,
    XpPump,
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
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Editor {
    view: View,
    upgrade: u8,
    tag_page: u8,
    kind: Kind,
}

impl Editor {
    fn contents_filter(self) -> bool {
        matches!(self.kind, Kind::Filter | Kind::Magnet | Kind::Pickup)
    }

    fn tank_magnet(self) -> bool {
        self.kind == Kind::Magnet && self.view.page == u8::MAX
    }

    fn filter_count(self, upgrade: Option<&Compound>) -> Option<usize> {
        capacity(upgrade).map(|count| if self.tank_magnet() { 0 } else { count })
    }

    fn encode(self) -> [u8; View::CONTEXT_LEN + 3] {
        let mut context = [0; View::CONTEXT_LEN + 3];
        context[..View::CONTEXT_LEN].copy_from_slice(&self.view.encode());
        context[View::CONTEXT_LEN] = self.upgrade;
        context[View::CONTEXT_LEN + 1] = self.tag_page;
        context[View::CONTEXT_LEN + 2] = self.kind as u8;
        context
    }

    fn decode(context: &[u8]) -> Option<Self> {
        let (view, tail) = context.split_at_checked(View::CONTEXT_LEN)?;
        let &[upgrade, tag_page, kind] = tail else {
            return None;
        };
        Some(Self {
            view: View::decode(view)?,
            upgrade,
            tag_page,
            kind: Kind::decode(kind)?,
        })
    }

    fn slots(self) -> usize {
        SLOTS
            + if matches!(self.kind, Kind::Compacting | Kind::Void | Kind::Magnet) {
                9
            } else {
                0
            }
    }

    fn inventory(self) -> u64 {
        MENU_FLAG
            | (self.view.menu_id() * PAGE_STRIDE
                + (u64::from(self.tag_page) << 4)
                + ((self.kind as u64) << 8)
                + u64::from(self.upgrade))
    }

    fn tag(self, slot: usize) -> u64 {
        let p = self.view.position;
        u64::from(p.x as u8)
            | (u64::from(p.y as u8) << 8)
            | (u64::from(p.z as u8) << 16)
            | (u64::from(self.view.page) << 24)
            | (u64::from(self.upgrade) << 32)
            | (u64::from(self.tag_page) << 40)
            | ((slot as u64) << 48)
            | ((self.kind as u64) << 56)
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
        let upgrades =
            stack_upgrades::read_slots(inventory.entity_data(), container.storage.upgrade_slots)?;
        let index = upgrades
            .iter()
            .position(|item| capacity(item.as_ref()).is_some())?;
        let editor = Editor {
            view: container.view(page),
            upgrade: index as u8,
            tag_page: 0,
            kind: kind(upgrades[index].as_ref()),
        };
        Some(open(world, player, editor, &upgrades))
    };
    if open_editor() != Some(true) {
        player.action_bar("Install an upgrade with configurable settings.");
    }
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
            tag_page: 0,
            kind: kind(upgrades[index].as_ref()),
        };
        Some(view.reachable(player) && open(world, player, editor, &upgrades))
    })() == Some(true)
}

fn view_at(world: World<'_>, position: Pos, page: u8) -> Option<View> {
    if page == u8::MAX {
        return Some(tanks::upgrade_view(world, position)?.0);
    }
    let container = Container::load(world, position)?;
    Some(container.view(container.page(page)?))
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
        .map(hopper_upgrades::Hopper::filter_slots)
        .or_else(|| {
            let id = filters::item_id(stack?)?;
            if id == xp_pump::ID {
                Some(0)
            } else {
                filters::slot_count(id)
            }
        })
}

fn hopper(stack: Option<&Compound>) -> Option<hopper_upgrades::Hopper> {
    hopper_upgrades::kind(filters::item_id(stack?)?)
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
        Backing::Inventory(container, inventory) => {
            (inventory.entity_data(), container.storage.upgrade_slots)
        }
        Backing::Tank(_, data) => (data, usize::from(view.upgrade_slots)),
    };
    let upgrades = stack_upgrades::read_slots(data, slots)?;
    let upgrade = upgrades.get(usize::from(editor.upgrade))?.as_ref();
    if kind(upgrade) != editor.kind {
        return None;
    }
    capacity(upgrade)?;
    Some((backing, upgrades))
}

fn open(
    world: World<'_>,
    player: &Player<'_>,
    editor: Editor,
    upgrades: &[Option<Compound>],
) -> bool {
    let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
        return false;
    };
    let Some(stacks) = render(world, editor, upgrades) else {
        return false;
    };
    let upgrade = upgrades[usize::from(editor.upgrade)].as_ref();
    let count = editor.filter_count(upgrade).unwrap_or(0);
    let title = upgrade
        .and_then(filters::item_id)
        .and_then(|id| {
            compacting::label(id)
                .or_else(|| voiding::label(id))
                .or_else(|| magnets::label(id))
                .or_else(|| magnets::pickup_label(id))
                .or_else(|| (id == xp_pump::ID).then_some("XP Pump Upgrade"))
        })
        .or_else(|| hopper(upgrade).map(hopper_upgrades::Hopper::title))
        .unwrap_or(if count > 9 {
            "Advanced Filter Upgrade"
        } else {
            "Filter Upgrade"
        });
    // Keeping slot actions fixed lets the host refresh the projection in place.
    let controls = (0..editor.slots())
        .map(|slot| Control {
            slot: slot as u8,
            tag: editor.tag(slot),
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
        let mask = hopper(upgrade).map_or((1 << count) - 1, hopper_menu::sampling_mask);
        cursor.accept(player, menu, editor.inventory(), mask);
    }
    opened
}

fn render(
    world: World<'_>,
    editor: Editor,
    upgrades: &[Option<Compound>],
) -> Option<Vec<Option<Vec<u8>>>> {
    let upgrade = upgrades.get(usize::from(editor.upgrade))?.as_ref()?;
    let count = editor.filter_count(Some(upgrade))?;
    let mut stacks = vec![None; editor.slots()];
    let defaults = Compound::new();
    let mut settings = filters::settings(upgrade).cloned().unwrap_or(defaults);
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

    if !editor.contents_filter() || !filters::flag(settings, "filter_by_storage") {
        for (slot, visible) in stacks.iter_mut().enumerate().take(count) {
            if editor.kind == Kind::Void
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
        button(RETURN, "minecraft:barrel", "Back to Storage")?;
    }
    if upgrades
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
        button(
            DIRECTION,
            "minecraft:lava_bucket",
            match filters::string(settings, voiding::MODE, default_mode) {
                "slot_overflow" => "Void Slot Overflow",
                "storage_overflow" => "Void Storage Overflow",
                _ if is_tank => "Void Matching Fluids",
                _ => "Void Matching Items",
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
    } else if editor.kind != Kind::Pickup {
        let direction = filters::string(settings, "direction", "both");
        let direction_text = match direction {
            "input" => "Input Only",
            "output" => "Output Only",
            _ => "Input and Output",
        };
        button(DIRECTION, "minecraft:hopper", direction_text)?;
    }
    let enabled = settings.get("enabled") != Some(&Value::Byte(0));
    button(
        ENABLED,
        "minecraft:redstone",
        if enabled { "Enabled" } else { "Disabled" },
    )?;
    if count > 9 {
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
            let candidates = candidate_tags(settings);
            let selected = filters::tag_keys(settings);
            let offset = usize::from(editor.tag_page) * TAGS_PER_PAGE;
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

fn candidate_tags(settings: &Compound) -> Vec<String> {
    let Some(tags) = tags::require().ok() else {
        return Vec::new();
    };
    let mut keys = filters::compound(settings, "filter_items")
        .into_iter()
        .flat_map(Compound::values)
        .filter_map(|sample| match sample {
            Value::Compound(sample) => filters::item_id(sample),
            _ => None,
        })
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
    keys.truncate(256);
    keys
}

fn nearest(value: f64, low: u8) -> i32 {
    let pivot = value.floor() as i32;
    let offset = (i32::from(low) - pivot.rem_euclid(256) + 128).rem_euclid(256) - 128;
    pivot.saturating_add(offset)
}

pub(crate) fn action(
    world: World<'_>,
    player: &Player<'_>,
    tag: u64,
    inventory: u64,
) -> Option<()> {
    let coordinate = player.position();
    let position = Pos {
        x: nearest(coordinate.x, tag as u8),
        y: nearest(coordinate.y, (tag >> 8) as u8),
        z: nearest(coordinate.z, (tag >> 16) as u8),
    };
    let view = view_at(world, position, (tag >> 24) as u8)?;
    let mut editor = Editor {
        view,
        upgrade: (tag >> 32) as u8,
        tag_page: (tag >> 40) as u8,
        kind: Kind::decode((tag >> 56) as u8)?,
    };
    let slot = usize::from((tag >> 48) as u8);
    if editor.inventory() != inventory || !editor.view.reachable(player) {
        return None;
    }
    let (api, &menu) = (API.get()?, MENU.get()?);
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
            let Backing::Inventory(container, _) = backing else {
                return None;
            };
            open_view(world, player, container.page(view.page)?, &container);
            return Some(());
        }
        PREVIOUS_FILTER | NEXT_FILTER => {
            let start = usize::from(editor.upgrade);
            let step = if slot == NEXT_FILTER {
                1
            } else {
                upgrades.len() - 1
            };
            let next = (1..upgrades.len())
                .map(|offset| (start + offset * step) % upgrades.len())
                .find(|&index| capacity(upgrades[index].as_ref()).is_some())?;
            editor.upgrade = next as u8;
            editor.tag_page = 0;
            editor.kind = kind(upgrades[next].as_ref());
            open(world, player, editor, &upgrades);
            return Some(());
        }
        NEXT_TAG_PAGE
            if !editor.tank_magnet() && !matches!(editor.kind, Kind::Hopper | Kind::XpPump) =>
        {
            let settings = filters::settings(upgrades[usize::from(editor.upgrade)].as_ref()?)?;
            let pages = candidate_tags(settings).len().div_ceil(TAGS_PER_PAGE);
            if pages > 1 {
                editor.tag_page = ((usize::from(editor.tag_page) + 1) % pages) as u8;
                open(world, player, editor, &upgrades);
            }
            return Some(());
        }
        _ => {}
    }
    let upgrade = upgrades.get_mut(usize::from(editor.upgrade))?.as_mut()?;
    let count = editor.filter_count(Some(upgrade))?;
    let hopper = hopper(Some(upgrade));
    let settings = filters::settings_mut(upgrade)?;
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
            count,
            &cursor,
            editor,
            storage.map_or("always", voiding::default_mode),
        )?;
    }
    let projection = render(world, editor, &upgrades)?;
    let access = vec![
        Access {
            take: false,
            insert: false,
        };
        editor.slots()
    ];
    api.menus
        .mutate(world, menu, inventory, &access, &projection, || {
            backing.commit(world, position, upgrades)
        })
        .then_some(())?;
    if hopper.is_some() {
        hopper_upgrades::changed(world, position);
    }
    if matches!(editor.kind, Kind::Magnet | Kind::Pickup) {
        magnets::changed(world, position);
    }
    Some(())
}

fn change(
    settings: &mut Compound,
    slot: usize,
    count: usize,
    cursor: &[u8],
    editor: Editor,
    default_void_mode: &str,
) -> Option<()> {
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
        s if s < count => {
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
            Value::String(
                match filters::string(settings, voiding::MODE, default_void_mode) {
                    "always" => "slot_overflow",
                    "slot_overflow" => "storage_overflow",
                    _ => "always",
                }
                .into(),
            ),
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
        ENABLED => ("enabled", value(!enabled)),
        PRIMARY if count > 9 => (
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
        COMPONENTS if count > 9 && primary != "tags" => (
            "match_components",
            value(!filters::flag(settings, "match_components")),
        ),
        DURABILITY if count > 9 && primary != "tags" => (
            "match_durability",
            value(!filters::flag(settings, "match_durability")),
        ),
        TAG_MODE if count > 9 && primary == "tags" => ("match_any_tag", value(all_tags)),
        s if (FIRST_TAG..RETURN).contains(&s) && count > 9 && primary == "tags" => {
            let tags = candidate_tags(settings);
            let tag = tags.get(usize::from(editor.tag_page) * TAGS_PER_PAGE + s - FIRST_TAG)?;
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
