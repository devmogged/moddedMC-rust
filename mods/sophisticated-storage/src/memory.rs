//! Player-authored slot filters, independent of the storage lock.
use crate::{filters::item_id, inventory::Compound};
use fastnbt::Value;

const KEY: &str = "sophisticatedstorage:memorySlots";
const NO_SORT: &str = "sophisticatedstorage:noSortSlots";
const NO_SORT_COLOR: &str = "sophisticatedstorage:noSortColor";

fn no_sort_color(data: &Compound) -> sophisticated_template_data::NoSortColor {
    match data.get(NO_SORT_COLOR) {
        Some(Value::String(name)) => {
            sophisticated_template_data::NoSortColor::from_name(name).unwrap_or_default()
        }
        _ => Default::default(),
    }
}

fn set_no_sort_color(data: &mut Compound, color: sophisticated_template_data::NoSortColor) {
    if color == Default::default() {
        data.remove(NO_SORT_COLOR);
    } else {
        data.insert(NO_SORT_COLOR.into(), Value::String(color.name().into()));
    }
}

pub(crate) fn no_sort_slots(data: &Compound) -> impl Iterator<Item = usize> + '_ {
    let slots: &[i32] = match data.get(NO_SORT) {
        Some(Value::IntArray(slots)) => slots,
        _ => &[],
    };
    slots.iter().filter_map(|&slot| usize::try_from(slot).ok())
}

fn set_no_sort(data: &mut Compound, slots: impl IntoIterator<Item = usize>) {
    data.insert(
        NO_SORT.into(),
        Value::IntArray(fastnbt::IntArray::new(
            slots
                .into_iter()
                .filter_map(|slot| i32::try_from(slot).ok())
                .collect(),
        )),
    );
}

pub(crate) fn append_no_sort(data: &mut Compound, other: &Compound, offset: usize) {
    if !data.contains_key(NO_SORT) && !other.contains_key(NO_SORT) {
        return;
    }
    let slots: Vec<_> = no_sort_slots(data)
        .chain(no_sort_slots(other).filter_map(|slot| slot.checked_add(offset)))
        .collect();
    set_no_sort(data, slots);
}

pub(crate) fn take_no_sort_tail(data: &mut Compound, head: &mut Compound, offset: usize) {
    if !head.contains_key(NO_SORT) {
        return;
    }
    let (head_slots, tail): (Vec<_>, Vec<_>) = no_sort_slots(head).partition(|&slot| slot < offset);
    set_no_sort(head, head_slots);
    set_no_sort(data, tail.into_iter().map(|slot| slot - offset));
}

fn slots(data: &Compound) -> Option<&Compound> {
    let Value::Compound(slots) = data.get(KEY)? else {
        return None;
    };
    Some(slots)
}

pub(crate) fn configured(data: &Compound) -> bool {
    slots(data).is_some_and(|slots| !slots.is_empty())
}

pub(crate) fn reserved(data: &Compound, slot: usize) -> bool {
    slots(data).is_some_and(|slots| filter(slots, slot).is_some())
}

/// A remembered template is not stock. Pass a real stack to storage
/// mutations only after an independent native inventory snapshot.
pub(crate) fn sample(data: &Compound, slot: usize) -> Option<Compound> {
    match filter(slots(data)?, slot)? {
        Value::String(id) => Some(Compound::from([
            ("id".into(), Value::String(id.clone())),
            ("count".into(), Value::Int(1)),
        ])),
        Value::Compound(stack) => Some(stack.clone()),
        _ => None,
    }
}

fn filter(slots: &Compound, slot: usize) -> Option<&Value> {
    slots.get(&slot.to_string())
}

pub(crate) fn scan_matches(inv: &Inventory, offered: &Compound) -> (bool, bool) {
    let Some(slots) = slots(inv.entity_data()) else {
        return (false, false);
    };
    let mut exact = false;
    let mut item = false;
    for (slot, choice) in slots {
        if !slot.parse().ok().is_some_and(|slot| inv.empty_slot(slot)) {
            continue;
        }
        match choice {
            Value::String(id) => item |= item_id(offered) == Some(id),
            Value::Compound(sample) => exact |= same_components(sample, offered),
            _ => {}
        }
    }
    (exact, item)
}

pub(crate) fn preferred_slot(inv: &Inventory, offered: &Compound, exact: bool) -> Option<usize> {
    slots(inv.entity_data())?
        .keys()
        .filter_map(|key| {
            let slot = key.parse().ok()?;
            route_slot(inv, slot, offered, exact).then_some(slot)
        })
        .min()
}

pub(crate) fn route_slot(inv: &Inventory, slot: usize, offered: &Compound, exact: bool) -> bool {
    if !inv.empty_slot(slot) {
        return false;
    }
    match slots(inv.entity_data()).and_then(|slots| filter(slots, slot)) {
        Some(Value::Compound(sample)) if exact => same_components(sample, offered),
        Some(Value::String(id)) if !exact => item_id(offered) == Some(id),
        _ => false,
    }
}

fn same_components(sample: &Compound, offered: &Compound) -> bool {
    item_id(sample).is_some()
        && sample.len() - usize::from(sample.contains_key("count"))
            == offered.len() - usize::from(offered.contains_key("count"))
        && sample
            .iter()
            .all(|(key, value)| key == "count" || offered.get(key) == Some(value))
}

/// The contents filter admits exact remembered resources even after the
/// sample is removed. Its per-slot policy is independent of the upgrade's
/// component/durability switches for physical stock.
pub(crate) fn matches_contents(data: &Compound, offered: &Compound) -> bool {
    slots(data).is_some_and(|slots| {
        slots.values().any(|value| match value {
            Value::String(id) => item_id(offered) == Some(id),
            Value::Compound(sample) => same_components(sample, offered),
            _ => false,
        })
    })
}

pub(crate) fn allows(data: &Compound, slot: usize, offered: &Compound) -> bool {
    match slots(data).and_then(|slots| filter(slots, slot)) {
        None => true,
        Some(Value::String(id)) => item_id(offered) == Some(id),
        Some(Value::Compound(sample)) => same_components(sample, offered),
        Some(_) => false,
    }
}

pub(crate) fn append(data: &mut Compound, other: &Compound, offset: usize) {
    let Some(other) = slots(other) else { return };
    let entry = data
        .entry(KEY.into())
        .or_insert_with(|| Value::Compound(Compound::new()));
    let Value::Compound(own) = entry else { return };
    for (slot, value) in other {
        if let Some(index) = slot
            .parse::<usize>()
            .ok()
            .and_then(|index| index.checked_add(offset))
        {
            own.insert(index.to_string(), value.clone());
        }
    }
}

pub(crate) fn take_tail(data: &mut Compound, head: &mut Compound, offset: usize) {
    let Some(Value::Compound(filters)) = head.get_mut(KEY) else {
        return;
    };
    let mut tail = Compound::new();
    filters.retain(|key, value| {
        if let Some(slot) = key
            .parse::<usize>()
            .ok()
            .and_then(|slot| slot.checked_sub(offset))
        {
            tail.insert(slot.to_string(), value.clone());
            false
        } else {
            true
        }
    });
    if tail.is_empty() {
        data.remove(KEY);
    } else {
        data.insert(KEY.into(), Value::Compound(tail));
    }
}

use crate::{
    API, MENU, View,
    double_chests::Container,
    inventory::{Inventory, decode_stack},
    pages::{Page, control_stack},
};
use moddedmc_api::{
    Player, RegistrationError,
    content::World,
    entities::Entity,
    inventory_menu::{self, Access, Control, GhostClick, GhostClickKind, ManagedSlots, Validity},
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

const FLAG: u64 = 5 << 61;
const BACK: usize = 53;
const EDITOR_ACCESS: [Access; 54] = [Access {
    take: false,
    insert: false,
}; 54];
const EDITOR_LIMITS: [u32; 54] = [0; 54];
const TAB: usize = 48;
const NO_SORT_TAB: u64 = 1 << 60;
const MODE: usize = 52;
const NEXT: usize = 51;
const REMEMBER_ALL: usize = 49;
const CLEAR_ALL: usize = 50;
const TEMPLATES: usize = 47;
const STRICT: &str = "sophisticatedstorage:memoryExact";
const SEARCH_PHRASE: &str = "sophisticatedstorage:searchPhrase";
const MAIN_CONTEXT: &str = "sophisticatedstorage:mainSettingsContext";
const FORGET_SEARCH: &str = "sophisticatedstorage:forgetSearchInContainer";

pub(crate) fn search_settings(data: &Compound) -> sophisticated_template_data::SearchSettings {
    use sophisticated_template_data::{MainSettingsContext, SearchSettings};
    let phrase = match data.get(SEARCH_PHRASE) {
        Some(Value::String(phrase)) if SearchSettings::valid(phrase) => phrase.clone(),
        _ => String::new(),
    };
    let context = match data.get(MAIN_CONTEXT) {
        Some(Value::String(value)) => MainSettingsContext::from_wire(value).unwrap_or_default(),
        _ => MainSettingsContext::default(),
    };
    SearchSettings {
        phrase,
        context,
        forget_in_container: matches!(data.get(FORGET_SEARCH), Some(Value::Byte(1))),
    }
}

pub(crate) fn set_search_settings(
    data: &mut Compound,
    search: sophisticated_template_data::SearchSettings,
) {
    use sophisticated_template_data::MainSettingsContext;
    if search.forget_in_container {
        data.insert(FORGET_SEARCH.into(), Value::Byte(1));
    } else {
        data.remove(FORGET_SEARCH);
    }
    if search.phrase.is_empty() {
        data.remove(SEARCH_PHRASE);
    } else {
        data.insert(SEARCH_PHRASE.into(), Value::String(search.phrase));
    }
    if search.context == MainSettingsContext::default() {
        data.remove(MAIN_CONTEXT);
    } else {
        data.insert(
            MAIN_CONTEXT.into(),
            Value::String(search.context.wire().into()),
        );
    }
}

/// A personal preset carries only authored settings, not stock or upgrade data.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PersonalPreset {
    memory: Compound,
    no_sort: Vec<usize>,
    no_sort_color: sophisticated_template_data::NoSortColor,
    exact: bool,
    search: sophisticated_template_data::SearchSettings,
}

impl PersonalPreset {
    pub(crate) fn capture(data: &Compound, capacity: usize) -> Self {
        let memory = slots(data)
            .into_iter()
            .flatten()
            .filter(|(key, value)| {
                key.parse::<usize>().is_ok_and(|i| i < capacity)
                    && match value {
                        Value::String(id) => !id.is_empty(),
                        Value::Compound(stack) => item_id(stack).is_some(),
                        _ => false,
                    }
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let no_sort = no_sort_slots(data).filter(|&i| i < capacity).collect();
        let exact = matches!(data.get(STRICT), Some(Value::Byte(1)));
        Self {
            memory,
            no_sort,
            no_sort_color: no_sort_color(data),
            exact,
            search: search_settings(data),
        }
    }

    pub(crate) fn from_datapack(
        world: World<'_>,
        view: View,
        inventory: &Inventory,
        template: &sophisticated_template_data::Template,
    ) -> Option<Self> {
        let capacity = inventory.capacity();
        let mut preset = Self::capture(inventory.entity_data(), capacity);
        if let Some(memory) = &template.memory {
            preset.exact = !memory.ignore_components;
            preset.memory = applicable_template_memory(world, view, inventory, memory)?;
        }
        if let Some(selection) = &template.no_sort {
            preset.no_sort_color = selection.color;
            preset.no_sort = selection
                .slots
                .iter()
                .copied()
                .filter(|&slot| slot < capacity)
                .collect();
        }
        Some(preset)
    }

    pub(crate) fn from_value(value: Value) -> Option<Self> {
        let Value::Compound(data) = value else {
            return None;
        };
        // A double storage cell is the largest addressable template.
        Some(Self::capture(&data, 360))
    }

    pub(crate) fn into_value(self) -> Value {
        let mut data = Compound::new();
        // The personal archive retains the complete saved settings metadata,
        // even though applying its slot categories leaves live main settings alone.
        set_search_settings(&mut data, self.search.clone());
        self.apply(&mut data, 360);
        Value::Compound(data)
    }

    fn settings_memory(&self) -> Option<sophisticated_template_data::Memory> {
        use sophisticated_template_data::Memory;
        let samples = self
            .memory
            .iter()
            .map(|(slot, sample)| {
                let slot = slot.parse().ok()?;
                let raw = match sample {
                    Value::String(id) => {
                        fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": 1i32})).ok()?
                    }
                    Value::Compound(fields) => fastnbt::to_bytes(fields).ok()?,
                    _ => return None,
                };
                Some((slot, raw))
            })
            .collect::<Option<Vec<_>>>()?;
        Memory::from_settings_samples(!self.exact, samples)
    }

    pub(crate) fn matching_target(
        &self,
        world: World<'_>,
        view: View,
        inventory: &Inventory,
    ) -> Option<Self> {
        let mut result = self.clone();
        result.memory =
            applicable_template_memory(world, view, inventory, &self.settings_memory()?)?;
        result.no_sort.retain(|&slot| slot < inventory.capacity());
        Some(result)
    }

    pub(crate) fn export_settings(&self) -> Option<String> {
        use sophisticated_template_data::{NoSort, Template, encode_settings_snbt};
        let template = Template {
            memory: Some(self.settings_memory()?),
            no_sort: Some(NoSort {
                slots: self.no_sort.clone(),
                color: self.no_sort_color,
            }),
            item_display: None,
        };
        encode_settings_snbt(&template, self.search.context, &self.search.phrase)
    }

    pub(crate) fn sample_id(&self, slot: usize) -> Option<&str> {
        match self.memory.get(&slot.to_string())? {
            Value::String(id) => Some(id),
            Value::Compound(stack) => item_id(stack),
            _ => None,
        }
    }

    pub(crate) fn selected_no_sort_color(
        &self,
        slot: usize,
    ) -> Option<sophisticated_template_data::NoSortColor> {
        self.keeps(slot).then_some(self.no_sort_color)
    }

    pub(crate) fn keeps(&self, slot: usize) -> bool {
        self.no_sort.contains(&slot)
    }

    pub(crate) fn apply_datapack(
        self,
        data: &mut Compound,
        template: &sophisticated_template_data::Template,
    ) {
        if template.memory.is_some() {
            data.insert(KEY.into(), Value::Compound(self.memory));
            data.insert(STRICT.into(), Value::Byte(i8::from(self.exact)));
        }
        if template.no_sort.is_some() {
            set_no_sort(data, self.no_sort);
            set_no_sort_color(data, self.no_sort_color);
        }
    }

    /// Replace slot categories without restoring the preset's main settings.
    pub(crate) fn apply(self, data: &mut Compound, capacity: usize) {
        let memory = self
            .memory
            .into_iter()
            .filter(|(key, _)| key.parse::<usize>().is_ok_and(|i| i < capacity))
            .collect();
        data.insert(KEY.into(), Value::Compound(memory));
        data.insert(STRICT.into(), Value::Byte(i8::from(self.exact)));
        set_no_sort(data, self.no_sort.into_iter().filter(|&i| i < capacity));
        set_no_sort_color(data, self.no_sort_color);
    }
}
fn applicable_template_memory(
    world: World<'_>,
    view: View,
    inventory: &Inventory,
    memory: &sophisticated_template_data::Memory,
) -> Option<Compound> {
    let bank = if view.compression {
        Some(crate::compression::template_admission(world, inventory)?)
    } else {
        None
    };
    memory
        .applicable(inventory.capacity(), crate::API.get()?.stacks, |slot| {
            if let Some(sample) = bank.as_ref().and_then(|bank| bank.samples.get(&slot)) {
                return fastnbt::to_bytes(sample).ok();
            }
            inventory.preview(slot).map(|(_, raw)| raw)
        })
        .filter(|(slot, _)| {
            !bank
                .as_ref()
                .is_some_and(|bank| bank.inaccessible.contains(slot))
        })
        .map(|(slot, sample)| {
            let value = if memory.ignore_components {
                Value::String(sample.id.clone())
            } else {
                Value::Compound(decode_stack(&sample.raw)?)
            };
            Some((slot.to_string(), value))
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Session {
    view: View,
    protect: bool,
    bank: Option<(u64, u64)>,
    generation: u64,
    linked_sweep: bool,
}

impl Session {
    fn bank(container: &Container) -> Option<(u64, u64)> {
        container
            .shared_bank()
            .map(crate::linked_storage::SharedBank::endpoint_identity)
    }

    fn new(container: &Container, view: View, protect: bool, sweep: bool) -> Option<Self> {
        let bank = Self::bank(container);
        // Only linked editors need an opaque per-open control generation.
        // The six low bits remain the ordinary physical editor slot.
        let generation = if bank.is_some() {
            NEXT_LINKED_SESSION
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                    current.checked_add(1).filter(|&next| next <= u64::MAX >> 6)
                })
                .ok()?
        } else {
            0
        };
        Some(Self {
            view,
            protect,
            bank,
            generation,
            linked_sweep: bank.is_some() && sweep,
        })
    }

    fn tag(self, slot: usize) -> u64 {
        self.generation << 6 | slot as u64
    }

    fn slot(self, tag: u64) -> Option<u64> {
        (tag >> 6 == self.generation && tag & 63 < 54).then_some(tag & 63)
    }

    fn encode(self) -> Vec<u8> {
        let mut context = self.view.encode().to_vec();
        if let Some((group, member)) = self.bank {
            context.extend_from_slice(&group.to_le_bytes());
            context.extend_from_slice(&member.to_le_bytes());
            context.extend_from_slice(&self.generation.to_le_bytes());
            context.push(u8::from(self.linked_sweep));
        }
        context
    }

    fn decode(context: &[u8], protect: bool) -> Option<Self> {
        let (view, bank) = context.split_at_checked(View::CONTEXT_LEN)?;
        let (bank, generation, linked_sweep) = match bank {
            [] => (None, 0, false),
            raw if raw.len() == 25 => {
                let group = u64::from_le_bytes(raw[..8].try_into().ok()?);
                let member = u64::from_le_bytes(raw[8..16].try_into().ok()?);
                let generation = u64::from_le_bytes(raw[16..24].try_into().ok()?);
                if group == 0 || member == 0 || !(1..=(u64::MAX >> 6)).contains(&generation) {
                    return None;
                }
                let linked_sweep = match raw[24] {
                    0 => false,
                    1 => true,
                    _ => return None,
                };
                (Some((group, member)), generation, linked_sweep)
            }
            _ => return None,
        };
        Some(Self {
            view: View::decode(view)?,
            protect,
            bank,
            generation,
            linked_sweep,
        })
    }

    fn admits_bank(self, current: Option<(u64, u64)>) -> bool {
        self.bank == current
    }

    fn load(self, world: World<'_>, player: &Player<'_>) -> Option<(Container, Page)> {
        let (container, page) = load(world, player, self.view)?;
        (self.admits_bank(Self::bank(&container))
            && (self.bank.is_none()
                || self.linked_sweep
                    == ordinary_settings_sweep(
                        &container,
                        self.view,
                        page,
                        container.storage.is_limited(),
                    )))
        .then_some((container, page))
    }
}

type Open = HashMap<(usize, String), Session>;
static OPEN: LazyLock<Mutex<Open>> = LazyLock::new(Mutex::default);
static NEXT_LINKED_SESSION: AtomicU64 = AtomicU64::new(1);

fn current_session(world: World<'_>, player: &Player<'_>, id: u64) -> Option<Session> {
    let session = *OPEN.lock().ok()?.get(&key(world, player))?;
    (editor_id(session.view, session.protect) == id).then_some(session)
}

/// Older Hosts can still open the legacy material-filter controls.
pub(crate) fn bind_slots() -> Result<(), RegistrationError> {
    if inventory_menu::require_managed_catalogue().is_ok()
        && let Ok(ghost) = inventory_menu::require_catalogue()
    {
        ghost.bind(|event| valid(&event), sample_click)?;
    }
    Ok(())
}

fn sample_click(event: GhostClick<'_>) {
    let apply = || {
        if event.kind != GhostClickKind::Pickup
            || event.player_slot.is_some()
            || event.cursor.is_some_and(|cursor| !cursor.is_empty())
        {
            return None;
        }
        let select_slot = match event.button {
            0 => true,
            1 => false,
            _ => return None,
        };
        let protect = event.inventory & NO_SORT_TAB != 0;
        let session = Session::decode(event.context, protect)?;
        if current_session(event.world, &event.player, event.inventory) != Some(session) {
            return None;
        }
        let view = session.view;
        let menu = *MENU.get()?;
        if !inventory_menu::require_cursor()
            .ok()?
            .get(&event.player, menu, event.inventory)?
            .is_empty()
        {
            return None;
        }
        let (container, page) = session.load(event.world, &event.player)?;
        let index = event.slot?;
        let mut inventory = container.inventory()?;
        let limited = container.storage.is_limited();
        let filters = partition_samples(event.world, view, &inventory)?;
        let presentation = Presentation {
            limited,
            compressed: view.compression,
            sweep: ordinary_settings_sweep(&container, view, page, limited),
            filters: &filters,
        };
        let before = settings_stacks(page, &inventory, protect, presentation)?;
        let changed = if protect && presentation.auxiliary() {
            click_no_sort(&mut inventory, page, index, Some(select_slot))?
        } else if !protect {
            let exact = limited || exact(&inventory);
            let slot = page.range().nth(index)?;
            set_selection(&mut inventory, &filters, slot, select_slot, exact)?
        } else {
            return None;
        };
        if !changed {
            return Some(());
        }
        let filters = partition_samples(event.world, view, &inventory)?;
        let after = settings_stacks(
            page,
            &inventory,
            protect,
            Presentation {
                filters: &filters,
                ..presentation
            },
        )?;
        API.get()?
            .menus
            .mutate_wide_recovery(
                event.world,
                menu,
                event.inventory,
                &EDITOR_ACCESS,
                &before,
                &after,
                &EDITOR_LIMITS,
                || container.commit(event.world, inventory),
            )
            .then_some(())?;
        crate::pages::schedule_refresh(event.world, view.position);
        Some(())
    };
    let _ = apply();
}

fn tab_slot(page: Page) -> usize {
    if page.item_count() > TAB { NEXT } else { TAB }
}

fn editor_id(view: View, protect: bool) -> u64 {
    view.menu_id() | FLAG | if protect { NO_SORT_TAB } else { 0 }
}

pub(crate) fn is_editor(id: u64) -> bool {
    id >> 61 == FLAG >> 61
}

fn key(world: World<'_>, player: &Player<'_>) -> (usize, String) {
    (world.id(), player.name().to_owned())
}

pub(crate) fn load(world: World<'_>, player: &Player<'_>, view: View) -> Option<(Container, Page)> {
    let container = Container::load(world, view.position)?;
    let page = container.page(view.page)?;
    (view.reachable(player)
        && container.view(page) == view
        && !container.blocked(world)
        && !crate::locking::is_locked(container.inventory()?.entity_data())
        && container.other.as_ref().is_none_or(|(_, other)| {
            fastnbt::from_bytes::<Compound>(&other.nbt)
                .is_ok_and(|data| !crate::locking::is_locked(&data))
        }))
    .then_some((container, page))
}

pub(crate) fn valid(event: &Validity<'_>) -> bool {
    let protect = event.inventory & NO_SORT_TAB != 0;
    let Some(session) = Session::decode(event.context, protect) else {
        return false;
    };
    current_session(event.world, &event.player, event.inventory) == Some(session)
        && session.load(event.world, &event.player).is_some()
}

fn exact(inv: &Inventory) -> bool {
    matches!(inv.entity_data().get(STRICT), Some(Value::Byte(1)))
}

pub(crate) fn open(world: World<'_>, player: &Player<'_>, view: View) -> Option<()> {
    open_tab(world, player, view, false, None)
}

fn open_tab(
    world: World<'_>,
    player: &Player<'_>,
    view: View,
    protect: bool,
    previous: Option<Session>,
) -> Option<()> {
    let (container, page) = load(world, player, view)?;
    if let Some(previous) = previous
        && (!previous.admits_bank(Session::bank(&container))
            || current_session(world, player, editor_id(previous.view, previous.protect))
                != Some(previous))
    {
        return None;
    }
    let inv = container.inventory()?;
    let limited = container.storage.is_limited();
    let filters = partition_samples(world, view, &inv)?;
    let presentation = Presentation {
        limited,
        compressed: view.compression,
        sweep: ordinary_settings_sweep(&container, view, page, limited),
        filters: &filters,
    };
    let session = Session::new(&container, view, protect, presentation.sweep)?;
    let stacks = settings_stacks(page, &inv, protect, presentation)?;
    let can_sort = presentation.auxiliary();
    if protect
        && API
            .get()?
            .menus
            .is_open(world, *MENU.get()?, editor_id(view, protect))
    {
        API.get()?
            .menus
            .refresh_wide_recovery(
                world,
                *MENU.get()?,
                editor_id(view, protect),
                &EDITOR_ACCESS,
                &stacks,
                &EDITOR_LIMITS,
                || container.unchanged(world),
            )
            .then_some(())?;
    }
    let controls = (0..page.range().len())
        .chain((REMEMBER_ALL..=BACK).filter(|&slot| slot != MODE || !limited))
        .chain((presentation.templates() && page.item_count() <= TEMPLATES).then_some(TEMPLATES))
        .chain(
            can_sort
                .then_some(tab_slot(page))
                .filter(|&slot| slot < REMEMBER_ALL),
        )
        .map(|slot| Control {
            slot: slot as u8,
            tag: session.tag(slot),
        })
        .collect::<Vec<_>>();
    let api = API.get()?;
    let &menu = MENU.get()?;
    OPEN.lock().ok()?.insert(key(world, player), session);
    api.menus
        .open_recovery(
            player,
            menu,
            editor_id(view, protect),
            if protect {
                "No Sort Settings"
            } else {
                "Slot Memory Settings"
            },
            ManagedSlots {
                world,
                access: &EDITOR_ACCESS,
                context: &session.encode(),
                controls: &controls,
            },
            &EDITOR_LIMITS,
            None,
            None,
            || Some(stacks),
        )
        .then_some(())?;
    let page_samples = (1_u64 << page.range().len()) - 1;
    let samples = if protect && can_sort {
        page_samples | (1 << MODE)
    } else {
        page_samples
    };
    let physical_samples = inventory_menu::require_managed_catalogue().is_ok_and(|gestures| {
        gestures.allow(player, menu, editor_id(view, protect), samples, 0, false)
    });
    if (protect && can_sort) || (presentation.sweep && physical_samples) {
        // The color swatch and management controls keep their old click routes.
        // Only ordinary read-only physical sample rows can opt into a sweep.
        let sweep_rows = if presentation.sweep && physical_samples {
            page_samples
        } else {
            0
        };
        moddedmc_api::native_screen::projected_slot_style(
            player,
            menu,
            editor_id(view, protect),
            samples,
            sweep_rows,
        );
    }
    Some(())
}

type PartitionSamples = BTreeMap<usize, Compound>;

fn partition_samples(world: World<'_>, view: View, inv: &Inventory) -> Option<PartitionSamples> {
    if view.compression {
        crate::compression::memory_templates(world, inv)
    } else {
        Some(BTreeMap::new())
    }
}

fn linked_sweep_layout(
    physical: &crate::blocks::Storage,
    canonical: &crate::blocks::Storage,
    view: View,
    page: Page,
) -> bool {
    let slots = usize::from(view.primary_slots);
    physical.family == crate::blocks::Family::Barrel
        && canonical.family == crate::blocks::Family::Barrel
        && physical.id == canonical.id
        && !physical.is_limited()
        && !canonical.is_limited()
        && !view.compression
        && view.partner == 0
        && view.secondary_slots == 0
        && view.page == 0
        && page.index == 0
        && (1..=45).contains(&slots)
        && page.range() == (0..slots)
}

fn ordinary_settings_sweep(container: &Container, view: View, page: Page, limited: bool) -> bool {
    if limited || view.compression {
        return false;
    }
    if container.shared_bank().is_some() {
        // Only the ordinary single physical Barrel and its canonical same-tier
        // bank can use the existing exact archive + member transaction.
        return container.other.is_none()
            && crate::blocks::storage(container.snapshot.state).is_some_and(|physical| {
                linked_sweep_layout(physical, container.storage, view, page)
            })
            && moddedmc_api::multi_entity_cas::require_archive().is_ok();
    }
    let Some((_, other)) = &container.other else {
        return true;
    };
    // The loaded ordinary Chest pair already uses two physical compare-and-set
    // participants. Only opt into its real same-page settings samples when that
    // exact partner is still part of this view and the atomic pair API exists.
    container.storage.family == crate::blocks::Family::Chest
        && view.partner != 0
        && view.partner == other.incarnation
        && view.secondary_slots != 0
        && usize::from(view.primary_slots) + usize::from(view.secondary_slots) == container.slots()
        && moddedmc_api::multi_entity_cas::require().is_ok()
}

// This marker belongs only to the ephemeral projected settings sample. Use
// the managed style compound that other storage screens clear or replace,
// never a marker from a real cargo item or a new generic click capability.
fn sweep_sample(raw: &[u8], selected: bool, empty_after_clear: bool) -> Option<Vec<u8>> {
    let mut sample = decode_stack(raw)?;
    let Value::Compound(components) = sample
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(style) = custom
        .entry("moddedmc:managed_slot_style".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let state = match (selected, empty_after_clear) {
        (false, _) => 1,
        (true, false) => 2,
        (true, true) => 3,
    };
    style.insert("settings_sweep".into(), Value::Int(state));
    fastnbt::to_bytes(&sample).ok()
}

#[derive(Clone, Copy)]
struct Presentation<'a> {
    limited: bool,
    compressed: bool,
    sweep: bool,
    filters: &'a PartitionSamples,
}

impl Presentation<'_> {
    fn auxiliary(self) -> bool {
        !self.limited && !self.compressed
    }

    fn templates(self) -> bool {
        !self.limited
    }
}

fn settings_stacks(
    page: Page,
    inv: &Inventory,
    protect: bool,
    presentation: Presentation<'_>,
) -> Option<Vec<Option<Vec<u8>>>> {
    let bounds = page.range();
    if bounds.len() > REMEMBER_ALL {
        return None;
    }
    use sophisticated_template_data::{SlotImage, no_sort_sample};
    let mut stacks = vec![None; 54];
    let color = no_sort_color(inv.entity_data());
    let selected: std::collections::BTreeSet<_> = if protect {
        no_sort_slots(inv.entity_data()).collect()
    } else {
        Default::default()
    };
    for (menu_slot, slot) in bounds.enumerate() {
        if protect {
            stacks[menu_slot] = if selected.contains(&slot) {
                if let Some((_, bytes)) = inv.preview(slot) {
                    Some(no_sort_sample(&bytes, Some(color), SlotImage::Item)?)
                } else {
                    let icon = control_stack(
                        &format!("minecraft:{}_dye", color.name()),
                        "Kept in place (right-click to clear)",
                    )?;
                    Some(no_sort_sample(&icon, Some(color), SlotImage::Empty)?)
                }
            } else if let Some((_, bytes)) = inv.preview(slot) {
                Some(control_stack(
                    item_id(&decode_stack(&bytes)?)?,
                    "Click to keep this slot in place",
                )?)
            } else {
                Some(control_stack(
                    "minecraft:gray_dye",
                    "Click to keep this empty slot in place",
                )?)
            };
            if presentation.sweep
                && let Some(sample) = stacks[menu_slot].take()
            {
                stacks[menu_slot] = Some(sweep_sample(&sample, selected.contains(&slot), false)?);
            }
            continue;
        }
        stacks[menu_slot] =
            if let Some(sample) = slots(inv.entity_data()).and_then(|slots| filter(slots, slot)) {
                let id = match sample {
                    Value::String(id) => Some(id.as_str()),
                    Value::Compound(stack) => item_id(stack),
                    _ => None,
                }?;
                Some(control_stack(id, "Remembered (right-click to clear)")?)
            } else if let Some((_, bytes)) = inv.preview(slot) {
                Some(control_stack(
                    item_id(&decode_stack(&bytes)?)?,
                    "Left-click to remember slot",
                )?)
            } else if let Some(filter) = presentation.filters.get(&slot) {
                Some(control_stack(
                    item_id(filter)?,
                    "Left-click to remember filter",
                )?)
            } else {
                None
            };
        if presentation.sweep
            && let Some(sample) = stacks[menu_slot].take()
        {
            let empty_after_clear =
                inv.empty_slot(slot) && !presentation.filters.contains_key(&slot);
            stacks[menu_slot] = Some(sweep_sample(
                &sample,
                reserved(inv.entity_data(), slot),
                empty_after_clear,
            )?);
        }
    }
    stacks[REMEMBER_ALL] = Some(control_stack(
        "minecraft:book",
        "Remember all occupied slots",
    )?);
    stacks[CLEAR_ALL] = Some(control_stack(
        "minecraft:paper",
        "Clear all remembered slots",
    )?);
    stacks[NEXT] = Some(control_stack(
        "minecraft:arrow",
        if presentation.templates() && page.item_count() > TEMPLATES {
            "Next storage page (shift-click for personal templates)"
        } else {
            "Next storage page"
        },
    )?);
    if presentation.templates() && page.item_count() <= TEMPLATES {
        stacks[TEMPLATES] = Some(control_stack(
            "minecraft:bookshelf",
            "Personal storage templates",
        )?);
    }
    if !presentation.limited {
        stacks[MODE] = Some(control_stack(
            "minecraft:comparator",
            if exact(inv) {
                "Match components"
            } else {
                "Match item only"
            },
        )?);
    }
    let can_sort = presentation.auxiliary();
    stacks[BACK] = Some(control_stack("minecraft:barrel", "Back to storage")?);
    if can_sort {
        stacks[tab_slot(page)] = Some(control_stack(
            "minecraft:name_tag",
            if protect {
                "Slot Memory Settings"
            } else {
                "No Sort Settings"
            },
        )?);
    }
    if protect {
        stacks[REMEMBER_ALL] = Some(control_stack("minecraft:book", "Keep all slots in place")?);
        stacks[CLEAR_ALL] = Some(control_stack("minecraft:paper", "Clear all No Sort slots")?);
        let swatch = control_stack(
            &format!("minecraft:{}_dye", color.name()),
            &format!(
                "No Sort color: {} (left: next, right: previous)",
                color.name().replace('_', " ")
            ),
        )?;
        stacks[MODE] = Some(no_sort_sample(&swatch, Some(color), SlotImage::Swatch)?);
    }
    Some(stacks)
}

/// Selection uses actual stock. Empty slots keep prior memory when
/// selecting a whole inventory. Partition-generated templates are separate.
fn select(
    inv: &Inventory,
    filters: &PartitionSamples,
    slot: usize,
    exact: bool,
) -> Option<Option<Value>> {
    let mut stack = if let Some((_, bytes)) = inv.preview(slot) {
        decode_stack(&bytes)?
    } else if let Some(filter) = filters.get(&slot) {
        filter.clone()
    } else {
        return Some(None);
    };
    stack.insert("count".into(), Value::Int(1));
    Some(Some(if exact {
        Value::Compound(stack)
    } else {
        Value::String(item_id(&stack)?.into())
    }))
}

fn set_selection(
    inv: &mut Inventory,
    filters: &PartitionSamples,
    slot: usize,
    selectable: bool,
    exact: bool,
) -> Option<bool> {
    let present = reserved(inv.entity_data(), slot);
    if present == selectable {
        return Some(false);
    }
    let next = if selectable {
        Some(select(inv, filters, slot, exact)??)
    } else {
        None
    };
    let Value::Compound(filters) = inv
        .entity_data_mut()
        .entry(KEY.into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    if let Some(next) = next {
        filters.insert(slot.to_string(), next);
    } else {
        filters.remove(&slot.to_string());
    }
    Some(true)
}

fn remember_all(
    inv: &mut Inventory,
    filters: &PartitionSamples,
    match_components: bool,
) -> Option<bool> {
    let mut updated = slots(inv.entity_data()).cloned().unwrap_or_default();
    for slot in 0..inv.capacity() {
        if let Some(sample) = select(inv, filters, slot, match_components)? {
            updated.insert(slot.to_string(), sample);
        }
    }
    if updated.is_empty() || slots(inv.entity_data()) == Some(&updated) {
        return Some(false);
    }
    inv.entity_data_mut()
        .insert(KEY.into(), Value::Compound(updated));
    Some(true)
}

fn click_no_sort(
    inv: &mut Inventory,
    page: Page,
    index: usize,
    select: Option<bool>,
) -> Option<bool> {
    if index == MODE {
        let color = no_sort_color(inv.entity_data()).cycle(select == Some(false));
        set_no_sort_color(inv.entity_data_mut(), color);
        return Some(true);
    }
    let slot = page.range().nth(index)?;
    let mut selected: std::collections::BTreeSet<_> = no_sort_slots(inv.entity_data()).collect();
    let changed = if select.unwrap_or_else(|| !selected.contains(&slot)) {
        selected.insert(slot)
    } else {
        selected.remove(&slot)
    };
    if changed {
        set_no_sort(inv.entity_data_mut(), selected);
    }
    Some(changed)
}

pub(crate) fn action(
    world: World<'_>,
    player: &Player<'_>,
    entity: Entity<'_>,
    id: u64,
    slot: u64,
    quick: bool,
) -> Option<()> {
    let session = current_session(world, player, id)?;
    // The Host retains each immutable control tag. A deferred click from an
    // earlier linked editor cannot act on a reopened or relinked endpoint,
    // even when its physical backing inventory ID and slot are unchanged.
    let slot = session.slot(slot)?;
    let Session { view, protect, .. } = session;
    let &menu = MENU.get()?;
    if !inventory_menu::require_cursor()
        .ok()?
        .get(player, menu, id)?
        .is_empty()
    {
        return None;
    }
    let (container, page) = session.load(world, player)?;
    let mut inv = container.inventory()?;
    let limited = container.storage.is_limited();
    let filters = partition_samples(world, view, &inv)?;
    let presentation = Presentation {
        limited,
        compressed: view.compression,
        sweep: ordinary_settings_sweep(&container, view, page, limited),
        filters: &filters,
    };
    let match_components = limited || exact(&inv);
    if presentation.templates()
        && ((!quick && slot == TEMPLATES as u64 && page.item_count() <= TEMPLATES)
            || (quick && slot == NEXT as u64 && page.item_count() > TEMPLATES))
    {
        return crate::templates::open(world, player, entity, view);
    }
    if quick {
        return None;
    }
    if slot == tab_slot(page) as u64 && presentation.auxiliary() {
        return open_tab(world, player, view, !protect, Some(session));
    }
    let before = settings_stacks(page, &inv, protect, presentation)?;
    match usize::try_from(slot).ok()? {
        BACK => return crate::open_view(world, player, page, &container).then_some(()),
        NEXT => {
            return open_tab(
                world,
                player,
                container.view(
                    container
                        .page(view.page + 1)
                        .or_else(|| container.page(0))?,
                ),
                protect,
                Some(session),
            );
        }
        REMEMBER_ALL if protect => {
            let capacity = inv.capacity();
            set_no_sort(inv.entity_data_mut(), 0..capacity);
        }
        CLEAR_ALL if protect => set_no_sort(inv.entity_data_mut(), []),
        REMEMBER_ALL => {
            if !remember_all(&mut inv, &filters, match_components)? {
                return Some(());
            }
        }
        CLEAR_ALL => {
            if !configured(inv.entity_data()) {
                return Some(());
            }
            // Carry an explicit empty map into the paired commit so the far
            // cell clears its old local filters instead of retaining them.
            inv.entity_data_mut()
                .insert(KEY.into(), Value::Compound(Compound::new()));
        }
        MODE if protect => {
            click_no_sort(&mut inv, page, MODE, None)?;
        }
        MODE => {
            if container.storage.is_limited() {
                return None;
            }
            let next = !match_components;
            let old = slots(inv.entity_data()).cloned().unwrap_or_default();
            let mut updated = Compound::new();
            for (key, value) in old {
                let slot = key.parse::<usize>().ok()?;
                if let Some(sample) = select(&inv, &filters, slot, next)? {
                    updated.insert(key, sample);
                    continue;
                }
                let replacement = match value {
                    Value::String(id) if next => {
                        let stack = Compound::from([
                            ("id".into(), Value::String(id)),
                            ("count".into(), Value::Int(1)),
                        ]);
                        Value::Compound(stack)
                    }
                    Value::Compound(stack) if !next => Value::String(item_id(&stack)?.into()),
                    value => value,
                };
                updated.insert(key, replacement);
            }
            let data = inv.entity_data_mut();
            data.insert(STRICT.into(), Value::Byte(i8::from(next)));
            data.insert(KEY.into(), Value::Compound(updated));
        }
        index if protect => {
            click_no_sort(&mut inv, page, index, None)?;
        }
        index => {
            let slot = page.range().nth(index)?;
            let before = slots(inv.entity_data())
                .and_then(|slots| filter(slots, slot))
                .is_some();
            if !set_selection(&mut inv, &filters, slot, !before, match_components)? {
                return Some(());
            }
        }
    }
    // Reopening a managed view with the same ID keeps the prior projection.
    // Compare/publish its exact preimage, physical Chest sides and all viewer
    // samples together, for both selected and cleared Memory and No Sort slots.
    let filters = partition_samples(world, view, &inv)?;
    let after = settings_stacks(
        page,
        &inv,
        protect,
        Presentation {
            filters: &filters,
            ..presentation
        },
    )?;
    API.get()?
        .menus
        .mutate_wide_recovery(
            world,
            menu,
            id,
            &EDITOR_ACCESS,
            &before,
            &after,
            &EDITOR_LIMITS,
            || container.commit(world, inv),
        )
        .then_some(())?;
    crate::pages::schedule_refresh(world, view.position);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ordinary_barrel_view(slots: u16, storage: &crate::blocks::Storage) -> View {
        View {
            position: moddedmc_api::Pos { x: 4, y: 150, z: 4 },
            incarnation: 9,
            partner: 0,
            page: 0,
            kind: crate::upgrade_limits::Kind::of(storage),
            base_limit: 64,
            upgrade_start: u8::try_from(slots.min(45)).unwrap(),
            upgrade_slots: 1,
            primary_slots: slots,
            secondary_slots: 0,
            compression: false,
            compression_mask: 0,
        }
    }

    #[test]
    fn linked_editor_binds_group_member_and_open_generation() {
        let storage = &crate::blocks::STORAGE[0];
        let view = ordinary_barrel_view(27, storage);
        let linked = Session {
            view,
            protect: false,
            bank: Some((1, 3)),
            generation: 7,
            linked_sweep: true,
        };
        let plain = Session {
            bank: None,
            generation: 0,
            linked_sweep: false,
            ..linked
        };
        let same_group = Session {
            bank: Some((1, 4)),
            ..linked
        };
        let other_group = Session {
            bank: Some((2, 3)),
            ..linked
        };
        let later = Session {
            generation: 8,
            ..linked
        };
        let no_sweep = Session {
            linked_sweep: false,
            ..linked
        };
        assert!(Session::decode(&linked.encode(), false) == Some(linked));
        for other in [plain, same_group, other_group, later, no_sweep] {
            assert!(Session::decode(&other.encode(), false) == Some(other));
            assert!(Session::decode(&linked.encode(), false) != Some(other));
        }
        assert!(Session::decode(&linked.encode(), true) != Some(linked));
        assert!(linked.admits_bank(Some((1, 3))));
        assert!(!linked.admits_bank(Some((1, 4))));
        assert!(!linked.admits_bank(Some((2, 3))));
        assert!(!linked.admits_bank(None));
        assert!(plain.admits_bank(None));
        assert!(!plain.admits_bank(Some((1, 3))));
        assert_eq!(plain.encode(), view.encode());
        assert_eq!(plain.tag(53), 53);
        assert_eq!(plain.slot(53), Some(53));
        assert_eq!(linked.slot(linked.tag(53)), Some(53));
        assert_eq!(later.slot(linked.tag(53)), None);
        assert_eq!(plain.slot(linked.tag(53)), None);
        assert_eq!(linked.slot(plain.tag(53)), None);
        assert_eq!(linked.slot(linked.tag(54)), None);
        let mut malformed = linked.encode();
        assert!(Session::decode(&malformed[..malformed.len() - 1], false).is_none());
        for offset in [
            View::CONTEXT_LEN,
            View::CONTEXT_LEN + 8,
            View::CONTEXT_LEN + 16,
        ] {
            malformed = linked.encode();
            malformed[offset..offset + 8].fill(0);
            assert!(Session::decode(&malformed, false).is_none());
        }
        malformed = linked.encode();
        *malformed.last_mut().unwrap() = 2;
        assert!(Session::decode(&malformed, false).is_none());
    }

    #[test]
    fn linked_sweep_only_single_same_tier_ordinary_barrel_page() {
        let wood = &crate::blocks::STORAGE[0];
        let copper = &crate::blocks::STORAGE[1];
        let iron = &crate::blocks::STORAGE[2];
        let chest = &crate::blocks::STORAGE[6];
        let limited = crate::blocks::STORAGE
            .iter()
            .find(|storage| storage.is_limited())
            .unwrap();
        let view = ordinary_barrel_view(27, wood);
        let page = Page::new(27, 1, true, 0).unwrap();
        assert!(linked_sweep_layout(wood, wood, view, page));
        assert!(!linked_sweep_layout(chest, wood, view, page));
        assert!(!linked_sweep_layout(copper, wood, view, page));
        assert!(!linked_sweep_layout(limited, limited, view, page));
        assert!(!linked_sweep_layout(
            wood,
            wood,
            View {
                partner: 10,
                ..view
            },
            page,
        ));
        assert!(!linked_sweep_layout(
            wood,
            wood,
            View {
                secondary_slots: 1,
                ..view
            },
            page,
        ));
        assert!(!linked_sweep_layout(
            wood,
            wood,
            View {
                compression: true,
                ..view
            },
            page,
        ));
        let copper_view = ordinary_barrel_view(45, copper);
        assert!(linked_sweep_layout(
            copper,
            copper,
            copper_view,
            Page::new(45, 1, true, 0).unwrap(),
        ));
        let iron_view = ordinary_barrel_view(54, iron);
        assert!(!linked_sweep_layout(
            iron,
            iron,
            iron_view,
            Page::new(54, 1, true, 0).unwrap(),
        ));
        assert!(!linked_sweep_layout(
            iron,
            iron,
            View {
                page: 1,
                ..iron_view
            },
            Page::new(54, 1, true, 1).unwrap(),
        ));
    }

    #[test]
    fn preserves_live_search_phrase_and_context() {
        let data = Compound::from([
            (
                "sophisticatedstorage:searchPhrase".into(),
                Value::String("@minecraft #field Pocket".into()),
            ),
            (
                "sophisticatedstorage:mainSettingsContext".into(),
                Value::String("player".into()),
            ),
        ]);
        let snbt = PersonalPreset::capture(&data, 27)
            .export_settings()
            .unwrap();
        assert!(snbt.contains(r#""searchPhrase":"@minecraft #field Pocket""#));
        assert!(snbt.contains(r#""mainSettingsContext":"player""#));
    }

    #[test]
    fn no_sort_stays_local_on_join_split_and_bulk_clear() {
        let mut head = Compound::new();
        let mut tail = Compound::new();
        set_no_sort(&mut head, [0, 4]);
        set_no_sort(&mut tail, [2, 7]);
        append_no_sort(&mut head, &tail, 45);
        assert_eq!(no_sort_slots(&head).collect::<Vec<_>>(), [0, 4, 47, 52]);
        take_no_sort_tail(&mut tail, &mut head, 45);
        assert_eq!(no_sort_slots(&head).collect::<Vec<_>>(), [0, 4]);
        assert_eq!(no_sort_slots(&tail).collect::<Vec<_>>(), [2, 7]);
        set_no_sort(&mut head, []);
        take_no_sort_tail(&mut tail, &mut head, 45);
        assert!(no_sort_slots(&tail).next().is_none());
    }

    fn stack(id: &str, mark: &str, count: i32) -> Compound {
        Compound::from([
            ("id".into(), Value::String(id.into())),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([(
                        "mark".into(),
                        Value::String(mark.into()),
                    )])),
                )])),
            ),
            ("count".into(), Value::Int(count)),
        ])
    }

    #[test]
    fn sweep_tag_is_ephemeral_and_other_no_sort_samples_drop_it() {
        use sophisticated_template_data::{SlotImage, no_sort_sample};
        let source = stack("minecraft:diamond", "paid", 3);
        let raw = fastnbt::to_bytes(&source).unwrap();
        let styled = no_sort_sample(&raw, Some(Default::default()), SlotImage::Item).unwrap();
        let tagged = sweep_sample(&styled, true, false).unwrap();
        let other = sweep_sample(&raw, false, false).unwrap();
        let empty = sweep_sample(&raw, true, true).unwrap();
        let style = |raw: &[u8]| {
            let sample = decode_stack(raw).unwrap();
            let fields = crate::filters::compound(&sample, "components").unwrap();
            let custom = crate::filters::compound(fields, "minecraft:custom_data").unwrap();
            crate::filters::compound(custom, "moddedmc:managed_slot_style").cloned()
        };
        assert_eq!(
            style(&tagged).unwrap().get("settings_sweep"),
            Some(&Value::Int(2))
        );
        assert_eq!(
            style(&other).unwrap().get("settings_sweep"),
            Some(&Value::Int(1))
        );
        assert_eq!(
            style(&empty).unwrap().get("settings_sweep"),
            Some(&Value::Int(3))
        );
        let mut tagged_style = style(&tagged).unwrap();
        tagged_style.remove("settings_sweep");
        assert_eq!(Some(tagged_style), style(&styled));
        assert_eq!(decode_stack(&raw).unwrap(), source);
        assert!(style(&no_sort_sample(&tagged, None, SlotImage::Item).unwrap()).is_none());
        assert!(
            !style(&no_sort_sample(&tagged, Some(Default::default()), SlotImage::Item).unwrap())
                .unwrap()
                .contains_key("settings_sweep")
        );
    }

    #[test]
    fn paired_settings_sweep_samples_and_local_settings_follow_logical_slots() {
        let empty = fastnbt::to_bytes(&Compound::new()).unwrap();
        let mut right = Inventory::read(&empty, 27).unwrap();
        let mut left = Inventory::read(&empty, 27).unwrap();
        let diamond = fastnbt::to_bytes(&stack("minecraft:diamond", "right", 3)).unwrap();
        let emerald = fastnbt::to_bytes(&stack("minecraft:emerald", "left", 4)).unwrap();
        assert_eq!(right.insert_slot(20, &diamond, 64, false), Some(0));
        assert_eq!(left.insert_slot(2, &emerald, 64, false), Some(0));
        right.append(left.clone());
        let page = Page::new(54, 1, true, 0).unwrap();
        assert_eq!(page.range(), 0..45);
        let filters = BTreeMap::new();
        let presentation = Presentation {
            limited: false,
            compressed: false,
            sweep: true,
            filters: &filters,
        };
        let state = |sample: &[u8]| {
            let sample = decode_stack(sample).unwrap();
            let fields = crate::filters::compound(&sample, "components").unwrap();
            let custom = crate::filters::compound(fields, "minecraft:custom_data").unwrap();
            let style = crate::filters::compound(custom, "moddedmc:managed_slot_style").unwrap();
            style.get("settings_sweep").cloned()
        };
        for slot in [20, 29] {
            let before = settings_stacks(page, &right, false, presentation).unwrap();
            assert_eq!(state(before[slot].as_deref().unwrap()), Some(Value::Int(1)));
            assert_eq!(
                set_selection(&mut right, &filters, slot, true, false),
                Some(true)
            );
            assert_eq!(
                click_no_sort(&mut right, page, slot, Some(true)),
                Some(true)
            );
            let memory = settings_stacks(page, &right, false, presentation).unwrap();
            let keep = settings_stacks(page, &right, true, presentation).unwrap();
            assert_eq!(state(memory[slot].as_deref().unwrap()), Some(Value::Int(2)));
            assert_eq!(state(keep[slot].as_deref().unwrap()), Some(Value::Int(2)));
        }
        left.take_tail(&mut right, 27);
        assert!(reserved(right.entity_data(), 20));
        assert!(reserved(left.entity_data(), 2));
        assert_eq!(no_sort_slots(right.entity_data()).collect::<Vec<_>>(), [20]);
        assert_eq!(no_sort_slots(left.entity_data()).collect::<Vec<_>>(), [2]);
        assert_eq!(right.preview(20).unwrap().0, 3);
        assert_eq!(left.preview(2).unwrap().0, 4);
    }

    #[test]
    fn storage_contents_admits_exact_and_item_memory_without_stock() {
        let red = stack("minecraft:diamond", "red", 1);
        let red_many = stack("minecraft:diamond", "red", 7);
        let blue = stack("minecraft:diamond", "blue", 7);
        let oak = stack("minecraft:oak_planks", "any", 3);
        let data = Compound::from([(
            KEY.into(),
            Value::Compound(Compound::from([
                ("2".into(), Value::Compound(red)),
                ("6".into(), Value::String("minecraft:oak_planks".into())),
            ])),
        )]);
        assert!(matches_contents(&data, &red_many));
        assert!(matches_contents(&data, &oak));
        assert!(!matches_contents(&data, &blue));
        assert!(!matches_contents(&Compound::new(), &red_many));
    }

    #[test]
    fn bulk_samples_both_cells_without_erasing_empty_memory_and_clears_both() {
        let mut head = Inventory::read(
            &fastnbt::to_bytes(&Compound::from([
                (STRICT.into(), Value::Byte(1)),
                (
                    KEY.into(),
                    Value::Compound(Compound::from([(
                        "1".into(),
                        Value::String("minecraft:book".into()),
                    )])),
                ),
            ]))
            .unwrap(),
            2,
        )
        .unwrap();
        let mut tail = Inventory::read(&fastnbt::to_bytes(&Compound::new()).unwrap(), 2).unwrap();
        let right = stack("minecraft:diamond", "right", 2);
        let left = stack("minecraft:iron_ingot", "left", 3);
        assert_eq!(
            head.insert(&fastnbt::to_bytes(&right).unwrap(), 64),
            Some(0)
        );
        assert_eq!(tail.insert(&fastnbt::to_bytes(&left).unwrap(), 64), Some(0));
        head.append(tail.clone());
        assert_eq!(remember_all(&mut head, &BTreeMap::new(), true), Some(true));
        assert_eq!(remember_all(&mut head, &BTreeMap::new(), true), Some(false));
        assert!(allows(head.entity_data(), 0, &right));
        assert!(!allows(head.entity_data(), 0, &left));
        assert!(reserved(head.entity_data(), 1));
        assert!(allows(head.entity_data(), 2, &left));
        assert!(!allows(head.entity_data(), 2, &right));
        tail.take_tail(&mut head, 2);
        assert!(reserved(tail.entity_data(), 0));
        assert!(!reserved(head.entity_data(), 2));
        head.append(tail.clone());
        head.entity_data_mut()
            .insert(KEY.into(), Value::Compound(Compound::new()));
        tail.take_tail(&mut head, 2);
        assert!(!configured(head.entity_data()));
        assert!(!configured(tail.entity_data()));
        assert_eq!(head.preview(0).unwrap().0, 2);
        assert_eq!(tail.preview(0).unwrap().0, 3);
    }

    #[test]
    fn unlocked_slot_memory_routes_automation_and_rejects_incompatible_exact_offers() {
        let marked = stack("minecraft:diamond", "keeper", 1);
        let other = stack("minecraft:diamond", "other", 3);
        let mut data = Compound::from([(
            KEY.into(),
            Value::Compound(Compound::from([
                ("1".into(), Value::Compound(marked.clone())),
                ("2".into(), Value::String("minecraft:diamond".into())),
            ])),
        )]);
        let mut inv = Inventory::read(&fastnbt::to_bytes(&data).unwrap(), 3).unwrap();
        assert!(!crate::locking::is_locked(inv.entity_data()));
        assert_eq!(
            inv.insert_slot(1, &fastnbt::to_bytes(&other).unwrap(), 64, false),
            None
        );
        assert_eq!(inv.insert(&fastnbt::to_bytes(&other).unwrap(), 64), Some(2));
        let mut offer = marked.clone();
        offer.insert("count".into(), Value::Int(7));
        assert_eq!(inv.insert(&fastnbt::to_bytes(&offer).unwrap(), 64), Some(1));
        let mut cold = Inventory::read(&inv.encode().unwrap(), 3).unwrap();
        assert!(cold.take(1, 7, None).is_some());
        assert!(reserved(cold.entity_data(), 1));
        assert!(!allows(cold.entity_data(), 1, &other));
        assert!(allows(cold.entity_data(), 1, &marked));
        assert!(!allows(
            cold.entity_data(),
            2,
            &stack("minecraft:iron_ingot", "other", 1)
        ));
        append(&mut data, cold.entity_data(), 3);
        let mut tail = Compound::new();
        take_tail(&mut tail, &mut data, 3);
        assert_eq!(slots(&tail), slots(cold.entity_data()));
        assert!(reserved(&data, 1));
        assert!(!reserved(&data, 4));
    }
}

#[cfg(test)]
mod personal_preset_tests {
    use super::*;

    #[test]
    fn absent_datapack_categories_do_not_rewrite_existing_settings() {
        let original = Compound::from([
            (
                KEY.into(),
                Value::Compound(Compound::from([(
                    "0".into(),
                    Value::String("minecraft:diamond".into()),
                )])),
            ),
            (STRICT.into(), Value::Byte(1)),
            ("Items".into(), Value::Int(12)),
        ]);
        let mut destination = original.clone();
        let template = sophisticated_template_data::Template {
            memory: None,
            no_sort: Some(sophisticated_template_data::NoSort {
                slots: vec![2],
                color: Default::default(),
            }),
            item_display: None,
        };
        let preset = PersonalPreset {
            no_sort: vec![2],
            ..PersonalPreset::default()
        };
        preset.apply_datapack(&mut destination, &template);
        assert_eq!(destination.get(KEY), original.get(KEY));
        assert_eq!(destination.get(STRICT), original.get(STRICT));
        assert_eq!(destination.get("Items"), original.get("Items"));
        assert_eq!(no_sort_slots(&destination).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn personal_archive_keeps_search_but_apply_preserves_live_main_settings() {
        use sophisticated_template_data::{MainSettingsContext, NoSortColor, SearchSettings};

        let mut source = Compound::from([
            (
                KEY.into(),
                Value::Compound(Compound::from([(
                    "0".into(),
                    Value::String("minecraft:diamond".into()),
                )])),
            ),
            (STRICT.into(), Value::Byte(1)),
        ]);
        set_no_sort(&mut source, [1]);
        set_no_sort_color(&mut source, NoSortColor::Blue);
        let saved_search = SearchSettings {
            phrase: "Diamond".into(),
            context: MainSettingsContext::Container,
            forget_in_container: true,
        };
        set_search_settings(&mut source, saved_search.clone());
        let preset = PersonalPreset::capture(&source, 27);
        let archived = preset.clone().into_value();
        let Value::Compound(ref archived_data) = archived else {
            panic!("personal settings archive is not a compound");
        };
        assert_eq!(search_settings(archived_data), saved_search);
        let loaded = PersonalPreset::from_value(archived).unwrap();
        assert_eq!(loaded, preset);
        let exported = loaded.export_settings().unwrap();
        assert_eq!(Some(exported.clone()), preset.export_settings());
        assert!(exported.contains(r#""searchPhrase":"Diamond""#));
        assert!(exported.contains(r#""mainSettingsContext":"container""#));

        let mut destination = Compound::from([
            ("Items".into(), Value::Int(12)),
            (SEARCH_PHRASE.into(), Value::String("Gold".into())),
            (MAIN_CONTEXT.into(), Value::String("player".into())),
            (FORGET_SEARCH.into(), Value::Byte(0)),
        ]);
        let original = destination.clone();
        loaded.clone().apply(&mut destination, 27);
        for key in [SEARCH_PHRASE, MAIN_CONTEXT, FORGET_SEARCH, "Items"] {
            assert_eq!(destination.get(key), original.get(key));
        }
        assert_eq!(slots(&destination), slots(&source));
        assert_eq!(destination.get(STRICT), Some(&Value::Byte(1)));
        assert_eq!(no_sort_slots(&destination).collect::<Vec<_>>(), [1]);
        assert_eq!(no_sort_color(&destination), NoSortColor::Blue);

        // Applying slot settings must neither add absent search fields nor
        // normalize unrelated existing data.
        let mut untouched = Compound::from([(FORGET_SEARCH.into(), Value::Int(7))]);
        loaded.apply(&mut untouched, 27);
        assert!(!untouched.contains_key(SEARCH_PHRASE));
        assert!(!untouched.contains_key(MAIN_CONTEXT));
        assert_eq!(untouched.get(FORGET_SEARCH), Some(&Value::Int(7)));
    }

    #[test]
    fn clips_slots_and_preserves_destination_cargo_and_extensions() {
        let sample = Compound::from([
            ("id".into(), Value::String("minecraft:paper".into())),
            ("count".into(), Value::Int(1)),
        ]);
        let source = Compound::from([
            (
                KEY.into(),
                Value::Compound(Compound::from([
                    ("0".into(), Value::Compound(sample.clone())),
                    ("32".into(), Value::String("minecraft:stone".into())),
                ])),
            ),
            (
                NO_SORT.into(),
                Value::IntArray(fastnbt::IntArray::new(vec![1, 35])),
            ),
            (STRICT.into(), Value::Byte(1)),
        ]);
        let mut destination = Compound::from([
            ("Items".into(), Value::Int(12)),
            ("Extension".into(), Value::String("keep".into())),
        ]);
        PersonalPreset::capture(&source, 54).apply(&mut destination, 27);
        assert_eq!(
            slots(&destination),
            Some(&Compound::from([("0".into(), Value::Compound(sample)),]))
        );
        assert_eq!(no_sort_slots(&destination).collect::<Vec<_>>(), vec![1]);
        assert_eq!(destination.get(STRICT), Some(&Value::Byte(1)));
        assert_eq!(destination.get("Items"), Some(&Value::Int(12)));
        assert_eq!(
            destination.get("Extension"),
            Some(&Value::String("keep".into()))
        );
    }
}
