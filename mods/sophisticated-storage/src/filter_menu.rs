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
    feeding,
    filters::{self, FilterKind, ListMode, Primary, VoidMode},
    hopper_menu, hopper_upgrades,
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
    Alchemy,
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
            10 => Some(Self::Alchemy),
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
    // A newer upgrade of the same type at another linked endpoint is not
    // the one this player saw. Resynchronize before applying a stale click.
    linked_upgrade: Option<Compound>,
    // Ordinary filters use the first picker. Hopper pull and push never share a sample.
    pickers: [TagPicker; 2],
    sample_slots: usize,
    hopper_sample_slots: [usize; 2],
}

impl Session {
    fn matches(&self, world: World<'_>, player: &Player<'_>) -> bool {
        self.world == world.id() && self.owner == player.name()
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
}

/// The cursor only supplies an example. Changing the page or sample must not
/// write to the upgrade, even when multiple players edit it concurrently.
#[derive(Clone, Default)]
pub(crate) struct TagPicker {
    sample: Option<Compound>,
    page: usize,
}

impl TagPicker {
    pub(crate) fn set_sample(&mut self, cursor: &[u8]) -> Option<()> {
        self.sample = if cursor.is_empty() {
            None
        } else {
            let mut sample = decode_stack(cursor)?;
            let id = filters::item_id(&sample)?;
            if tags::require().ok()?.memberships("item", id)?.is_empty() {
                return None;
            }
            sample.insert("count".into(), Value::Int(1));
            Some(sample)
        };
        self.page = 0;
        Some(())
    }

    pub(crate) fn icon(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self.sample.as_ref()?).ok()
    }

    fn candidates(&self, settings: &Compound) -> Vec<String> {
        candidate_tags(settings, self.sample.as_ref())
    }

    pub(crate) fn clamp(&mut self, settings: Option<&Compound>, size: usize) {
        let pages = settings
            .filter(|filter| Primary::read(filter) == Primary::Tags)
            .map_or(0, |filter| self.candidates(filter).len().div_ceil(size));
        self.page = self.page.min(pages.saturating_sub(1));
    }

    pub(crate) fn advance(&mut self, settings: &Compound, size: usize) -> Option<()> {
        let pages = self.candidates(settings).len().div_ceil(size);
        if pages <= 1 {
            return None;
        }
        self.page = (self.page + 1) % pages;
        Some(())
    }

    pub(crate) fn render(
        &self,
        settings: &Compound,
        slots: &mut [Option<Vec<u8>>],
        choices: &[usize],
        next: usize,
    ) -> Option<()> {
        let candidates = self.candidates(settings);
        let selected = filters::tag_keys(settings);
        let offset = self.page * choices.len();
        for (&slot, tag) in choices.iter().zip(candidates.iter().skip(offset)) {
            let mark = selected
                .iter()
                .any(|key| matches!(key, Value::String(value) if value == tag));
            let item = if mark {
                "minecraft:lime_dye"
            } else {
                "minecraft:name_tag"
            };
            slots[slot] = Some(control_stack(item, tag)?);
        }
        if candidates.len() > choices.len() {
            slots[next] = Some(control_stack("minecraft:arrow", "Next Tags")?);
        }
        Some(())
    }

    pub(crate) fn toggled(&self, settings: &Compound, index: usize, size: usize) -> Option<Value> {
        let candidates = self.candidates(settings);
        let key = Value::String(candidates.get(self.page * size + index)?.clone());
        let mut selected = filters::tag_keys(settings).to_vec();
        if let Some(index) = selected.iter().position(|value| value == &key) {
            selected.remove(index);
        } else {
            selected.push(key);
        }
        Some(Value::List(selected))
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

    fn filter_kind(self, upgrade: &Compound, limited: bool) -> Option<FilterKind> {
        Some(match self.kind {
            Kind::Filter | Kind::Magnet | Kind::Pickup => FilterKind::Contents,
            Kind::Void => voiding::kind(filters::item_id(upgrade)?, limited),
            _ => FilterKind::Items,
        })
    }

    fn tank_magnet(self) -> bool {
        self.kind == Kind::Magnet && self.view.is_tank()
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
        let (view, _, data) = tanks::upgrade_view(world, position).or_else(|| {
            tanks::menu::linked_upgrades(world, position)
                .map(|(v, shell, _, data)| (v, shell, data))
        })?;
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
    LinkedTank(
        moddedmc_api::content::EntitySnapshot,
        Box<crate::linked_storage::FluidView>,
        Compound,
    ),
}

impl Backing {
    fn commit(self, world: World<'_>, position: Pos, upgrades: Vec<Option<Compound>>) -> bool {
        match self {
            Self::Inventory(container, mut inventory) => {
                stack_upgrades::write_slots(inventory.entity_data_mut(), upgrades);
                container.commit(world, inventory)
            }
            Self::LinkedTank(saved, mut bank, mut data) => {
                stack_upgrades::write_slots(&mut data, upgrades);
                fastnbt::to_bytes(&data)
                    .ok()
                    .and_then(|data| bank.stage(data))
                    .is_some_and(|after| bank.compare_shell(world, position, &saved, &after))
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
            if let Some(count) = crate::alchemy::slots(id) {
                return Some(count);
            }
            if id == xp_pump::ID
                || crate::cooking::kind(id).is_some()
                || crate::jukebox::Tier::of(id).is_some()
                || crate::workstation::Kind::of(id).is_some()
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
        Some(id) if crate::alchemy::label(id).is_some() => Kind::Alchemy,
        Some(xp_pump::ID) => Kind::XpPump,
        _ => Kind::Filter,
    }
}

fn load(world: World<'_>, editor: Editor) -> Option<(Backing, Vec<Option<Compound>>)> {
    let (view, backing) = if editor.view.is_tank() {
        if let Some((v, saved, data)) = tanks::upgrade_view(world, editor.view.position) {
            (v, Backing::Tank(saved, data))
        } else {
            let (v, saved, bank, data) = tanks::menu::linked_upgrades(world, editor.view.position)?;
            (v, Backing::LinkedTank(saved, Box::new(bank), data))
        }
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
        Backing::Tank(_, data) | Backing::LinkedTank(_, _, data) => {
            (data, usize::from(view.upgrade_slots))
        }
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
        && let Some(kind) = upgrades
            .get(usize::from(editor.upgrade))
            .and_then(Option::as_ref)
            .and_then(filters::item_id)
            .and_then(crate::workstation::Kind::of)
    {
        return crate::workstation::open(world, player, editor.view, editor.upgrade, kind);
    }
    if editor.cooking_filter().is_none()
        && let Some(kind) = upgrades
            .get(usize::from(editor.upgrade))
            .and_then(Option::as_ref)
            .and_then(crate::upgrade_menu::Kind::of)
    {
        return crate::upgrade_menu::open(world, player, editor.view, editor.upgrade, kind);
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
        linked_upgrade: (editor.view.is_tank()
            && world
                .entity_snapshot(editor.view.position)
                .is_some_and(|shell| crate::linked_storage::is_fluid_endpoint(&shell.nbt)))
        .then(|| upgrade.cloned())
        .flatten(),
        pickers: Default::default(),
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
                    .or_else(|| crate::alchemy::label(id))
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
    let settings = editor.settings(upgrade).unwrap_or(&defaults);
    let is_tank = editor.view.is_tank();
    let limited = editor.kind == Kind::Void
        && !is_tank
        && Container::load(world, editor.view.position)?
            .storage
            .is_limited();
    let kind = editor.filter_kind(upgrade, limited)?;
    let policy = kind.resolve(settings);
    let samples = filters::compound(settings, "filter_items");
    let tag_mode = advanced && policy.primary == Primary::Tags;
    let fluid_slots = filters::item_id(upgrade)
        .and_then(filters::slot_count)
        .unwrap_or(0);

    if tag_mode {
        stacks[TAG_SAMPLE] = session.pickers[0].icon();
        stacks[1] = control_stack(
            "minecraft:book",
            "Sample an item in the first slot to choose its tags",
        );
    } else if editor.kind != Kind::Hopper && policy.list != ListMode::Storage {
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

    button(
        RETURN,
        "minecraft:barrel",
        if is_tank {
            "Tank Upgrades"
        } else if editor.cooking_filter().is_some() {
            "Back to Furnace"
        } else {
            "Back to Storage"
        },
    )?;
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
    if editor.kind == Kind::Alchemy {
        crate::alchemy::render_rules(settings, count, &mut stacks)?;
        return Some(stacks);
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
            &session.pickers,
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
    let (mode_item, mode_text) = match policy.list {
        ListMode::Storage => ("minecraft:chest", "Filter by Storage"),
        ListMode::Allow => ("minecraft:lime_dye", "Allow List"),
        ListMode::Block => ("minecraft:red_dye", "Block List"),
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
    } else if let (FilterKind::Void { always, .. }, Some(mode)) = (kind, policy.void_mode) {
        let title = match mode {
            VoidMode::SlotOverflow => "Void Slot Overflow",
            VoidMode::StorageOverflow => "Void Storage Overflow",
            VoidMode::Always if is_tank => "Void Matching Fluids",
            VoidMode::Always => "Void Matching Items",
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
        let primary = policy.primary;
        button(
            PRIMARY,
            "minecraft:comparator",
            match primary {
                Primary::Mod => "Match Mod",
                Primary::Tags => "Match Tags",
                _ => "Match Item",
            },
        )?;
        if primary != Primary::Tags {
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
        if primary == Primary::Tags {
            button(
                TAG_MODE,
                "minecraft:comparator",
                if policy.any_tag {
                    "Match Any Tag"
                } else {
                    "Match All Tags"
                },
            )?;
            let choices = std::array::from_fn::<_, TAGS_PER_PAGE, _>(|index| FIRST_TAG + index);
            session.pickers[0].render(settings, &mut stacks, &choices, NEXT_TAG_PAGE)?;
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
    if session.linked_upgrade.is_some() {
        session.linked_upgrade = Some(upgrade.clone());
    }
    session.sample_slots = session.count(upgrade)?;
    if let Some(hopper) = hopper(Some(upgrade)) {
        session.hopper_sample_slots = session.hopper_counts(upgrade, hopper);
        hopper_menu::clamp_pages(filters::settings(upgrade), &mut session.pickers);
    } else {
        session.pickers[0].clamp(session.editor.settings(upgrade), TAGS_PER_PAGE);
    }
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
    actor: moddedmc_api::entities::Entity<'_>,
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
        Backing::Tank(..) | Backing::LinkedTank(..) => None,
    };
    match slot {
        RETURN => {
            if editor.cooking_filter().is_some() {
                let upgrade = upgrades.get(usize::from(editor.upgrade))?.as_ref()?;
                return crate::upgrade_menu::open(
                    world,
                    player,
                    view,
                    editor.upgrade,
                    crate::upgrade_menu::Kind::Cooking(cooking::kind_for_upgrade(upgrade)?),
                )
                .then_some(());
            }
            if matches!(&backing, Backing::LinkedTank(..)) {
                return tanks::menu::open_linked(world, player, position);
            }
            let Backing::Inventory(container, _) = backing else {
                return tanks::menu::open(world, player, position);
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
    let linked = matches!(&backing, Backing::LinkedTank(..));
    if linked != session.linked_upgrade.is_some() {
        return None;
    }
    if linked {
        if !actor.may_build() || moddedmc_api::mobs::require().ok()?.game_mode(actor)? != 0 {
            return None;
        }
        if session.linked_upgrade.as_ref() != Some(current) {
            return project(world, session, &upgrades, || true);
        }
    }
    let count = session.count(current)?;
    let advanced = editor.advanced(current);
    let defaults = Compound::new();
    let settings = editor.settings(current).unwrap_or(&defaults);
    let kind = editor.filter_kind(current, storage.is_some_and(|storage| storage.is_limited()))?;
    let tag_mode = advanced && kind.resolve(settings).primary == Primary::Tags;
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
        if !cursor.is_empty() && editor.kind == Kind::Feeding && !feeding::edible(&cursor) {
            return None;
        }
        session.pickers[0].set_sample(&cursor)?;
        return project(world, session, &upgrades, || true);
    }
    if tag_mode && !cursor.is_empty() {
        return None;
    }
    if tag_mode && slot == NEXT_TAG_PAGE {
        session.pickers[0].advance(settings, TAGS_PER_PAGE)?;
        return project(world, session, &upgrades, || true);
    }
    if let Some(hopper) = hopper(Some(current))
        && hopper.is_advanced()
        && hopper_menu::private_action(settings, slot, &cursor, &mut session.pickers)?
    {
        return project(world, session, &upgrades, || true);
    }
    let upgrade = upgrades.get_mut(usize::from(editor.upgrade))?.as_mut()?;
    let hopper = hopper(Some(upgrade));
    let hopper_counts = hopper.map_or([0; 2], |hopper| session.hopper_counts(upgrade, hopper));
    let settings = editor.settings_mut(upgrade)?;
    if editor.kind == Kind::Alchemy {
        crate::alchemy::edit_rule(settings, count, slot, &cursor)?;
    } else if editor.kind == Kind::XpPump {
        if xp_pump::manual(world, position, actor, settings, slot).is_some() {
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
            &session.pickers,
        )?;
    } else {
        change(
            settings,
            slot,
            (count, advanced),
            &cursor,
            &session,
            kind,
            |sample, advanced, settings| {
                compacting::sample_has_recipe(world, sample, advanced, settings)
            },
        )?;
    }
    project(world, session, &upgrades, || {
        backing.commit(world, position, upgrades.clone())
    })?;
    refresh_other_views(world, editor);
    if linked && let Some((_, _, bank, _)) = tanks::menu::linked_upgrades(world, position) {
        bank.refresh(world);
    }
    if editor.cooking_filter().is_some() {
        cooking::changed(world, position);
        crate::upgrade_menu::refresh(world, position);
        crate::pages::schedule_refresh(world, position);
    }
    if storage.is_none() {
        crate::upgrade_visual::refresh(world, position);
        crate::pages::schedule_refresh(world, position);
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
    if editor.kind == Kind::Alchemy {
        crate::alchemy::changed(world, position);
    }
    Some(())
}

fn change(
    settings: &mut Compound,
    slot: usize,
    (count, advanced): (usize, bool),
    cursor: &[u8],
    session: &Session,
    kind: FilterKind,
    compacting_sample: impl FnOnce(&Compound, bool, &Compound) -> bool,
) -> Option<()> {
    let editor = session.editor;
    if editor.tank_magnet() && !matches!(slot, DIRECTION | ENABLED) {
        return None;
    }
    let policy = kind.resolve(settings);
    policy.normalize(settings);
    let value = |data: bool| Value::Byte(i8::from(data));
    let enabled = settings.get("enabled") != Some(&Value::Byte(0));
    let mode = filters::string(settings, "direction", "both");
    let primary = policy.primary;
    let all_tags = !policy.any_tag;
    let cycle = match slot {
        s if s < count && !(advanced && primary == Primary::Tags) => {
            if policy.list == ListMode::Storage {
                return None;
            }
            let replacement = if cursor.is_empty() {
                None
            } else {
                if editor.kind == Kind::Feeding && !feeding::edible(cursor) {
                    return None;
                }
                let mut stack = decode_stack(cursor)?;
                stack.insert("count".into(), Value::Int(1));
                if editor.kind == Kind::Compacting && !compacting_sample(&stack, advanced, settings)
                {
                    return None;
                }
                Some(stack)
            };
            let key = s.to_string();
            // Item and explicit fluid filters share a slot in the release.
            // An item edit (including clearing the slot) must also remove the
            // old direct fluid sample or it would continue voiding invisibly.
            if editor.kind == Kind::Void && settings.contains_key("filter_fluids") {
                filters::make_compound(settings, "filter_fluids")?.remove(&key);
            }
            let entries = filters::make_compound(settings, "filter_items")?;
            if let Some(stack) = replacement {
                entries.insert(key, Value::Compound(stack));
            } else {
                entries.remove(&key);
            }
            return Some(());
        }
        MODE => {
            policy.cycle_list(settings);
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
        DIRECTION if editor.kind == Kind::Void => {
            let FilterKind::Void { always, .. } = kind else {
                return None;
            };
            (
                "void_type",
                Value::String(policy.void_mode?.next(always).into()),
            )
        }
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
        PRIMARY if advanced => ("primary_match", Value::String(primary.next().into())),
        COMPONENTS if advanced && primary != Primary::Tags => (
            "match_components",
            value(!filters::flag(settings, "match_components")),
        ),
        DURABILITY if advanced && primary != Primary::Tags => (
            "match_durability",
            value(!filters::flag(settings, "match_durability")),
        ),
        TAG_MODE if advanced && primary == Primary::Tags => ("match_any_tag", value(all_tags)),
        s if (FIRST_TAG..RETURN).contains(&s) && advanced && primary == Primary::Tags => (
            "tag_keys",
            session.pickers[0].toggled(settings, s - FIRST_TAG, TAGS_PER_PAGE)?,
        ),
        _ => return None,
    };
    settings.insert(cycle.0.into(), cycle.1);
    kind.resolve(settings).normalize(settings);
    Some(())
}

#[cfg(test)]
mod compacting_sample_tests {
    use super::*;

    fn session(kind: Kind) -> Session {
        Session {
            editor: Editor {
                view: View::decode(&[0; View::CONTEXT_LEN]).unwrap(),
                upgrade: 0,
                kind,
                id: 0,
            },
            world: 0,
            owner: String::new(),
            opened: false,
            linked_upgrade: None,
            pickers: [TagPicker::default(), TagPicker::default()],
            sample_slots: 2,
            hopper_sample_slots: [0; 2],
        }
    }

    fn stack(id: &str, count: i32) -> Compound {
        Compound::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ])
    }

    fn edit(
        settings: &mut Compound,
        slot: usize,
        advanced: bool,
        cursor: &[u8],
        session: &Session,
        lookup: impl FnOnce(&Compound, bool, &Compound) -> bool,
    ) -> Option<()> {
        let kind = if session.editor.kind == Kind::Filter {
            FilterKind::Contents
        } else {
            FilterKind::Items
        };
        change(settings, slot, (2, advanced), cursor, session, kind, lookup)
    }

    fn sample(settings: &Compound) -> Option<&Compound> {
        filters::compound(filters::compound(settings, "filter_items")?, "0")
    }

    fn catalog(stack: &Compound, advanced: bool, settings: &Compound) -> bool {
        // The reversible controls are the checked-in compacting-shapes
        // fixture: 1x2 flint, and 3x1 blaze powder on Advanced only.
        assert_eq!(stack.get("count"), Some(&Value::Int(1)));
        match filters::item_id(stack) {
            Some("minecraft:flint") => true,
            Some("minecraft:blaze_powder") => advanced,
            // A standard 2x2 recipe without an unpacking recipe.
            Some("minecraft:sand") => filters::flag(settings, compacting::COMPACT_NON_UNCRAFTABLE),
            _ => false,
        }
    }

    #[test]
    fn compacting_refuses_a_sample_without_eligible_recipe_without_overwriting() {
        let session = session(Kind::Compacting);
        let mut settings = Compound::new();
        let flint = fastnbt::to_bytes(&stack("minecraft:flint", 8)).unwrap();
        let dirt = fastnbt::to_bytes(&stack("minecraft:dirt", 16)).unwrap();
        assert_eq!(
            edit(&mut settings, 0, false, &flint, &session, catalog),
            Some(())
        );
        assert_eq!(sample(&settings), Some(&stack("minecraft:flint", 1)));
        let before = settings.clone();
        assert_eq!(
            edit(&mut settings, 0, false, &dirt, &session, catalog),
            None
        );
        assert_eq!(settings, before);
    }

    #[test]
    fn compacting_distinguishes_basic_and_advanced_reversible_recipes() {
        let session = session(Kind::Compacting);
        let mut settings = Compound::new();
        let powder = fastnbt::to_bytes(&stack("minecraft:blaze_powder", 7)).unwrap();
        assert_eq!(
            edit(&mut settings, 0, false, &powder, &session, catalog),
            None
        );
        assert!(sample(&settings).is_none());
        assert_eq!(
            edit(&mut settings, 0, true, &powder, &session, catalog),
            Some(())
        );
        assert_eq!(sample(&settings), Some(&stack("minecraft:blaze_powder", 1)));
    }

    #[test]
    fn compacting_samples_follow_the_irreversible_recipe_toggle() {
        let session = session(Kind::Compacting);
        let mut settings = Compound::new();
        let sand = fastnbt::to_bytes(&stack("minecraft:sand", 4)).unwrap();
        assert_eq!(
            edit(&mut settings, 0, false, &sand, &session, catalog),
            None
        );
        assert!(sample(&settings).is_none());
        assert_eq!(
            edit(&mut settings, DIRECTION, false, &[], &session, catalog),
            Some(())
        );
        assert!(filters::flag(
            &settings,
            compacting::COMPACT_NON_UNCRAFTABLE
        ));
        assert_eq!(
            edit(&mut settings, 0, false, &sand, &session, catalog),
            Some(())
        );
        assert_eq!(sample(&settings), Some(&stack("minecraft:sand", 1)));
    }

    #[test]
    fn clearing_tag_modes_and_ordinary_filters_do_not_query_compacting_recipes() {
        let compacting_session = session(Kind::Compacting);
        let mut settings = Compound::new();
        let panic_lookup = |_: &Compound, _: bool, _: &Compound| panic!("unrelated recipe lookup");
        let flint = fastnbt::to_bytes(&stack("minecraft:flint", 8)).unwrap();
        let dirt = fastnbt::to_bytes(&stack("minecraft:dirt", 16)).unwrap();
        assert_eq!(
            edit(&mut settings, 0, true, &flint, &compacting_session, catalog),
            Some(())
        );
        assert_eq!(
            edit(
                &mut settings,
                0,
                true,
                &[],
                &compacting_session,
                panic_lookup
            ),
            Some(())
        );
        assert!(sample(&settings).is_none());
        for _ in 0..2 {
            assert_eq!(
                edit(
                    &mut settings,
                    PRIMARY,
                    true,
                    &[],
                    &compacting_session,
                    panic_lookup
                ),
                Some(())
            );
        }
        assert_eq!(Primary::read(&settings), Primary::Tags);
        let before = settings.clone();
        assert_eq!(
            edit(
                &mut settings,
                0,
                true,
                &dirt,
                &compacting_session,
                panic_lookup
            ),
            None
        );
        assert_eq!(settings, before);

        let ordinary = session(Kind::Filter);
        let mut settings = Compound::new();
        assert_eq!(
            edit(&mut settings, 0, false, &dirt, &ordinary, panic_lookup),
            Some(())
        );
        assert_eq!(sample(&settings), Some(&stack("minecraft:dirt", 1)));
    }
}
