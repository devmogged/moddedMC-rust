//! Quark 4.1-490 FeedingTroughBlockEntity. The inventory owns the RNG stream.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, ContentEvent},
    block_physics,
    content::{Content, EntitySnapshot, World, WorldExtension},
    interaction::{BlockUseResult, UseBlock},
    inventory_menu::{self, Access, Managed, ManagedChange, ManagedSlots, MenuKind, Validity},
    stacks::{self, StacksExtension},
};

use crate::{CONTENT, change_count};

mod animals;
pub(crate) use animals::goal;
mod automation;

pub(crate) const ID: &str = "quark:feeding_trough";
const SIZE: usize = 9;
const ACCESS: [Access; SIZE] = [Access {
    take: true,
    insert: true,
}; SIZE];
static MENU: OnceLock<(Managed, MenuKind)> = OnceLock::new();
static STATES: OnceLock<[u32; 2]> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if !crate::module_enabled("feeding-trough.json") {
        return Ok(());
    }
    content.require_active_entity_tick_end()?;
    block_physics::require_state_landing()?;
    content.require_dynamic_comparator_output()?;
    content.require_replaced()?;
    for extension in [
        WorldExtension::CompareState,
        WorldExtension::ContentEntityTransaction,
        WorldExtension::Dimension,
        WorldExtension::ComparatorOutputUpdate,
    ] {
        content.require_extension(extension)?;
    }
    stacks::require()?.require_extension(StacksExtension::Match)?;
    inventory_menu::require_managed()?;
    inventory_menu::require_durable_checkpoint()?;
    automation::require()?;
    animals::require(content)
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    animals::register(reg)?;
    block_physics::require_state_landing()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(reg, "quark:feeding_trough[full=true]", 1.0, 0.2)?;
    let menu =
        inventory_menu::require_managed().map_err(|_| RegistrationError::InvalidDefinition)?;
    let kind = menu.register(
        reg,
        changed,
        |_| {},
        valid,
        |_, slot, _| usize::from(slot) < SIZE,
        |_, _| (1 << SIZE) - 1,
    )?;
    MENU.set((menu, kind))
        .map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) fn active() -> bool {
    MENU.get().is_some()
}

fn states() -> Option<&'static [u32; 2]> {
    MENU.get()?;
    if STATES.get().is_none() {
        let content = CONTENT.get()?;
        let _ = STATES.set([
            content.state("quark:feeding_trough[full=false]")?,
            content.state("quark:feeding_trough[full=true]")?,
        ]);
    }
    STATES.get()
}

pub(crate) fn is_trough(state: u32) -> bool {
    states().is_some_and(|ids| ids.contains(&state))
}

type Slots = [Option<Vec<u8>>; SIZE];

#[derive(Default)]
struct Trough {
    slots: Slots,
    seed: i64,
    extra: HashMap<String, Value>,
}

impl Trough {
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut result = Self::default();
        if bytes.is_empty() {
            return Some(result);
        }
        let mut fields: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
        if let Some(Value::Long(seed)) = fields.remove("rng") {
            result.seed = seed;
        }
        if let Some(items) = fields.remove("Items") {
            let Value::List(items) = items else {
                return None;
            };
            for entry in items {
                let Value::Compound(mut entry) = entry else {
                    return None;
                };
                let Value::Byte(index) = entry.remove("Slot")? else {
                    return None;
                };
                let slot = result.slots.get_mut(usize::try_from(index).ok()?)?;
                if slot.is_some() {
                    return None;
                }
                *slot = Some(fastnbt::to_bytes(&entry).ok()?);
            }
        }
        result.extra = fields;
        Some(result)
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        let mut fields = self.extra.clone();
        let mut items = Vec::new();
        for (i, slot) in self.slots.iter().enumerate() {
            if let Some(stack) = slot {
                let mut entry: HashMap<String, Value> = fastnbt::from_bytes(stack).ok()?;
                entry.insert("Slot".into(), Value::Byte(i8::try_from(i).ok()?));
                items.push(Value::Compound(entry));
            }
        }
        fields.insert("Items".into(), Value::List(items));
        fields.insert("rng".into(), Value::Long(self.seed));
        fastnbt::to_bytes(&fields).ok()
    }

    fn contains(&self, slot: usize, item: &[u8]) -> bool {
        self.slots
            .get(slot)
            .and_then(Option::as_deref)
            .is_some_and(|stack| {
                crate::item_id(stack).is_some_and(|id| crate::item_id(item).as_ref() == Some(&id))
                    && stacks::require().is_ok_and(|api| {
                        api.matches_components(stack, item, true, true) == Some(true)
                    })
            })
    }

    fn consume(&mut self, index: usize) -> Option<Vec<u8>> {
        let slot = self.slots.get_mut(index)?;
        let stack = slot.as_ref()?;
        let remaining = change_count(stack, -1)?;
        let unit = change_count(
            stack,
            1 - i32::try_from(stacks::require().ok()?.info(stack)?.count).ok()?,
        )?;
        *slot = (!remaining.is_empty()).then_some(remaining);
        Some(unit)
    }

    fn full(&self) -> bool {
        self.slots.iter().any(Option::is_some)
    }

    fn signal(&self) -> u8 {
        let Ok(api) = stacks::require() else { return 0 };
        let sum: f32 = self
            .slots
            .iter()
            .flatten()
            .filter_map(|stack| {
                let info = api.info(stack)?;
                Some(info.count as f32 / info.max_count as f32)
            })
            .sum();
        u8::from(self.full()) + (sum / SIZE as f32 * 14.0).floor() as u8
    }

    fn matches_view<'a>(&self, slots: impl ExactSizeIterator<Item = Option<&'a [u8]>>) -> bool {
        let Ok(api) = stacks::require() else {
            return false;
        };
        slots.len() == SIZE
            && slots
                .enumerate()
                .all(|(i, item)| match (self.slots[i].as_deref(), item) {
                    (Some(left), Some(right)) => {
                        self.contains(i, right)
                            && api
                                .info(left)
                                .zip(api.info(right))
                                .is_some_and(|(a, b)| a.count == b.count)
                    }
                    (None, None) => true,
                    _ => false,
                })
    }
}

fn read(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Trough)> {
    let snapshot = world.entity_snapshot(pos)?;
    if !is_trough(snapshot.state) {
        return None;
    }
    let trough = Trough::read(&snapshot.nbt)?;
    Some((snapshot, trough))
}

fn decode(context: &[u8]) -> Option<Pos> {
    let bytes: &[u8; 12] = context.try_into().ok()?;
    Some(Pos {
        x: i32::from_le_bytes(bytes[0..4].try_into().ok()?),
        y: i32::from_le_bytes(bytes[4..8].try_into().ok()?),
        z: i32::from_le_bytes(bytes[8..12].try_into().ok()?),
    })
}

fn valid(view: Validity<'_>) -> bool {
    decode(view.context).is_some_and(|pos| {
        let moddedmc_api::Position { x, y, z, .. } = view.player.position();
        let [cx, cy, cz] = pos.center();
        (x - cx).powi(2) + (y - cy).powi(2) + (z - cz).powi(2) <= 64.
            && view.world.dimension_id() == Some(view.player.dimension())
            && view
                .world
                .entity_snapshot(pos)
                .is_some_and(|s| s.incarnation == view.inventory && is_trough(s.state))
    })
}

fn refresh(world: World<'_>, pos: Pos, snapshot: &EntitySnapshot, trough: &Trough) {
    if let Some(states) = states() {
        let state = states[usize::from(trough.full())];
        if snapshot.state != state {
            world.compare_state(pos, snapshot.state, state);
        }
    }
    world.update_comparator_output(pos);
}

fn changed(mut event: ManagedChange<'_>) {
    let Some(pos) = decode(event.context) else {
        return;
    };
    let world = event.change.world;
    let Some((before, mut trough)) = read(world, pos) else {
        return;
    };
    if before.incarnation != event.change.inventory
        || event.change.overflow().len() != 0
        || !event
            .change
            .before_slots()
            .is_some_and(|old| trough.matches_view(old))
        || event.change.slots().len() != SIZE
    {
        return;
    }
    for (slot, next) in trough.slots.iter_mut().zip(event.change.slots()) {
        *slot = next.map(<[u8]>::to_vec);
    }
    if let Some(bytes) = trough.bytes()
        && event.commit_block_entity(pos, &before, &bytes)
    {
        refresh(world, pos, &before, &trough);
    }
}

pub(crate) fn use_block(event: &UseBlock<'_>) -> BlockUseResult {
    let Some(player) = event.player.and_then(|p| p.as_player()) else {
        return BlockUseResult::Pass;
    };
    let world = event.world;
    let pos = event.position;
    let (Some(&(menu, kind)), Some(before)) = (MENU.get(), world.entity_snapshot(pos)) else {
        return BlockUseResult::Fail;
    };
    let context = [pos.x, pos.y, pos.z].map(i32::to_le_bytes).concat();
    if menu.open(
        &player,
        kind,
        before.incarnation,
        "Feeding Trough",
        ManagedSlots {
            world,
            access: &ACCESS,
            controls: &[],
            context: &context,
        },
        || {
            let (current, trough) = read(world, pos)?;
            (current.incarnation == before.incarnation).then(|| Vec::from(trough.slots))
        },
    ) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

pub(crate) fn comparator(world: World<'_>, pos: Pos) -> u8 {
    read(world, pos).map_or(0, |(_, trough)| trough.signal())
}

pub(crate) fn replaced(world: World<'_>, event: &ContentEvent) {
    if !is_trough(event.previous)
        || is_trough(event.state)
        || matches!(event.reason, abi::MOVED_STATE_CHANGED | abi::UNLOADED)
    {
        return;
    }
    if let Some(trough) = world
        .block_entity(event.position)
        .and_then(|b| Trough::read(&b))
        && let Ok(stacks) = stacks::require()
    {
        for stack in trough.slots.into_iter().flatten() {
            stacks.spawn(world, event.position.center(), [0., 0.1, 0.], &stack);
        }
    }
}

pub(crate) use animals::tick;
pub(crate) use automation::{plan_entity_output, receive, take, transfer_hopper};
