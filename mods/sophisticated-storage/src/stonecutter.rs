//! Installed stonecutter: persistent input, native result choices and exact
//! transactional output delivery. Recipe previews never own physical items.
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
    player_transactions::{self, ArchiveEdit, CellEdit, SlotEdit, StackEdit},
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

pub(crate) const ID: &str = "sophisticatedstorage:stonecutter_upgrade";
const DATA: &str = "minecraft:custom_data";
const STATE: &str = "sophisticatedstorage:stonecutter";
const FLAG: u64 = 1 << 62;
const SLOTS: usize = 54;
const BACK: usize = 0;
const PREVIOUS: usize = 1;
const NEXT: usize = 2;
const PAGE_BACK: usize = 3;
const PAGE_NEXT: usize = 4;
const REFILL: usize = 5;
const SHIFT: usize = 6;
const INPUT: usize = 10;
const RESULT: usize = 14;
const RECENT: [usize; 4] = [11, 12, 16, 17];
const FIRST_CHOICE: usize = 18;
const CHOICES_PER_PAGE: usize = SLOTS - FIRST_CHOICE;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static RECENT_KEY: OnceLock<Key> = OnceLock::new();
static SESSIONS: LazyLock<Mutex<HashMap<u64, Session>>> = LazyLock::new(Mutex::default);
type Pending = HashMap<usize, std::collections::HashSet<Pos>>;
static REFRESH: LazyLock<Mutex<Pending>> = LazyLock::new(Mutex::default);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    crafting::require()?;
    inventory_menu::require_result_actions()?;
    player_transactions::require_archive_transfers()?;
    player_transactions::require_archive_cell_transfers()?;
    multi_entity_cas::require_player()?;
    multi_entity_cas::require_archive()?;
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
fn amount(stack: &Compound, n: u32) -> Option<Compound> {
    let mut stack = stack.clone();
    stack.insert("count".into(), Value::Int(i32::try_from(n).ok()?));
    Some(stack)
}

fn same_item(a: &Compound, b: &Compound) -> bool {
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
    input: Option<Compound>,
    selected: Option<Compound>,
    selected_from: Option<String>,
    refill: bool,
    shift_storage: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            input: None,
            selected: None,
            selected_from: None,
            refill: false,
            shift_storage: true,
        }
    }
}

impl State {
    fn read(upgrade: &Compound) -> Option<Self> {
        let Some(data) = filters::compound(upgrade, "components")
            .and_then(|components| filters::compound(components, DATA))
            .and_then(|custom| custom.get(STATE))
        else {
            return Some(Self::default());
        };
        let Value::Compound(data) = data else {
            return None;
        };
        Some(Self {
            input: read_item(data, "input")?,
            selected: read_item(data, "selected")?,
            selected_from: match data.get("selected_from") {
                Some(Value::String(id)) => Some(id.clone()),
                None => None,
                _ => return None,
            },
            refill: filters::flag(data, "refill"),
            shift_storage: data.get("shift_storage") != Some(&Value::Byte(0)),
        })
    }

    fn write(&self, upgrade: &mut Compound) -> Option<()> {
        let custom = filters::make_compound(filters::make_compound(upgrade, "components")?, DATA)?;
        let mut data = Compound::from([
            ("refill".into(), Value::Byte(i8::from(self.refill))),
            (
                "shift_storage".into(),
                Value::Byte(i8::from(self.shift_storage)),
            ),
        ]);
        for (key, item) in [("input", &self.input), ("selected", &self.selected)] {
            if let Some(item) = item {
                data.insert(key.into(), Value::Compound(item.clone()));
            }
        }
        if let Some(id) = &self.selected_from {
            data.insert("selected_from".into(), Value::String(id.clone()));
        }
        custom.insert(STATE.into(), Value::Compound(data));
        Some(())
    }

    fn choices(&self, world: World<'_>) -> Option<Vec<Compound>> {
        let Some(input) = &self.input else {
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
        if self.input.as_ref().and_then(filters::item_id) != self.selected_from.as_deref() {
            return None;
        }
        let selected = self.selected.as_ref()?;
        choices.iter().find(|choice| *choice == selected)
    }

    fn consume(&mut self, inventory: &mut Inventory) -> Option<()> {
        let input = self.input.as_ref()?;
        let current = count(input)?;
        if self.refill && inventory.count_matching(input) != 0 {
            return inventory.debit_matching(input, 1).then_some(());
        }
        self.input = if current == 1 {
            None
        } else {
            Some(amount(input, current - 1)?)
        };
        Some(())
    }
}

// Core keeps four recent results per player and ingredient. A sequence records
// actual crafts even if the same result stays at the front of the recent list.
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
    let list = state
        .input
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

fn record(
    data: &mut Compound,
    owner: &str,
    input: &Compound,
    output: &Compound,
    crafts: u32,
) -> Option<()> {
    let sequence = match data.get("sequence") {
        None => 0,
        Some(Value::Long(n)) => *n,
        _ => return None,
    };
    data.insert(
        "sequence".into(),
        Value::Long(sequence.checked_add(i64::from(crafts))?),
    );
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
}

impl Editor {
    fn encode(self) -> [u8; View::CONTEXT_LEN + 9] {
        let mut context = [0; View::CONTEXT_LEN + 9];
        context[..View::CONTEXT_LEN].copy_from_slice(&self.view.encode());
        context[View::CONTEXT_LEN] = self.index;
        context[View::CONTEXT_LEN + 1..].copy_from_slice(&self.id.to_le_bytes());
        context
    }

    fn decode(context: &[u8]) -> Option<Self> {
        let (view, tail) = context.split_at_checked(View::CONTEXT_LEN)?;
        let (&index, id) = tail.split_first()?;
        let id = u64::from_le_bytes(id.try_into().ok()?);
        is_editor(id).then_some(Self {
            view: View::decode(view)?,
            index,
            id,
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
    choices: Vec<Compound>,
    recent: Vec<Compound>,
    page: usize,
}

fn session(id: u64) -> Option<Session> {
    SESSIONS.lock().ok()?.get(&id).cloned()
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
    let upgrades = stack_upgrades::read_slots(
        inventory.entity_data(),
        crate::upgrade_slots::count(container.storage, inventory.entity_data()),
    )?;
    let upgrade = upgrades.get(usize::from(editor.index))?.as_ref()?;
    if filters::item_id(upgrade) != Some(ID) {
        return None;
    }
    let state = State::read(upgrade)?;
    Some((container, inventory, upgrades, state))
}

fn access() -> [Access; SLOTS] {
    let mut access = [Access {
        take: false,
        insert: false,
    }; SLOTS];
    access[INPUT] = STORAGE_ACCESS;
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
    if let Some(input) = &s.state.input {
        slots[INPUT] = Some(bytes(input)?);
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
    let (_, data) = history(world)?;
    s.choices = state.choices(world)?;
    s.recent = recent(&data, &s.uuid, &state, &s.choices);
    s.page = s
        .page
        .min(s.choices.len().div_ceil(CHOICES_PER_PAGE).saturating_sub(1));
    s.state = state;
    Some(())
}

pub(crate) fn open(world: World<'_>, player: &Player<'_>, view: View, index: u8) -> bool {
    (|| {
        let (api, &menu) = (API.get()?, MENU.get()?);
        let editor = Editor {
            view,
            index,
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
            choices: Vec::new(),
            recent: Vec::new(),
            page: 0,
        };
        update_session(world, &mut s, state)?;
        let stacks = projection(&s, &upgrades)?;
        let controls: Vec<_> = (0..SLOTS)
            .filter(|slot| *slot != INPUT)
            .map(|slot| Control {
                slot: slot as u8,
                tag: slot as u64,
            })
            .collect();
        SESSIONS.lock().ok()?.insert(editor.id, s);
        let opened = api.menus.open(
            player,
            menu,
            editor.id,
            "Stonecutter Upgrade",
            ManagedSlots {
                world,
                access: &access(),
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

pub(crate) fn accepts(context: &[u8], slot: u8) -> Option<bool> {
    Editor::decode(context)?;
    Some(usize::from(slot) == INPUT)
}

pub(crate) fn route(context: &[u8]) -> Option<u64> {
    Editor::decode(context).map(|_| 1 << INPUT)
}

fn save(
    inventory: &mut Inventory,
    mut upgrades: Vec<Option<Compound>>,
    editor: Editor,
    state: &State,
) -> Option<()> {
    state.write(upgrades.get_mut(usize::from(editor.index))?.as_mut()?)?;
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
        if decode(before[INPUT])? != state.input {
            return None;
        }
        let next = decode(after[INPUT])?;
        if let Some(item) = &next {
            let info = API.get()?.stacks.info(&bytes(item)?)?;
            if count(item)? > info.max_count {
                return None;
            }
        }
        state.input = next;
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

fn player_insert(slots: &mut [Vec<u8>], result: &Compound, limit: u32) -> Option<()> {
    let mut remaining = count(result)?;
    // Vanilla player quick moves fill matching stacks, then empty slots.
    for empty in [false, true] {
        for raw in slots.iter_mut().rev() {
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
                return Some(());
            }
        }
    }
    None
}

fn storage_insert(
    world: World<'_>,
    container: &Container,
    inventory: &mut Inventory,
    result: &[u8],
    native: u32,
) -> Option<()> {
    if !crate::shulkers::accepts(container.storage, result) {
        return None;
    }
    if crate::voiding::gui(inventory, container.storage, result) {
        return Some(());
    }
    let limit = stack_limit(
        stack_upgrades::base_limit(container.storage, inventory.entity_data()),
        result,
        native,
    );
    inventory.insert(result, limit)?;
    crate::compacting::on_insert(world, container.storage, inventory, result, true);
    Some(())
}

fn secondary_unchanged(container: &Container, before: &Inventory, after: &Inventory) -> bool {
    if container.other.is_none() {
        return true;
    }
    let range = container.primary_slots()..container.slots();
    before
        .page_stacks(range.clone())
        .zip(after.page_stacks(range))
        .is_some_and(|(a, b)| {
            a.iter().zip(b).all(|(a, b)| {
                a.as_deref().and_then(decode_stack) == b.as_deref().and_then(decode_stack)
            })
        })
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
    let result = state.preview(&state.choices(world)?)?.clone();
    if s.state.preview(&s.choices) != Some(&result) {
        return None;
    }
    let original_input = state.input.clone()?;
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
    let mut updated = inventory.clone();
    let mut crafts = 0;
    let attempts = if !quick {
        1
    } else if state.refill {
        native
    } else {
        count(&original_input)?
    };
    for _ in 0..attempts {
        if state.input.is_none() {
            break;
        }
        let mut candidate = updated.clone();
        let mut next_state = state.clone();
        let mut next_player = player_after.clone();
        if next_state.consume(&mut candidate).is_none() {
            break;
        }
        let delivered = if quick {
            [state.shift_storage, !state.shift_storage]
                .into_iter()
                .any(|to_storage| {
                    if to_storage {
                        let mut trial = candidate.clone();
                        if storage_insert(world, container, &mut trial, &raw, native).is_none() {
                            return false;
                        }
                        candidate = trial;
                    } else {
                        let mut trial = next_player.clone();
                        if player_insert(&mut trial[..36], &result, native).is_none() {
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
        crafts += 1;
    }
    if crafts == 0 {
        return None;
    }
    // The one-cell cursor transaction cannot debit a secondary cell. Refuse
    // that case rather than splitting an otherwise atomic recipe/refill.
    if !quick && !secondary_unchanged(container, &inventory, &updated) {
        player.action_bar("This result needs a paired-chest refill transaction.");
        return None;
    }
    save(&mut updated, upgrades, s.editor, &state)?;
    let (expected, mut recent) = history(world)?;
    record(&mut recent, &s.uuid, &original_input, &result, crafts)?;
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
    let committed = container.commit_with(updated, |participants| {
        if quick && participants.len() > 1 {
            if snapshot.slots == player_after {
                return multi_entity_cas::require_archive().is_ok_and(|cas| {
                    cas.compare_archive(
                        world,
                        participants,
                        moddedmc_api::block_output::ArchiveEdit {
                            key,
                            expected: expected.as_deref(),
                            replacement: &replacement,
                        },
                    )
                });
            }
            return multi_entity_cas::require_player().is_ok_and(|cas| {
                cas.compare_player(
                    world,
                    entity,
                    &edits,
                    participants,
                    Some(moddedmc_api::block_output::ArchiveEdit {
                        key,
                        expected: expected.as_deref(),
                        replacement: &replacement,
                    }),
                )
            });
        }
        let Some(primary) = participants.first() else {
            return false;
        };
        if !container.unchanged(world) {
            return false;
        }
        player_transactions::require_archive_cell_transfers().is_ok_and(|cas| {
            cas.compare(
                world,
                entity,
                ArchiveEdit {
                    key,
                    expected: expected.as_deref(),
                    replacement: &replacement,
                    slots: &edits,
                    selected: Some(snapshot.selected),
                    selected_after: None,
                    cursor: Some(StackEdit {
                        expected: &cursor,
                        replacement: &cursor_after,
                    }),
                    item: None,
                },
                CellEdit {
                    position: primary.position,
                    state: primary.expected.state,
                    incarnation: primary.expected.incarnation,
                    expected: Some(&primary.expected.nbt),
                    replacement_state: primary.expected.state,
                    replacement: Some(primary.replacement),
                },
            )
        })
    });
    committed.then_some(())?;
    let pos = player.position();
    if let Ok(effects) = effects::require() {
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
            s.page = if slot == PAGE_BACK {
                s.page.saturating_sub(1)
            } else {
                s.page.saturating_add(1)
            };
            update_session(world, &mut s, state)?;
            publish(world, s, &container, &upgrades)?;
            return Some(());
        }
        REFILL => state.refill = !state.refill,
        SHIFT => state.shift_storage = !state.shift_storage,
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
            state.selected_from = Some(filters::item_id(state.input.as_ref()?)?.to_owned());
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
        .mutate(world, *MENU.get()?, s.editor.id, &access(), &stacks, || {
            container.unchanged(world)
        })
        .then_some(())?;
    SESSIONS.lock().ok()?.insert(s.editor.id, s);
    Some(())
}

fn schedule(world: World<'_>, pos: Pos) {
    if let Ok(mut pending) = REFRESH.lock() {
        pending.entry(world.id()).or_default().insert(pos);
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
    let pending = REFRESH
        .lock()
        .ok()
        .and_then(|mut pending| pending.remove(&world.id()));
    for pos in pending.into_iter().flatten() {
        refresh(world, pos);
    }
    if time.is_multiple_of(20) {
        let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
            return;
        };
        let ids = SESSIONS
            .lock()
            .map(|sessions| {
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
mod tests {
    use super::*;

    fn item(id: &str, count: i32) -> Compound {
        Compound::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ])
    }

    #[test]
    fn exact_refill_and_state_roundtrip() {
        let mut input = item("minecraft:stone", 1);
        input.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("sample".into(), Value::Int(1))])),
            )])),
        );
        let mut inventory = Inventory::read(&bytes(&Compound::new()).unwrap(), 3).unwrap();
        inventory.insert(&bytes(&input).unwrap(), 64).unwrap();
        inventory
            .insert(&bytes(&item("minecraft:stone", 2)).unwrap(), 64)
            .unwrap();
        let mut state = State {
            input: Some(input.clone()),
            selected: Some(item("minecraft:stone_slab", 2)),
            selected_from: Some("minecraft:stone".into()),
            refill: true,
            shift_storage: false,
        };
        state.consume(&mut inventory).unwrap();
        assert_eq!(state.input, Some(input.clone()));
        assert_eq!(inventory.count_matching(&input), 0);
        state.consume(&mut inventory).unwrap();
        assert!(state.input.is_none());
        assert_eq!(inventory.count_matching(&item("minecraft:stone", 1)), 2);
        let mut upgrade = item(ID, 1);
        state.write(&mut upgrade).unwrap();
        assert_eq!(State::read(&upgrade), Some(state));
    }

    #[test]
    fn selection_does_not_transfer_to_unselected_ingredient() {
        let result = item("minecraft:stone_slab", 2);
        let choices = [result.clone()];
        let mut state = State {
            input: Some(item("minecraft:stone", 1)),
            selected: Some(result),
            selected_from: Some("minecraft:stone".into()),
            ..State::default()
        };
        assert!(state.preview(&choices).is_some());
        state.input = Some(item("minecraft:andesite", 1));
        assert!(state.preview(&choices).is_none());
        state.input = Some(item("minecraft:stone", 1));
        assert!(state.preview(&choices).is_some());
    }

    #[test]
    fn recent_results_are_per_player_and_bounded() {
        let mut data = Compound::new();
        let input = item("minecraft:stone", 1);
        let choices: Vec<_> = (0..5)
            .map(|i| item(&format!("test:result_{i}"), 1))
            .collect();
        for output in &choices {
            record(&mut data, "player", &input, output, 1).unwrap();
        }
        record(&mut data, "player", &input, &choices[2], 3).unwrap();
        let state = State {
            input: Some(input),
            ..State::default()
        };
        assert_eq!(
            recent(&data, "player", &state, &choices),
            vec![
                choices[2].clone(),
                choices[4].clone(),
                choices[3].clone(),
                choices[1].clone()
            ]
        );
        assert!(recent(&data, "other", &state, &choices).is_empty());
        assert_eq!(data.get("sequence"), Some(&Value::Long(8)));
    }
}
