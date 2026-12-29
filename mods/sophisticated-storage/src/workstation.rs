//! Installed workstations share a journaled result action and keep real inputs
//! on the upgrade item. Recipe previews never own physical items.
mod grid;

use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Player, Pos, RegistrationError, Registry,
    content::World,
    crafting, effects,
    entities::Entity,
    inventory_menu::{self, Access, Control, ManagedChange, ManagedSlots, Validity},
    mobs, multi_entity_cas,
    player_transactions::{self, SlotEdit, StackEdit},
    saved_data::{self, Key},
};

use crate::{
    API, MENU, STORAGE_ACCESS, View,
    double_chests::Container,
    filter_menu, filters,
    inventory::{Compound, Inventory, decode_stack, stack_limit},
    open_view,
    pages::{self, control_stack},
    stack_upgrades,
};

const DATA: &str = "minecraft:custom_data";
const FLAG: u64 = 1 << 62;
const SLOTS: usize = 54;
const BACK: usize = 0;
const PREVIOUS: usize = 1;
const NEXT: usize = 2;
const PAGE_BACK: usize = 3;
const PAGE_NEXT: usize = 4;
const REFILL: usize = 5;
const SHIFT: usize = 6;
const INPUTS: [usize; 9] = [10, 11, 12, 19, 20, 21, 28, 29, 30];
const RESULT: usize = 14;
const RECENT: [usize; 4] = [11, 12, 16, 17];
const FIRST_CHOICE: usize = 18;
const CHOICES_PER_PAGE: usize = SLOTS - FIRST_CHOICE;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Stonecutter,
    Crafting,
}

impl Kind {
    pub(crate) fn of(id: &str) -> Option<Self> {
        match id {
            "sophisticatedstorage:stonecutter_upgrade" => Some(Self::Stonecutter),
            "sophisticatedstorage:crafting_upgrade" => Some(Self::Crafting),
            _ => None,
        }
    }

    fn inputs(self) -> &'static [usize] {
        match self {
            Self::Stonecutter => &INPUTS[..1],
            Self::Crafting => &INPUTS,
        }
    }

    fn input_keys(self) -> &'static [&'static str] {
        match self {
            Self::Stonecutter => &["input"],
            Self::Crafting => &[
                "input0", "input1", "input2", "input3", "input4", "input5", "input6", "input7",
                "input8",
            ],
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Stonecutter => "sophisticatedstorage:stonecutter",
            Self::Crafting => "sophisticatedstorage:crafting",
        }
    }
}
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static RECENT_KEY: OnceLock<Key> = OnceLock::new();
static SESSIONS: LazyLock<Mutex<HashMap<u64, Session>>> = LazyLock::new(Mutex::default);
static HAS_SESSIONS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
type Pending = HashMap<usize, std::collections::HashSet<Pos>>;
static REFRESH: LazyLock<Mutex<Pending>> = LazyLock::new(Mutex::default);
static HAS_REFRESH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    crafting::require()?.require_selected_placement()?;
    inventory_menu::require_result_actions()?;
    player_transactions::require_archive_transfers()?;
    multi_entity_cas::require_menu()?;
    saved_data::require()?;
    mobs::require()?.require_extension(mobs::MobsExtension::Taming)?;
    effects::require()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let key = saved_data::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(registry, "stonecutter_recent_results")?;
    RECENT_KEY
        .set(key)
        .map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) fn is_editor(id: u64) -> bool {
    id & (3 << 62) == FLAG
}

fn count(stack: &Compound) -> Option<u32> {
    crate::cooking::count(stack)
}
fn bytes(stack: &Compound) -> Option<Vec<u8>> {
    fastnbt::to_bytes(stack).ok()
}
pub(crate) fn amount(stack: &Compound, n: u32) -> Option<Compound> {
    let mut stack = stack.clone();
    stack.insert("count".into(), Value::Int(i32::try_from(n).ok()?));
    Some(stack)
}

pub(crate) fn same_item(a: &Compound, b: &Compound) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(key, value)| key == "count" || b.get(key) == Some(value))
}

fn read_item(data: &Compound, key: &str) -> Option<Option<Compound>> {
    match data.get(key) {
        None => Some(None),
        Some(Value::Compound(item)) => {
            let mut item = item.clone();
            crate::inventory::normalize(&mut item);
            count(&item)?;
            filters::item_id(&item)?;
            Some(Some(item))
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
struct State {
    inputs: [Option<Compound>; 9],
    selected: Option<Compound>,
    selected_from: Option<String>,
    refill: bool,
    shift_storage: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            inputs: Default::default(),
            selected: None,
            selected_from: None,
            refill: false,
            shift_storage: true,
        }
    }
}

impl State {
    fn read(upgrade: &Compound, kind: Kind) -> Option<Self> {
        let Some(data) = filters::compound(upgrade, "components")
            .and_then(|components| filters::compound(components, DATA))
            .and_then(|custom| custom.get(kind.key()))
        else {
            return Some(Self::default());
        };
        let Value::Compound(data) = data else {
            return None;
        };
        let mut inputs = [const { None }; 9];
        for (cell, key) in inputs.iter_mut().zip(kind.input_keys()) {
            *cell = read_item(data, key)?;
        }
        // Only Stonecutter owns persistent selection. Crafting recipe choices
        // live in the open session and must not interpret opaque portable keys.
        let (selected, selected_from) = if kind == Kind::Stonecutter {
            let from = match data.get("selected_from") {
                Some(Value::String(id)) => Some(id.clone()),
                None => None,
                _ => return None,
            };
            (read_item(data, "selected")?, from)
        } else {
            (None, None)
        };
        Some(Self {
            inputs,
            selected,
            selected_from,
            refill: filters::flag(data, "refill"),
            shift_storage: data.get("shift_storage") != Some(&Value::Byte(0)),
        })
    }

    fn write(&self, upgrade: &mut Compound, kind: Kind) -> Option<()> {
        let custom = filters::make_compound(filters::make_compound(upgrade, "components")?, DATA)?;
        // This compound travels with the upgrade when uninstalled. Change only
        // the keys this editor owns, so editing or taking a result cannot erase
        // extension data. An incompatible existing value is not an empty grid.
        let data = filters::make_compound(custom, kind.key())?;
        data.insert("refill".into(), Value::Byte(i8::from(self.refill)));
        data.insert(
            "shift_storage".into(),
            Value::Byte(i8::from(self.shift_storage)),
        );
        for (&key, item) in kind.input_keys().iter().zip(&self.inputs) {
            if let Some(item) = item {
                data.insert(key.into(), Value::Compound(item.clone()));
            } else {
                data.remove(key);
            }
        }
        if kind == Kind::Stonecutter {
            if let Some(item) = &self.selected {
                data.insert("selected".into(), Value::Compound(item.clone()));
            } else {
                data.remove("selected");
            }
            if let Some(id) = &self.selected_from {
                data.insert("selected_from".into(), Value::String(id.clone()));
            } else {
                data.remove("selected_from");
            }
        }
        Some(())
    }

    fn choices(&self, world: World<'_>) -> Option<Vec<Compound>> {
        let Some(input) = &self.inputs[0] else {
            return Some(Vec::new());
        };
        let raw = bytes(&amount(input, 1)?)?;
        crafting::require()
            .ok()?
            .stonecutting_results(world, &raw, u16::MAX)?
            .into_iter()
            .map(|raw| decode_stack(&raw))
            .collect()
    }

    fn preview<'a>(&self, choices: &'a [Compound]) -> Option<&'a Compound> {
        if self.inputs[0].as_ref().and_then(filters::item_id) != self.selected_from.as_deref() {
            return None;
        }
        let selected = self.selected.as_ref()?;
        choices.iter().find(|choice| *choice == selected)
    }

    fn consume(
        &mut self,
        world: World<'_>,
        storage: &crate::blocks::Storage,
        inventory: &mut Inventory,
    ) -> Option<()> {
        let input = self.inputs[0].as_ref()?;
        let current = count(input)?;
        if self.refill && refill_storage(world, storage, inventory, input)? {
            return Some(());
        }
        self.inputs[0] = if current == 1 {
            None
        } else {
            Some(amount(input, current - 1)?)
        };
        Some(())
    }
}

// The local portable layout must not mistake a different workstation's
// own saved payload or an old vanilla container for the current editor.
// Preserve every unrelated annotation and use the existing State decoder.
pub(crate) fn valid_local_crafting_wrapper(upgrade: &Compound) -> bool {
    valid_local_wrapper(upgrade, Kind::Crafting, Kind::Stonecutter)
}

pub(crate) fn valid_local_stonecutter_wrapper(upgrade: &Compound) -> bool {
    valid_local_wrapper(upgrade, Kind::Stonecutter, Kind::Crafting)
}

fn valid_local_wrapper(upgrade: &Compound, kind: Kind, other: Kind) -> bool {
    if filters::item_id(upgrade).and_then(Kind::of) != Some(kind) {
        return false;
    }
    let custom = match upgrade.get("components") {
        None => None,
        Some(Value::Compound(components)) => {
            if [
                "minecraft:container",
                "minecraft:bundle_contents",
                "minecraft:block_entity_data",
                "minecraft:entity_data",
                // State::write materializes its positive owned compound. Do not
                // admit a removed component tombstone into the new local editor.
                "!minecraft:custom_data",
            ]
            .iter()
            .any(|key| components.contains_key(*key))
            {
                return false;
            }
            match components.get(DATA) {
                None => None,
                Some(Value::Compound(custom)) => Some(custom),
                _ => return false,
            }
        }
        _ => return false,
    };
    if let Some(custom) = custom {
        if custom.contains_key(other.key()) {
            return false;
        }
        if let Some(state) = custom.get(kind.key()) {
            let Value::Compound(state) = state else {
                return false;
            };
            if ["refill", "shift_storage"]
                .iter()
                .any(|key| !matches!(state.get(*key), None | Some(Value::Byte(0 | 1))))
            {
                return false;
            }
        }
    }
    State::read(upgrade, kind).is_some()
}

// Refill the real recipe input from one logical storage slot. A projected
// denomination is never an extra physical stack; only its exact bank quote
// may debit it. Unpartitioned inventories keep their existing exact matcher.
fn refill_storage(
    world: World<'_>,
    storage: &crate::blocks::Storage,
    inventory: &mut Inventory,
    input: &Compound,
) -> Option<bool> {
    if !crate::compression::has_mode(inventory.entity_data()) {
        return if inventory.count_matching(input) > 0 {
            inventory.debit_matching(input, 1).then_some(true)
        } else {
            Some(false)
        };
    }
    let base = stack_upgrades::base_limit(storage, inventory.entity_data());
    let requested = amount(input, 1)?;
    let raw = bytes(&requested)?;
    let slots =
        crate::compression::projection(world, inventory, base, 0..inventory.capacity(), false)?;
    for (index, item) in slots.iter().enumerate() {
        let Some(item) = item else { continue };
        if !same_item(&decode_stack(item)?, input) {
            continue;
        }
        let paid = if crate::compression::protected(inventory, index) {
            crate::compression::quote_take(world, inventory, base, index, &raw)?
        } else {
            inventory.take_one(index, Some(&raw))?
        };
        return (decode_stack(&paid)? == requested).then_some(true);
    }
    Some(false)
}

// Core keeps four recent stonecutter results per player and ingredient.
fn player_key(uuid: [u8; 16]) -> String {
    uuid.iter().map(|b| format!("{b:02x}")).collect()
}

fn history(world: World<'_>) -> Option<(Option<Vec<u8>>, Compound)> {
    let raw = player_transactions::require_archive_transfers()
        .ok()?
        .read(world, *RECENT_KEY.get()?)?;
    let data = match &raw {
        None => Compound::new(),
        Some(raw) => fastnbt::from_bytes(raw).ok()?,
    };
    Some((raw, data))
}

fn recent(data: &Compound, owner: &str, state: &State, choices: &[Compound]) -> Vec<Compound> {
    let list = state.inputs[0]
        .as_ref()
        .and_then(filters::item_id)
        .and_then(|id| filters::compound(data, owner)?.get(id));
    let Some(Value::List(list)) = list else {
        return Vec::new();
    };
    list.iter()
        .take(RECENT.len())
        .filter_map(|value| {
            let Value::String(id) = value else {
                return None;
            };
            choices
                .iter()
                .find(|item| filters::item_id(item) == Some(id))
                .cloned()
        })
        .collect()
}

// Each workstation transaction needs a distinct archive image, even when a
// refill leaves the grid unchanged and there is no new recent result.
fn advance(data: &mut Compound, crafts: u32) -> Option<()> {
    let sequence = match data.get("sequence") {
        None => 0,
        Some(Value::Long(n)) => *n,
        _ => return None,
    };
    data.insert(
        "sequence".into(),
        Value::Long(sequence.checked_add(i64::from(crafts))?),
    );
    Some(())
}

fn record(data: &mut Compound, owner: &str, input: &Compound, output: &Compound) -> Option<()> {
    let player = filters::make_compound(data, owner)?;
    let input = filters::item_id(input)?;
    let output = filters::item_id(output)?;
    let list = player
        .entry(input.into())
        .or_insert_with(|| Value::List(Vec::new()));
    let Value::List(list) = list else { return None };
    list.retain(|value| value != &Value::String(output.into()));
    list.insert(0, Value::String(output.into()));
    list.truncate(RECENT.len());
    Some(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Editor {
    view: View,
    index: u8,
    id: u64,
    kind: Kind,
}

impl Editor {
    fn encode(self) -> [u8; View::CONTEXT_LEN + 10] {
        let mut context = [0; View::CONTEXT_LEN + 10];
        context[..View::CONTEXT_LEN].copy_from_slice(&self.view.encode());
        context[View::CONTEXT_LEN] = self.index;
        context[View::CONTEXT_LEN + 1] = u8::from(self.kind == Kind::Crafting);
        context[View::CONTEXT_LEN + 2..].copy_from_slice(&self.id.to_le_bytes());
        context
    }

    fn decode(context: &[u8]) -> Option<Self> {
        let (view, tail) = context.split_at_checked(View::CONTEXT_LEN)?;
        let (&index, tail) = tail.split_first()?;
        let (&kind, id) = tail.split_first()?;
        let kind = match kind {
            0 => Kind::Stonecutter,
            1 => Kind::Crafting,
            _ => return None,
        };
        let id = u64::from_le_bytes(id.try_into().ok()?);
        is_editor(id).then_some(Self {
            view: View::decode(view)?,
            index,
            id,
            kind,
        })
    }
}

#[derive(Clone)]
struct Session {
    editor: Editor,
    world: usize,
    owner: String,
    uuid: String,
    state: State,
    recipes: grid::Recipes,
    choices: Vec<Compound>,
    recent: Vec<Compound>,
    page: usize,
}

fn session(id: u64) -> Option<Session> {
    SESSIONS.lock().ok()?.get(&id).cloned()
}

fn compressed_editor_authority(container: &Container, inventory: &Inventory, kind: Kind) -> bool {
    (crate::compression::ordinary_auxiliaries(container)
        && crate::compression::admits_view(container, inventory))
        || match kind {
            Kind::Crafting => {
                crate::compression::admits_ordinary_shulker_crafting(container, inventory)
            }
            Kind::Stonecutter => {
                crate::compression::admits_ordinary_shulker_stonecutter(container, inventory)
            }
        }
}

fn load(
    world: World<'_>,
    editor: Editor,
) -> Option<(Container, Inventory, Vec<Option<Compound>>, State)> {
    let container = Container::load(world, editor.view.position)?;
    if container.view(container.page(editor.view.page)?) != editor.view || container.blocked(world)
    {
        return None;
    }
    let inventory = container.inventory()?;
    if editor.view.compression && !compressed_editor_authority(&container, &inventory, editor.kind)
    {
        return None;
    }
    let upgrades = stack_upgrades::read_slots(
        inventory.entity_data(),
        crate::upgrade_slots::count(container.storage, inventory.entity_data()),
    )?;
    let upgrade = upgrades.get(usize::from(editor.index))?.as_ref()?;
    if filters::item_id(upgrade).and_then(Kind::of) != Some(editor.kind) {
        return None;
    }
    let state = State::read(upgrade, editor.kind)?;
    Some((container, inventory, upgrades, state))
}

fn access(kind: Kind) -> [Access; SLOTS] {
    let mut access = [Access {
        take: false,
        insert: false,
    }; SLOTS];
    for &slot in kind.inputs() {
        access[slot] = STORAGE_ACCESS;
    }
    access
}

fn projection(s: &Session, upgrades: &[Option<Compound>]) -> Option<Vec<Option<Vec<u8>>>> {
    let mut slots = vec![None; SLOTS];
    slots[BACK] = Some(control_stack("minecraft:barrel", "Back to Storage")?);
    if upgrades
        .iter()
        .filter(|upgrade| filter_menu::editable(upgrade.as_ref()))
        .count()
        > 1
    {
        slots[PREVIOUS] = Some(control_stack("minecraft:arrow", "Previous Upgrade")?);
        slots[NEXT] = Some(control_stack("minecraft:arrow", "Next Upgrade")?);
    }
    if s.page > 0 {
        slots[PAGE_BACK] = Some(control_stack("minecraft:arrow", "Previous Recipes")?);
    }
    if (s.page + 1) * CHOICES_PER_PAGE < s.choices.len() {
        slots[PAGE_NEXT] = Some(control_stack("minecraft:arrow", "Next Recipes")?);
    }
    slots[REFILL] = Some(control_stack(
        if s.state.refill {
            "minecraft:lime_dye"
        } else {
            "minecraft:red_dye"
        },
        if s.state.refill {
            "Refill Input On"
        } else {
            "Refill Input Off"
        },
    )?);
    slots[SHIFT] = Some(control_stack(
        if s.state.shift_storage {
            "minecraft:barrel"
        } else {
            "minecraft:chest"
        },
        if s.state.shift_storage {
            "Shift-click Into Storage"
        } else {
            "Shift-click Into Player Inventory"
        },
    )?);
    for (&slot, cell) in s.editor.kind.inputs().iter().zip(&s.state.inputs) {
        if let Some(input) = cell {
            slots[slot] = Some(bytes(input)?);
        }
    }
    if s.editor.kind == Kind::Crafting {
        if s.recipes.has_alternates() {
            slots[PAGE_BACK] = Some(control_stack("minecraft:arrow", "Previous Recipe")?);
            slots[PAGE_NEXT] = Some(control_stack("minecraft:arrow", "Next Recipe")?);
        }
        slots[RESULT] = s.recipes.selected().map(|recipe| recipe.result.clone());
        return Some(slots);
    }
    if let Some(result) = s.state.preview(&s.choices) {
        slots[RESULT] = Some(bytes(result)?);
    }
    for (slot, item) in RECENT.into_iter().zip(&s.recent) {
        slots[slot] = Some(bytes(item)?);
    }
    for (slot, item) in (FIRST_CHOICE..SLOTS).zip(s.choices.iter().skip(s.page * CHOICES_PER_PAGE))
    {
        slots[slot] = Some(bytes(item)?);
    }
    Some(slots)
}

fn update_session(world: World<'_>, s: &mut Session, state: State) -> Option<()> {
    if s.editor.kind == Kind::Crafting {
        s.recipes.update(world, &state)?;
        s.state = state;
        return Some(());
    }
    let (_, data) = history(world)?;
    s.choices = state.choices(world)?;
    s.recent = recent(&data, &s.uuid, &state, &s.choices);
    s.page = s
        .page
        .min(s.choices.len().div_ceil(CHOICES_PER_PAGE).saturating_sub(1));
    s.state = state;
    Some(())
}

pub(crate) fn open(
    world: World<'_>,
    player: &Player<'_>,
    view: View,
    index: u8,
    kind: Kind,
) -> bool {
    (|| {
        let (api, &menu) = (API.get()?, MENU.get()?);
        let editor = Editor {
            view,
            index,
            kind,
            id: FLAG | NEXT_ID.fetch_add(1, Ordering::Relaxed),
        };
        if !view.reachable(player) {
            return None;
        }
        let (_, _, upgrades, state) = load(world, editor)?;
        let uuid = player.with_entity_context(|_, entity| mobs::require().ok()?.uuid(entity))??;
        let mut s = Session {
            editor,
            world: world.id(),
            owner: player.name().into(),
            uuid: player_key(uuid),
            state: State::default(),
            recipes: grid::Recipes::default(),
            choices: Vec::new(),
            recent: Vec::new(),
            page: 0,
        };
        update_session(world, &mut s, state)?;
        let stacks = projection(&s, &upgrades)?;
        let controls: Vec<_> = (0..SLOTS)
            .filter(|slot| !kind.inputs().contains(slot))
            .map(|slot| Control {
                slot: slot as u8,
                tag: slot as u64,
            })
            .collect();
        HAS_SESSIONS.store(true, std::sync::atomic::Ordering::Relaxed);
        SESSIONS.lock().ok()?.insert(editor.id, s);
        let opened = api.menus.open(
            player,
            menu,
            editor.id,
            match kind {
                Kind::Stonecutter => "Stonecutter Upgrade",
                Kind::Crafting => "Crafting Upgrade",
            },
            ManagedSlots {
                world,
                access: &access(kind),
                controls: &controls,
                context: &editor.encode(),
            },
            || Some(stacks),
        );
        if !opened {
            SESSIONS.lock().ok()?.remove(&editor.id);
            return Some(false);
        }
        Some(inventory_menu::require_result_actions().ok()?.allow(
            player,
            menu,
            editor.id,
            1 << RESULT,
        ))
    })() == Some(true)
}

pub(crate) fn valid(event: &Validity<'_>) -> bool {
    let Some(editor) = Editor::decode(event.context) else {
        return false;
    };
    editor.id == event.inventory
        && editor.view.reachable(&event.player)
        && session(editor.id).is_some_and(|s| {
            s.editor == editor && s.world == event.world.id() && s.owner == event.player.name()
        })
        && load(event.world, editor).is_some()
}

pub(crate) fn accepts(context: &[u8], slot: u8, stack: &[u8]) -> Option<bool> {
    let editor = Editor::decode(context)?;
    Some(
        editor.kind.inputs().contains(&usize::from(slot))
            && crate::shulkers::allows_contents(editor.view.kind, stack),
    )
}

pub(crate) fn route(context: &[u8]) -> Option<u64> {
    Some(
        Editor::decode(context)?
            .kind
            .inputs()
            .iter()
            .fold(0, |mask, slot| mask | (1 << slot)),
    )
}

fn save(
    inventory: &mut Inventory,
    mut upgrades: Vec<Option<Compound>>,
    editor: Editor,
    state: &State,
) -> Option<()> {
    state.write(
        upgrades.get_mut(usize::from(editor.index))?.as_mut()?,
        editor.kind,
    )?;
    stack_upgrades::write_slots(inventory.entity_data_mut(), upgrades);
    Some(())
}

pub(crate) fn change(mut event: ManagedChange<'_>) {
    let mut apply = || {
        let editor = Editor::decode(event.context)?;
        if editor.id != event.change.inventory || session(editor.id).is_none() {
            return None;
        }
        let world = event.change.world;
        let (container, mut inventory, upgrades, mut state) = load(world, editor)?;
        let before: Vec<_> = event.change.before_slots()?.collect();
        let after: Vec<_> = event.change.slots().collect();
        if before.len() != SLOTS || after.len() != SLOTS || event.change.overflow().len() != 0 {
            return None;
        }
        let decode = |raw: Option<&[u8]>| match raw {
            Some(raw) => decode_stack(raw).map(Some),
            None => Some(None),
        };
        for (&slot, cell) in editor.kind.inputs().iter().zip(&mut state.inputs) {
            if decode(before[slot])? != *cell {
                return None;
            }
            if let Some(raw) = after[slot] {
                let info = API.get()?.stacks.info(raw)?;
                if info.count > info.max_count || !crate::shulkers::accepts(container.storage, raw)
                {
                    return None;
                }
            }
            *cell = decode(after[slot])?;
        }
        save(&mut inventory, upgrades, editor, &state)?;
        event
            .commit_external(|| container.commit(world, inventory))
            .then_some(())?;
        schedule(world, container.position);
        pages::schedule_refresh(world, container.position);
        Some(())
    };
    let _ = apply();
}

// Quick moves scan in reverse menu order. Crafting remainders use
// Inventory.add, which tries matching hands before other main slots.
pub(crate) fn player_insert(
    slots: &mut [Vec<u8>],
    result: &Compound,
    limit: u32,
    selected: Option<u8>,
) -> Option<u32> {
    let mut remaining = count(result)?;
    for empty in [false, true] {
        let hands = selected
            .filter(|_| !empty)
            .into_iter()
            .flat_map(|slot| [usize::from(slot), 40]);
        let main = (0..36).map(|i| if selected.is_some() { i } else { 35 - i });
        for index in hands.chain(main) {
            let raw = slots.get_mut(index)?;
            if raw.is_empty() != empty {
                continue;
            }
            let existing = if empty {
                0
            } else {
                let item = decode_stack(raw)?;
                if !same_item(&item, result) {
                    continue;
                }
                count(&item)?
            };
            let moved = remaining.min(limit.saturating_sub(existing));
            if moved == 0 {
                continue;
            }
            *raw = bytes(&amount(result, existing + moved)?)?;
            remaining -= moved;
            if remaining == 0 {
                return Some(0);
            }
        }
    }
    Some(remaining)
}

fn storage_insert(
    world: World<'_>,
    container: &Container,
    inventory: &mut Inventory,
    result: &[u8],
    native: u32,
    kind: Kind,
) -> Option<u32> {
    if !crate::shulkers::accepts(container.storage, result) {
        return None;
    }
    if crate::voiding::gui(inventory, container.storage, result) {
        return Some(0);
    }
    if crate::compression::has_mode(inventory.entity_data()) {
        if !compressed_editor_authority(container, inventory, kind) {
            return None;
        }
        return crate::compression::insert_workstation_result(
            world,
            container.storage,
            inventory,
            result,
            native,
        );
    }
    let limit = stack_limit(
        stack_upgrades::base_limit(container.storage, inventory.entity_data()),
        result,
        native,
    );
    inventory.insert(result, limit)?;
    crate::compacting::on_insert(world, container.storage, inventory, result, true);
    Some(0)
}

fn take(
    world: World<'_>,
    player: &Player<'_>,
    entity: Entity<'_>,
    s: &Session,
    loaded: (Container, Inventory, Vec<Option<Compound>>),
    quick: bool,
) -> Option<()> {
    let (container, inventory, upgrades) = loaded;
    let container = &container;
    let mut state = s.state.clone();
    let result = match s.editor.kind {
        Kind::Stonecutter => {
            let result = state.preview(&state.choices(world)?)?.clone();
            if s.state.preview(&s.choices) != Some(&result) {
                return None;
            }
            result
        }
        Kind::Crafting => decode_stack(&s.recipes.selected()?.result)?,
    };
    let raw = bytes(&result)?;
    let native = API.get()?.stacks.info(&raw)?.max_count;
    let transfer = player_transactions::require_archive_transfers().ok()?;
    let snapshot = transfer.snapshot(entity)?;
    let cursor = inventory_menu::require_cursor()
        .ok()?
        .get(player, *MENU.get()?, s.editor.id)?;
    if cursor != snapshot.cursor {
        return None;
    }
    let mut player_after = snapshot.slots.clone();
    let mut cursor_after = cursor.clone();
    let mut updated = inventory;
    let mut drops = Vec::new();
    let mut crafts = 0;
    let attempts = if !quick {
        1
    } else if state.refill || s.editor.kind == Kind::Crafting {
        native
    } else {
        count(state.inputs[0].as_ref()?)?
    };
    for _ in 0..attempts {
        let mut candidate = updated.clone();
        let mut next_state = state.clone();
        let mut next_player = player_after.clone();
        let mut next_drops = drops.clone();
        let consumed = match s.editor.kind {
            Kind::Stonecutter => next_state.consume(world, container.storage, &mut candidate),
            Kind::Crafting => s.recipes.consume(
                world,
                container.storage,
                &mut next_state,
                &mut candidate,
                (&mut next_player, snapshot.selected),
                &mut next_drops,
            ),
        };
        if consumed.is_none() {
            break;
        }
        let delivered = if quick {
            [state.shift_storage, !state.shift_storage]
                .into_iter()
                .any(|to_storage| {
                    if to_storage {
                        let mut trial = candidate.clone();
                        let Some(left) = storage_insert(
                            world,
                            container,
                            &mut trial,
                            &raw,
                            native,
                            s.editor.kind,
                        ) else {
                            return false;
                        };
                        if left != 0 {
                            // CraftingUpgradeContainer.ResultSlot drops its
                            // remaining output after the real recipe payment.
                            // Keep the split and its item publication in this
                            // same existing private menu result transaction.
                            if s.editor.kind != Kind::Crafting {
                                return false;
                            }
                            let mut spill = next_drops.clone();
                            if grid::overflow(&mut spill, &result, left, native).is_none() {
                                return false;
                            }
                            next_drops = spill;
                        }
                        candidate = trial;
                    } else {
                        let mut trial = next_player.clone();
                        if player_insert(&mut trial, &result, native, None) != Some(0) {
                            return false;
                        }
                        next_player = trial;
                    }
                    true
                })
        } else {
            let existing = if cursor_after.is_empty() {
                0
            } else {
                let item = decode_stack(&cursor_after)?;
                if !same_item(&item, &result) {
                    return None;
                }
                count(&item)?
            };
            let combined = existing.checked_add(count(&result)?)?;
            if combined > native {
                return None;
            }
            cursor_after = bytes(&amount(&result, combined)?)?;
            true
        };
        if !delivered {
            break;
        }
        updated = candidate;
        state = next_state;
        player_after = next_player;
        drops = next_drops;
        crafts += 1;
    }
    if crafts == 0 {
        return None;
    }
    save(&mut updated, upgrades, s.editor, &state)?;
    let (expected, mut recent) = history(world)?;
    advance(&mut recent, crafts)?;
    if s.editor.kind == Kind::Stonecutter {
        record(&mut recent, &s.uuid, s.state.inputs[0].as_ref()?, &result)?;
    }
    let replacement = fastnbt::to_bytes(&recent).ok()?;
    let key = *RECENT_KEY.get()?;
    let edits: Vec<_> = snapshot
        .slots
        .iter()
        .zip(&player_after)
        .enumerate()
        .filter(|(i, (before, after))| before != after || *i == usize::from(snapshot.selected))
        .map(|(i, (before, after))| SlotEdit {
            slot: i as u32,
            expected: before,
            replacement: after,
        })
        .collect();
    let outputs = drops.iter().map(bytes).collect::<Option<Vec<_>>>()?;
    let outputs = outputs.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let menu = (*MENU.get()?, s.editor.id);
    let cas = multi_entity_cas::require_menu().ok()?;
    let committed = container.commit_with(updated, |participants| {
        cas.compare(
            world,
            entity,
            multi_entity_cas::MenuEdit {
                menu,
                selected: snapshot.selected,
                cursor: StackEdit {
                    expected: &cursor,
                    replacement: &cursor_after,
                },
                slots: &edits,
                cells: participants,
                archive: Some(moddedmc_api::block_output::ArchiveEdit {
                    key,
                    expected: expected.as_deref(),
                    replacement: &replacement,
                }),
                drops: &outputs,
            },
        )
    });
    committed.then_some(())?;
    let pos = player.position();
    if s.editor.kind == Kind::Stonecutter
        && let Ok(effects) = effects::require()
    {
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z],
            "minecraft:ui.stonecutter.take_result",
            moddedmc_api::abi::SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
    container.update_comparators(world);
    if container.storage.is_limited() {
        crate::limited_visual::changed(world, container.position);
    }
    pages::schedule_refresh(world, container.position);
    refresh(world, container.position);
    Some(())
}

pub(crate) fn action(
    world: World<'_>,
    player: &Player<'_>,
    entity: Entity<'_>,
    tag: u64,
    id: u64,
    quick: bool,
) -> Option<()> {
    let mut s = session(id)?;
    let editor = s.editor;
    if s.world != world.id() || s.owner != player.name() || !editor.view.reachable(player) {
        return None;
    }
    let cursor = inventory_menu::require_cursor()
        .ok()?
        .get(player, *MENU.get()?, id)?;
    let (container, mut inventory, upgrades, mut state) = load(world, editor)?;
    if state != s.state {
        refresh(world, container.position);
        return None;
    }
    let slot = usize::try_from(tag).ok()?;
    if slot == RESULT {
        return take(
            world,
            player,
            entity,
            &s,
            (container, inventory, upgrades),
            quick,
        );
    }
    if quick || !cursor.is_empty() {
        return None;
    }
    match slot {
        BACK => {
            return open_view(world, player, container.page(editor.view.page)?, &container)
                .then_some(());
        }
        PREVIOUS | NEXT => {
            return filter_menu::open_adjacent(
                world,
                player,
                editor.view,
                editor.index,
                slot == NEXT,
                &upgrades,
            );
        }
        PAGE_BACK | PAGE_NEXT => {
            if editor.kind == Kind::Crafting {
                s.recipes.cycle(slot == PAGE_NEXT)?;
            } else if slot == PAGE_BACK {
                s.page = s.page.saturating_sub(1);
            } else {
                s.page = s.page.saturating_add(1);
            }
            update_session(world, &mut s, state)?;
            publish(world, s, &container, &upgrades)?;
            return Some(());
        }
        REFILL => state.refill = !state.refill,
        SHIFT => state.shift_storage = !state.shift_storage,
        _ if editor.kind == Kind::Crafting => return None,
        _ => {
            let selected = if let Some(index) = RECENT.iter().position(|&i| i == slot) {
                s.recent.get(index)?
            } else {
                s.choices
                    .get(s.page * CHOICES_PER_PAGE + slot.checked_sub(FIRST_CHOICE)?)?
            };
            let live = state.choices(world)?;
            if !live.contains(selected) {
                refresh(world, container.position);
                return None;
            }
            state.selected = Some(selected.clone());
            state.selected_from = Some(filters::item_id(state.inputs[0].as_ref()?)?.to_owned());
        }
    }
    save(&mut inventory, upgrades, editor, &state)?;
    container.commit(world, inventory).then_some(())?;
    pages::schedule_refresh(world, container.position);
    refresh(world, container.position);
    Some(())
}

fn publish(
    world: World<'_>,
    s: Session,
    container: &Container,
    upgrades: &[Option<Compound>],
) -> Option<()> {
    let stacks = projection(&s, upgrades)?;
    API.get()?
        .menus
        .mutate(
            world,
            *MENU.get()?,
            s.editor.id,
            &access(s.editor.kind),
            &stacks,
            || container.unchanged(world),
        )
        .then_some(())?;
    HAS_SESSIONS.store(true, std::sync::atomic::Ordering::Relaxed);
    SESSIONS.lock().ok()?.insert(s.editor.id, s);
    Some(())
}

fn schedule(world: World<'_>, pos: Pos) {
    if let Ok(mut pending) = REFRESH.lock() {
        pending.entry(world.id()).or_default().insert(pos);
        HAS_REFRESH.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn refresh(world: World<'_>, pos: Pos) {
    let sessions = SESSIONS
        .lock()
        .map(|sessions| {
            sessions
                .values()
                .filter(|s| s.world == world.id() && s.editor.view.position == pos)
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
        return;
    };
    for mut s in sessions {
        if !api.menus.is_open(world, menu, s.editor.id) {
            continue;
        }
        let Some((container, _, upgrades, state)) = load(world, s.editor) else {
            continue;
        };
        if update_session(world, &mut s, state).is_none()
            || publish(world, s, &container, &upgrades).is_none()
        {
            schedule(world, pos);
        }
    }
}

pub(crate) fn tick(world: World<'_>, time: u64) {
    if HAS_REFRESH.load(std::sync::atomic::Ordering::Relaxed) {
        let pending = REFRESH.lock().ok().and_then(|mut pending| {
            let removed = pending.remove(&world.id());
            if pending.is_empty() {
                HAS_REFRESH.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            removed
        });
        for pos in pending.into_iter().flatten() {
            refresh(world, pos);
        }
    }
    if time.is_multiple_of(20) && HAS_SESSIONS.load(std::sync::atomic::Ordering::Relaxed) {
        let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
            return;
        };
        let ids = SESSIONS
            .lock()
            .map(|sessions| {
                if sessions.is_empty() {
                    HAS_SESSIONS.store(false, std::sync::atomic::Ordering::Relaxed);
                    return Vec::new();
                }
                sessions
                    .values()
                    .filter(|s| s.world == world.id())
                    .map(|s| s.editor.id)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for id in ids {
            if !api.menus.is_open(world, menu, id)
                && let Ok(mut sessions) = SESSIONS.lock()
            {
                sessions.remove(&id);
            }
        }
    }
}

#[cfg(test)]
mod custody_tests {
    use super::*;

    #[test]
    fn editing_both_workstations_keeps_extensions_and_clears_owned_cells()
    -> Result<(), &'static str> {
        for kind in [Kind::Stonecutter, Kind::Crafting] {
            let stock = Compound::from([
                (
                    "id".into(),
                    Value::String("minecraft:black_concrete".into()),
                ),
                ("count".into(), Value::Int(3)),
            ]);
            let marker = Value::Compound(Compound::from([("revision".into(), Value::Int(71))]));
            let (choice, source) = if kind == Kind::Stonecutter {
                (
                    Value::Compound(stock.clone()),
                    Value::String("minecraft:black_concrete".into()),
                )
            } else {
                (Value::String("extension-choice".into()), Value::Int(73))
            };
            let mut upgrade = Compound::from([(
                "components".into(),
                Value::Compound(Compound::from([(
                    DATA.into(),
                    Value::Compound(Compound::from([
                        ("carrier".into(), Value::Int(72)),
                        (
                            kind.key().into(),
                            Value::Compound(Compound::from([
                                ("extension".into(), marker.clone()),
                                (kind.input_keys()[0].into(), Value::Compound(stock.clone())),
                                ("selected".into(), choice.clone()),
                                ("selected_from".into(), source.clone()),
                            ])),
                        ),
                    ])),
                )])),
            )]);
            let mut edited = State::read(&upgrade, kind).ok_or("portable fixture must decode")?;
            assert_eq!(edited.inputs[0].as_ref(), Some(&stock));
            if kind == Kind::Stonecutter {
                assert_eq!(edited.selected.as_ref(), Some(&stock));
                assert_eq!(
                    edited.selected_from.as_deref(),
                    Some("minecraft:black_concrete")
                );
            } else {
                assert!(edited.selected.is_none());
                assert!(edited.selected_from.is_none());
            }
            edited.inputs[0] = None;
            edited.selected = None;
            edited.selected_from = None;
            edited.refill = true;
            assert_eq!(edited.write(&mut upgrade, kind), Some(()));
            let custom = filters::compound(&upgrade, "components")
                .and_then(|components| filters::compound(components, DATA));
            assert_eq!(
                custom.and_then(|custom| custom.get("carrier")),
                Some(&Value::Int(72))
            );
            let data = custom.and_then(|custom| filters::compound(custom, kind.key()));
            assert_eq!(data.and_then(|data| data.get("extension")), Some(&marker));
            assert!(
                data.and_then(|data| data.get(kind.input_keys()[0]))
                    .is_none()
            );
            if kind == Kind::Stonecutter {
                assert!(data.and_then(|data| data.get("selected")).is_none());
                assert!(data.and_then(|data| data.get("selected_from")).is_none());
            } else {
                assert_eq!(data.and_then(|data| data.get("selected")), Some(&choice));
                assert_eq!(
                    data.and_then(|data| data.get("selected_from")),
                    Some(&source)
                );
            }
            assert_eq!(State::read(&upgrade, kind), Some(edited));
        }
        Ok(())
    }

    #[test]
    fn malformed_installed_payload_is_not_replaced() {
        let kind = Kind::Stonecutter;
        let mut upgrade = Compound::from([(
            "components".into(),
            Value::Compound(Compound::from([(
                DATA.into(),
                Value::Compound(Compound::from([(
                    kind.key().into(),
                    Value::String("opaque payload".into()),
                )])),
            )])),
        )]);
        let original = upgrade.clone();
        assert!(State::read(&upgrade, kind).is_none());
        assert!(State::default().write(&mut upgrade, kind).is_none());
        assert_eq!(upgrade, original);
    }
}
