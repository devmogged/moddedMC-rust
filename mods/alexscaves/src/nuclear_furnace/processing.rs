//! The five furnace slots and the released paid production cycle.

mod automation;
mod experience;

use std::collections::BTreeMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_ticks::{self, ScheduledBlock},
    content::{Content, ContentEvent, LOADED, NativeBlockDrop, World},
    crafting,
    interaction::{BlockUseResult, UseBlock},
    inventory_menu::{self, Access, ManagedChange, ManagedSlots, Validity},
    stacks::{self, StacksExtension},
};
use serde::{Deserialize, Serialize};

use super::{COMPONENT, CORE, core_at, criticality, failure, recipes, states};
use crate::{
    release_saved_fields::SavedFields,
    workstations::{MENU, normalize_stack},
};

const INPUT: usize = 0;
const ROD: usize = 1;
const BARREL: usize = 2;
const OUTPUT: usize = 3;
const WASTE: usize = 4;
const RODS: &str = "alexscaves:nuclear_furnace_rods";
const BARRELS: &str = "alexscaves:nuclear_furnace_barrels";
const WASTE_DRUM: &str = "alexscaves:waste_drum";
const BARREL_TICKS: i32 = 100;
const WASTE_PER_BARREL: i32 = 100;

const INPUT_ACCESS: Access = Access {
    take: true,
    insert: true,
};
const OUTPUT_ACCESS: Access = Access {
    take: true,
    insert: false,
};
const LOCKED: Access = Access {
    take: false,
    insert: false,
};
const ACCESS: [Access; 9] = [
    INPUT_ACCESS,
    INPUT_ACCESS,
    INPUT_ACCESS,
    OUTPUT_ACCESS,
    OUTPUT_ACCESS,
    LOCKED,
    LOCKED,
    LOCKED,
    LOCKED,
];

type Stack = BTreeMap<String, Value>;
type Slots = [Option<Stack>; crate::release_layouts::NUCLEAR_FURNACE_SLOTS];

#[derive(Deserialize, Serialize)]
struct View {
    pos: [i32; 3],
}

impl View {
    fn at(&self) -> Pos {
        let [x, y, z] = self.pos;
        Pos { x, y, z }
    }
}

struct Furnace {
    nbt: Stack,
    slots: Slots,
}

impl Furnace {
    fn load(bytes: &[u8]) -> Option<Self> {
        let mut nbt: Stack = fastnbt::from_bytes(bytes).ok()?;
        let bank = crate::release_layouts::FURNACE_SAVED_ITEMS_FIXED;
        let slots = bank.read_owned_rows_or_empty(nbt.remove(bank.key()), |fields| {
            Some(normalize_stack(fields.into_iter().collect()))
        });
        Some(Self { nbt, slots })
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        let mut nbt = self.nbt.clone();
        let bank = crate::release_layouts::FURNACE_SAVED_ITEMS_FIXED;
        let items = bank.encode(&self.slots, |fields| {
            Some(fields.clone().into_iter().collect())
        })?;
        nbt.insert(bank.key().into(), items);
        fastnbt::to_bytes(&nbt).ok()
    }

    fn menu(&self) -> Option<Vec<Option<Vec<u8>>>> {
        let mut slots = self
            .slots
            .iter()
            .map(|stack| stack.as_ref().map(fastnbt::to_bytes).transpose())
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        slots.resize_with(ACCESS.len(), || None);
        Some(slots)
    }
}

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    inventory_menu::require_managed()?;
    inventory_menu::require_before_slots()?;
    stacks::require()?.require_extension(StacksExtension::Match)?;
    if recipes::mode().custom() {
        moddedmc_api::resources::require()?;
        moddedmc_api::tags::require()?;
    } else {
        crafting::require()?.require_cooking()?;
    }
    block_ticks::require()?;
    automation::require()?;
    crafting::require()?.require_cooking_experience_by_id()?;
    content.require_content_block_loot()
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    block_ticks::require()
        .map_err(missing)?
        .register::<Cooking>(registry, CORE)?;
    automation::register(registry)?;
    content.on_content_block_loot(registry, drops)
}

pub(crate) fn use_block(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    let pos = core_at(event.world, event.position, event.state)?;
    let snapshot = event.world.entity_snapshot(pos)?;
    let machine = Furnace::load(&snapshot.nbt)?;
    let entity = event.player?;
    let player = entity.as_player()?;
    let menu = *MENU.get()?;
    let context = fastnbt::to_bytes(&View {
        pos: [pos.x, pos.y, pos.z],
    })
    .ok()?;
    let open = inventory_menu::require_managed().ok()?.open(
        &player,
        menu,
        snapshot.incarnation,
        "Nuclear Furnace",
        ManagedSlots {
            world: event.world,
            access: &ACCESS,
            controls: &[],
            context: &context,
        },
        || machine.menu(),
    );
    if open {
        criticality::remember(event.world, pos, snapshot.incarnation, entity);
    }
    if open
        && let Ok(screens) = moddedmc_api::native_screen::require()
        && screens.available(&player)
    {
        use crate::release_layouts::{FURNACE_PLAYER, furnace_native_slots};
        use moddedmc_api::native_screen::{Layout, Role, State, Texture, TextureRegion};
        let slots = furnace_native_slots(|index| {
            if ACCESS[usize::from(index)].insert {
                Role::Input
            } else {
                Role::Result
            }
        });
        screens.show_textured(
            &player,
            menu,
            snapshot.incarnation,
            Layout {
                width: 176,
                height: 166,
                inventory: FURNACE_PLAYER,
                slots: &slots,
            },
            State::default(),
            Texture {
                resource: "alexscaves:textures/gui/nuclear_furnace.png",
                width: 256,
                height: 256,
                status_y: 0,
                regions: &[TextureRegion {
                    x: 0,
                    y: 0,
                    u: 0,
                    v: 0,
                    width: 176,
                    height: 166,
                }],
            },
        );
    }
    Some(if open {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) fn valid(event: Validity<'_>) -> bool {
    let Ok(view) = fastnbt::from_bytes::<View>(event.context) else {
        return false;
    };
    let at = event.player.position();
    let [x, y, z] = view.pos.map(|coord| f64::from(coord) + 0.5);
    (at.x - x).powi(2) + (at.y - y).powi(2) + (at.z - z).powi(2) <= 64.0
        && event.world.entity_snapshot(view.at()).is_some_and(|snap| {
            snap.incarnation == event.inventory
                && states().is_some_and(|s| s.cores.contains(&snap.state))
        })
}

fn tagged(stack: &[u8], tag: &str) -> bool {
    stacks::require().is_ok_and(|stacks| stacks.in_tag(stack, tag) == Some(true))
}

pub(crate) fn accepts(_context: &[u8], slot: u8, stack: &[u8]) -> bool {
    match usize::from(slot) {
        INPUT => true,
        ROD => tagged(stack, RODS),
        BARREL => tagged(stack, BARRELS),
        _ => false,
    }
}

pub(crate) fn route(_context: &[u8], stack: &[u8]) -> u64 {
    if tagged(stack, RODS) {
        1 << ROD
    } else if tagged(stack, BARRELS) {
        1 << BARREL
    } else {
        1 << INPUT
    }
}

fn read_slot(slot: Option<&[u8]>) -> Option<Option<Stack>> {
    slot.map(|bytes| fastnbt::from_bytes(bytes).map(normalize_stack))
        .transpose()
        .ok()
}

// The host's real menu reserializes typed components (for example text). Do
// not mistake another encoding of the same stack for a stale output snapshot.
fn same_preimage(expected: &Option<Stack>, before: Option<&[u8]>) -> Option<bool> {
    let observed = read_slot(before)?;
    if *expected == observed {
        return Some(true);
    }
    let (Some(expected), Some(observed)) = (expected, observed) else {
        return Some(false);
    };
    let other_fields = |a: &Stack, b: &Stack| {
        a.iter()
            .all(|(name, value)| name == "components" || b.get(name) == Some(value))
    };
    if !other_fields(expected, &observed) || !other_fields(&observed, expected) {
        return Some(false);
    }
    stacks::require().ok()?.matches_components(
        &fastnbt::to_bytes(expected).ok()?,
        before?,
        true,
        true,
    )
}

pub(crate) fn menu_change(mut event: ManagedChange<'_>) {
    let result = (|| {
        let pos = fastnbt::from_bytes::<View>(event.context).ok()?.at();
        let world = event.change.world;
        let snapshot = world.entity_snapshot(pos)?;
        if snapshot.incarnation != event.change.inventory {
            return None;
        }
        let mut machine = Furnace::load(&snapshot.nbt)?;
        let before = event.change.before_slots()?;
        let after = event.change.slots();
        if before.len() != ACCESS.len() || after.len() != ACCESS.len() {
            return None;
        }
        for (slot, before) in machine.slots.iter().zip(before) {
            if !same_preimage(slot, before)? {
                return None;
            }
        }
        let previous_input = machine.slots[INPUT].take();
        // Both cooked output and the waste drum use the released ResultSlot.
        let previous_results =
            [OUTPUT, WASTE].map(|slot| machine.slots[slot].as_ref().map_or(0, count));
        for (slot, next) in machine.slots.iter_mut().zip(after) {
            *slot = read_slot(next)?;
        }
        if recipe_input(previous_input.as_ref()) != recipe_input(machine.slots[INPUT].as_ref()) {
            SavedFields::set_cook_time(&mut machine.nbt, 0);
        }
        let paid = [OUTPUT, WASTE]
            .into_iter()
            .zip(previous_results)
            .any(|(slot, before)| before > machine.slots[slot].as_ref().map_or(0, count));
        let experience = if paid {
            let claims = experience::take(&mut machine.nbt);
            if let Some(claims) = claims {
                Some((
                    experience::position(world, event.change.player_uuid)?,
                    claims,
                ))
            } else {
                None
            }
        } else {
            None
        };
        let bytes = machine.bytes()?;
        if !event.commit_block_entity(pos, &snapshot, &bytes) {
            return None;
        }
        if paid {
            let recipe_ids = experience.as_ref().map_or_else(Vec::new, |(_, claims)| {
                claims
                    .iter()
                    .filter_map(|(id, count)| {
                        (matches!(count, Value::Int(n) if *n > 0)
                            && recipes::experience(world, id).is_some())
                        .then_some(id.as_str())
                    })
                    .collect()
            });
            event.record_cooking_result(&[OUTPUT as u8, WASTE as u8], &recipe_ids);
        }
        Some((world, pos, experience))
    })();
    if let Some((world, pos, earned)) = result {
        if let Some((player, claims)) = earned {
            experience::award(world, player, claims);
        }
        schedule(world, pos);
    }
}

fn recipe_input(stack: Option<&Stack>) -> Option<(Option<&Value>, Option<&Value>)> {
    stack.map(|item| (item.get("id"), item.get("components")))
}

pub(super) fn schedule(world: World<'_>, pos: Pos) {
    if let Ok(ticks) = block_ticks::require() {
        ticks.schedule(world, pos, 1);
    }
}

pub(crate) fn on_changes(world: World<'_>, events: &[ContentEvent]) {
    criticality::cache_events(world, events);
    let Some(states) = states() else { return };
    for event in events {
        if event.reason == LOADED && states.cores.contains(&event.state) {
            schedule(world, event.position);
        }
    }
}

fn stack(id: &str) -> Stack {
    Stack::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
    ])
}

fn count(item: &Stack) -> i32 {
    match item.get("count") {
        Some(Value::Int(count)) => *count,
        _ => 1,
    }
}

fn consume(slot: &mut Option<Stack>) {
    if let Some(item) = slot {
        let remaining = count(item) - 1;
        if remaining > 0 {
            item.insert("count".into(), Value::Int(remaining));
        } else {
            *slot = None;
        }
    }
}

fn output_stack(stacks: stacks::ItemStacks, slot: &Option<Stack>, added: Stack) -> Option<Stack> {
    let Some(item) = slot else { return Some(added) };
    if item.get("id") != added.get("id") {
        return None;
    }
    let bytes = fastnbt::to_bytes(item).ok()?;
    if item.get("components") != added.get("components")
        && stacks.matches_components(&bytes, &fastnbt::to_bytes(&added).ok()?, true, true)
            != Some(true)
    {
        return None;
    }
    let total = count(item).checked_add(count(&added))?;
    if u32::try_from(total).ok()? > stacks.info(&bytes)?.max_count {
        return None;
    }
    let mut result = item.clone();
    result.insert("count".into(), Value::Int(total));
    Some(result)
}

struct Cooking;

impl ScheduledBlock for Cooking {
    fn tick(world: World<'_>, pos: Pos, _state: u32) {
        if tick(world, pos) == Some(true) {
            schedule(world, pos);
        }
    }
}

fn tick(world: World<'_>, pos: Pos) -> Option<bool> {
    let snapshot = world.entity_snapshot(pos)?;
    let mut machine = Furnace::load(&snapshot.nbt)?;
    let stacks = stacks::require().ok()?;
    let old = SavedFields::read(&machine.nbt);
    if let Some(mode) = failure::pending(world, pos, old.waste) {
        return Some(!failure::settle(world, pos, mode));
    }
    let old_fission = old.fission_time;
    let mut fission = old_fission.max(0);
    let mut cook = old.cook_time.max(0);
    let mut waste = old.waste;
    let mode = recipes::mode();
    let recipe = machine.slots[INPUT].as_ref().and_then(|input| {
        let Value::String(id) = input.get("id")? else {
            return None;
        };
        mode.find(world, id, &fastnbt::to_bytes(input).ok()?)
    });
    let current = recipe
        .as_ref()
        .map(|recipe| Value::String(recipe.id.clone()));
    let recipe_changed = machine.nbt.get("Recipe") != current.as_ref();
    if recipe_changed {
        machine.nbt.remove("Recipe");
        if let Some(current) = current {
            machine.nbt.insert("Recipe".into(), current);
        }
        cook = 0;
    } else if let Some(recipe) = recipe {
        let result = fastnbt::from_bytes(&recipe.result).ok()?;
        let limit = mode.cook_ticks(recipe.ticks);
        if let Some(output) = output_stack(stacks, &machine.slots[OUTPUT], result) {
            if fission == 0 {
                if machine.slots[ROD]
                    .as_ref()
                    .and_then(|rod| fastnbt::to_bytes(rod).ok())
                    .is_some_and(|rod| tagged(&rod, RODS))
                {
                    fission = mode.fission_ticks();
                    waste = waste.saturating_add(WASTE_PER_BARREL);
                    consume(&mut machine.slots[ROD]);
                }
                cook = 0;
            } else if u32::try_from(cook).ok()? < limit {
                cook += 1;
            } else {
                consume(&mut machine.slots[INPUT]);
                machine.slots[OUTPUT] = Some(output);
                experience::completed(&mut machine.nbt, &recipe.id);
                cook = 0;
            }
        } else {
            cook = 0;
        }
    }
    fission = fission.saturating_sub(1).max(0);
    let (barrel, barreling, recovered) =
        fill_barrel(stacks, &mut machine.slots, &mut waste, old.barrel_time);
    let changed = recipe_changed
        || old_fission != fission
        || cook != old.cook_time
        || waste != old.waste
        || barrel != old.barrel_time;
    if changed {
        SavedFields {
            waste,
            cook_time: cook,
            fission_time: fission,
            barrel_time: barrel,
        }
        .write_to(&mut machine.nbt);
        let bytes = machine.bytes()?;
        let saved = inventory_menu::require_managed().ok()?.mutate(
            world,
            *MENU.get()?,
            snapshot.incarnation,
            &ACCESS,
            &machine.menu()?,
            || world.compare_entity(pos, &snapshot, &bytes),
        );
        if !saved {
            return Some(true);
        }
        if recovered {
            criticality::reward_recovery(world, pos, snapshot.incarnation);
        }
        if failure::overfull(waste) {
            return Some(!failure::settle(world, pos, failure::Mode::Automatic));
        }
    }
    Some(fission > 0 || old_fission > 0 || barreling || recipe_changed)
}

fn fill_barrel(
    stacks: stacks::ItemStacks,
    slots: &mut Slots,
    waste: &mut i32,
    barrel: i32,
) -> (i32, bool, bool) {
    let filled = (*waste >= WASTE_PER_BARREL
        && slots[BARREL]
            .as_ref()
            .and_then(|item| fastnbt::to_bytes(item).ok())
            .is_some_and(|item| tagged(&item, BARRELS)))
    .then(|| output_stack(stacks, &slots[WASTE], stack(WASTE_DRUM)))
    .flatten();
    let Some(output) = filled else {
        return (0, false, false);
    };
    if barrel < BARREL_TICKS {
        return (barrel + 1, true, false);
    }
    consume(&mut slots[BARREL]);
    slots[WASTE] = Some(output);
    let earlier_tier = criticality::level(*waste);
    *waste -= WASTE_PER_BARREL;
    (
        0,
        true,
        earlier_tier == 3 && criticality::level(*waste) <= 2,
    )
}

pub(super) fn saved_waste(bytes: &[u8]) -> Option<i32> {
    let nbt = fastnbt::from_bytes(bytes).ok()?;
    Some(SavedFields::read(&nbt).waste)
}

pub(super) fn failure_contents(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    Furnace::load(bytes)?
        .slots
        .into_iter()
        .flatten()
        .map(|fields| {
            moddedmc_block_components::stack_images::native_image(fields.into_iter().collect())
        })
        .collect()
}

fn drops(drop: NativeBlockDrop<'_>) -> Option<Vec<Vec<u8>>> {
    if let Some(stacks) =
        crate::abyssal_altar::drops(&drop).or_else(|| crate::barrels::drops(&drop))
    {
        return Some(stacks);
    }
    let states = states()?;
    if !states.cores.contains(&drop.state) {
        return None;
    }
    let machine = Furnace::load(drop.block_entity?)?;
    let mut items = vec![fastnbt::to_bytes(&stack(COMPONENT)).ok()?];
    for item in machine.slots.into_iter().flatten() {
        items.push(fastnbt::to_bytes(&item).ok()?);
    }
    Some(items)
}

#[cfg(test)]
mod fixed_saved_bank_tests {
    use super::*;
    use crate::release_layouts::FURNACE_SAVED_ITEMS;

    fn row(index: i8, marker: i32) -> Value {
        Value::Compound(std::collections::HashMap::from([
            ("Slot".into(), Value::Byte(index)),
            ("id".into(), Value::String("minecraft:iron_ingot".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(std::collections::HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(std::collections::HashMap::from([(
                        "FurnaceBankCase".into(),
                        Value::Int(marker),
                    )])),
                )])),
            ),
        ]))
    }

    #[test]
    fn generated_furnace_bank_preserves_fixed_native_rows_and_legacy_default()
    -> Result<(), Box<dyn std::error::Error>> {
        let bank = FURNACE_SAVED_ITEMS;
        let values = [
            None,
            Some(Value::Int(17)),
            Some(Value::List(vec![
                row(4, 1),
                row(5, 99),
                row(-1, 99),
                row(1, 2),
                row(4, 3),
            ])),
        ];
        for value in values {
            let mut data = Stack::from([("Unrelated".into(), Value::Int(37))]);
            if let Some(value) = value {
                data.insert(bank.key().into(), value);
            }
            let raw = fastnbt::to_bytes(&data)?;
            let mut expected = data;
            let old_slots: Slots = match expected.remove(bank.key()) {
                Some(Value::List(items)) => bank.read_rows(items, |fields| {
                    Some(normalize_stack(fields.into_iter().collect()))
                }),
                _ => Slots::default(),
            };
            let machine = Furnace::load(&raw).ok_or("furnace load")?;
            assert_eq!(machine.slots, old_slots);
            let encoded = bank
                .encode(&old_slots, |fields| {
                    Some(fields.clone().into_iter().collect())
                })
                .ok_or("furnace rows")?;
            expected.insert(bank.key().into(), encoded);
            let saved = machine.bytes().ok_or("furnace save")?;
            assert_eq!(fastnbt::from_bytes::<Stack>(&saved)?, expected);
        }
        Ok(())
    }
}

#[cfg(test)]
mod native_screen_tests {
    use super::ACCESS;
    use crate::release_layouts::{FURNACE_PLAYER, FURNACE_SLOTS, furnace_native_slots};
    use moddedmc_api::native_screen::{Role, Slot};

    fn fields(slot: Slot) -> (u8, u16, u16, u8) {
        (slot.index, slot.x, slot.y, slot.role as u8)
    }

    #[test]
    fn generated_native_furnace_screen_preserves_caller_roles_and_visible_slots() {
        let previous = FURNACE_SLOTS.map(|(index, x, y)| Slot {
            index,
            role: if ACCESS[usize::from(index)].insert {
                Role::Input
            } else {
                Role::Result
            },
            x,
            y,
        });
        let generated = furnace_native_slots(|index| {
            if ACCESS[usize::from(index)].insert {
                Role::Input
            } else {
                Role::Result
            }
        });
        assert_eq!(generated.map(fields), previous.map(fields));
        assert_eq!(generated.map(|slot| slot.index), [0, 1, 2, 3, 4]);
        assert_eq!(
            generated.map(|slot| slot.role as u8),
            [
                Role::Input as u8,
                Role::Input as u8,
                Role::Input as u8,
                Role::Result as u8,
                Role::Result as u8,
            ]
        );
        assert_eq!(FURNACE_PLAYER, [8, 84, 142]);
    }
}
