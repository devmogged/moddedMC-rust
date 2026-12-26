//! Packed pairs and columns are one portable item. Journal the tape debit,
//! group removal/output and group placement using exact cell preimages.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_output::{self, BreakDecision, CellEdit, NonPlayerBreak, PlayerBreak},
    content::{EntitySnapshot, World},
    fluid_world,
    interaction::{BlockUseResult, PreUseRay, UseBlock},
    multi_entity_cas::{self, Participant},
    player_transactions::SlotEdit,
};

use crate::{
    API,
    blocks::{self, Family, HORIZONTAL, horizontal_facing},
    double_chests, filters,
    inventory::{Compound, Inventory, decode_stack},
    links, packing, tanks, tape_visual,
};

const GROUP: &str = "sophisticatedstorage:packed_group";

pub(crate) const DOUBLE_RECIPES: &[&str] = &[
    "sophisticatedstorage:double_copper_chest",
    "sophisticatedstorage:double_iron_chest",
    "sophisticatedstorage:double_iron_chest_from_copper_chest",
    "sophisticatedstorage:double_gold_chest",
    "sophisticatedstorage:double_diamond_chest",
    "sophisticatedstorage:double_netherite_chest",
];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    multi_entity_cas::require_player()?;
    multi_entity_cas::require_player_output()?;
    multi_entity_cas::require_admitted_placement()?;
    multi_entity_cas::require_player_removal()?;
    let output = block_output::require()?;
    output.require_multi_cell_break()?;
    multi_entity_cas::require_player_cells()?;
    output.require_non_player_break()?;
    fluid_world::require()?;
    moddedmc_api::mobs::require()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let output = block_output::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    output.on_player_break(registry, player_break)?;
    output.on_non_player_break(registry, non_player_break)
}

fn is_group(state: u32, bytes: &[u8]) -> bool {
    (blocks::storage(state).is_some_and(|storage| storage.family == Family::Chest)
        && double_chests::is_double(state))
        || (tanks::is_state(state) && tanks::is_group_data(bytes))
}

fn cells(
    world: World<'_>,
    pos: Pos,
    state: u32,
    packed: bool,
) -> Option<Vec<(Pos, EntitySnapshot)>> {
    if tanks::is_state(state) {
        tanks::packing_cells(world, pos, packed)
    } else {
        double_chests::packing_pair(world, pos, packed)
    }
}

fn property<'a>(description: &'a str, name: &str) -> Option<&'a str> {
    description.split(['[', ',', ']']).find_map(|part| {
        let (key, value) = part.split_once('=')?;
        (key == name).then_some(value)
    })
}

struct Payload {
    id: String,
    wood: Option<String>,
    data: Vec<Compound>,
}

impl Payload {
    fn has_contents(&self) -> bool {
        self.data.iter().any(|entity| {
            ["Items", "UpgradeItems"].iter().any(
                |key| matches!(entity.get(*key), Some(Value::List(items)) if !items.is_empty()),
            ) || entity.contains_key("tankFluid")
        })
    }

    fn valid(&self) -> bool {
        if let Some(storage) = blocks::STORAGE
            .iter()
            .find(|s| s.id == self.id && s.family == Family::Chest)
        {
            return self.data.len() == 2
                && self
                    .wood
                    .as_deref()
                    .is_none_or(|wood| crate::wood::TYPES.contains(&wood))
                && self.data.iter().all(|entity| {
                    filters::item_id(entity) == Some(self.id.as_str())
                        && fastnbt::to_bytes(entity)
                            .ok()
                            .and_then(|bytes| Inventory::read_storage(&bytes, storage))
                            .is_some()
                });
        }
        self.wood.is_none()
            && (tanks::validate_group_data(&self.id, &self.data)
                || (tanks::is_id(&self.id)
                    && crate::linked_storage::valid_fluid_column_shells(&self.id, &self.data)))
    }

    fn from_cells(cells: &[(Pos, EntitySnapshot)]) -> Option<Self> {
        let (_, root) = cells.first()?;
        let description = API.get()?.content.describe_state(root.state)?;
        let id = description.split_once('[')?.0.to_owned();
        let wood = property(&description, "wood").map(str::to_owned);
        let data = cells
            .iter()
            .map(|(_, cell)| {
                let mut entity: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
                entity.remove(packing::PACKED);
                entity.remove("controllerPos");
                crate::controller::automatic::forget(&mut entity);
                for coordinate in ["x", "y", "z"] {
                    entity.remove(coordinate);
                }
                Some(entity)
            })
            .collect::<Option<Vec<_>>>()?;
        let result = Self { id, wood, data };
        result.valid().then_some(result)
    }

    fn encode(&self, root: &EntitySnapshot) -> Option<Vec<u8>> {
        let item = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String(self.id.clone())),
            ("count".into(), Value::Int(1)),
        ]))
        .ok()?;
        let item = blocks::storage(root.state)
            .and_then(|storage| crate::wood::decorate_drop(root.state, storage, &item))
            .unwrap_or(item);
        let item = crate::names::packed(&[&self.id])
            .rolled(
                &self.id,
                &item,
                &root.nbt,
                moddedmc_api::stacks::MAX_STACK_BYTES,
            )
            .unwrap_or(item);
        let linked = self
            .data
            .first()
            .is_some_and(crate::linked_storage::is_pair_primary);
        let item = if linked
            || (tanks::is_id(&self.id)
                && crate::linked_storage::valid_fluid_column_shells(&self.id, &self.data))
        {
            item
        } else {
            packing::wrap_item(&item)?
        };
        let mut item: Compound = fastnbt::from_bytes(&item).ok()?;
        let mut group = Compound::from([(
            "cells".into(),
            Value::List(self.data.iter().cloned().map(Value::Compound).collect()),
        )]);
        if let Some(wood) = &self.wood {
            group.insert("wood".into(), Value::String(wood.clone()));
        }
        links::tool_data(&mut item)?.insert(GROUP.into(), Value::Compound(group));
        filters::make_compound(&mut item, "components")?
            .insert("minecraft:max_stack_size".into(), Value::Int(1));
        let bytes = fastnbt::to_bytes(&item).ok()?;
        (bytes.len() <= moddedmc_api::stacks::MAX_STACK_BYTES).then_some(bytes)
    }

    fn decode(stack: &Compound) -> Option<Self> {
        if stack.get("count") != Some(&Value::Int(1)) {
            return None;
        }
        let group = group_data(stack)?;
        let Value::List(cells) = group.get("cells")? else {
            return None;
        };
        if !(2..=tanks::MAX_COLUMN_HEIGHT).contains(&cells.len()) {
            return None;
        }
        let data = cells
            .iter()
            .map(|cell| match cell {
                Value::Compound(entity) if !entity.contains_key(packing::PACKED) => {
                    Some(entity.clone())
                }
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let wood = match group.get("wood") {
            Some(Value::String(wood)) => Some(wood.clone()),
            None => None,
            _ => return None,
        };
        let result = Self {
            id: filters::item_id(stack)?.to_owned(),
            wood,
            data,
        };
        result.valid().then_some(result)
    }
}

fn group_data(stack: &Compound) -> Option<&Compound> {
    filters::compound(
        filters::compound(
            filters::compound(stack, "components")?,
            "minecraft:custom_data",
        )?,
        GROUP,
    )
}

pub(crate) fn tank_cells(stack: &Compound) -> Option<Vec<Compound>> {
    let payload = Payload::decode(stack)?;
    tanks::is_id(&payload.id).then_some(payload.data)
}

pub(crate) fn replace_cells(stack: &mut Compound, cells: Vec<Compound>) -> Option<()> {
    let Value::Compound(group) = links::tool_data(stack)?.get_mut(GROUP)? else {
        return None;
    };
    group.insert(
        "cells".into(),
        Value::List(cells.into_iter().map(Value::Compound).collect()),
    );
    Payload::decode(stack).map(|_| ())
}

/// Match the separate double-chest tier recipes and preserve the full group
/// for either chest or tank tier upgrades. Reject all unrelated conversions.
pub(crate) fn finish_upgrade(
    recipe: &moddedmc_api::crafting::Finish<'_>,
) -> Option<moddedmc_api::crafting::Finished> {
    let mut sources = recipe.grid.iter().filter(|stack| has_payload(stack));
    let mut item = decode_stack(sources.next()?)?;
    if sources.next().is_some() {
        return None;
    }
    let mut payload = Payload::decode(&item)?;
    // Group recipes do not yet resize the separate canonical bank. Never
    // make a linked shell appear upgraded without moving its real contents.
    if payload.data.iter().any(|cell| {
        crate::linked_storage::is_pair_primary(cell) || tanks::linked_marker_shell(cell)
    }) {
        return None;
    }
    let result = decode_stack(recipe.result)?;
    let id = filters::item_id(&result)?;
    if tanks::is_id(&payload.id) {
        if !tanks::is_id(id)
            || !crate::tanks::ids().any(|tier| {
                recipe.recipe == tier
                    || recipe.recipe == "sophisticatedstorage:iron_tank_from_copper_tank"
            })
        {
            return None;
        }
        payload.data = tanks::retier_group(&payload.data, id)?;
    } else {
        if !DOUBLE_RECIPES.contains(&recipe.recipe) {
            return None;
        }
        let source = blocks::STORAGE
            .iter()
            .find(|storage| storage.id == payload.id)?;
        let target = blocks::STORAGE.iter().find(|storage| storage.id == id)?;
        for cell in &mut payload.data {
            crate::upgrade_slots::retier(source, target, cell)?;
            crate::upgrade_slots::retier_inventory(target, cell)?;
            cell.insert("id".into(), Value::String(id.to_owned()));
        }
    }
    payload.id = id.to_owned();
    if !payload.valid() {
        return None;
    }
    item.insert("id".into(), Value::String(payload.id));
    replace_cells(&mut item, payload.data)?;
    let result = fastnbt::to_bytes(&item).ok()?;
    (result.len() <= moddedmc_api::stacks::MAX_STACK_BYTES).then_some(
        moddedmc_api::crafting::Finished {
            result,
            remainders: Vec::new(),
        },
    )
}

pub(crate) fn has_group(custom: &Compound) -> bool {
    custom.contains_key(GROUP)
}

pub(crate) fn has_payload(bytes: &[u8]) -> bool {
    decode_stack(bytes).is_some_and(|stack| {
        filters::compound(&stack, "components")
            .and_then(|data| filters::compound(data, "minecraft:custom_data"))
            .is_some_and(has_group)
    })
}

pub(crate) fn seal(event: &UseBlock<'_>, clicked: &EntitySnapshot) -> Option<BlockUseResult> {
    if !event.with_item || !is_group(clicked.state, &clicked.nbt) {
        return None;
    }
    if !tanks::is_state(clicked.state)
        && let Some(result) = packing::disabled_wood_tape(event)
    {
        return Some(result);
    }
    let before = event.stack.read()?;
    let worn = packing::tape_remainder(&before, !tanks::is_state(clicked.state))?;
    let apply = || {
        let cells = cells(event.world, event.position, clicked.state, false)?;
        if cells
            .iter()
            .any(|(_, c)| crate::linked_storage::has_marker(&c.nbt))
        {
            return None;
        }
        let payload = Payload::from_cells(&cells)?;
        if payload.encode(&cells.first()?.1).is_none() {
            event.action_bar("This storage contains too much item data to pack.");
            return None;
        }
        let replacements = cells
            .iter()
            .map(|(_, cell)| {
                let mut entity: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
                entity.insert(packing::PACKED.into(), Value::Byte(1));
                fastnbt::to_bytes(&entity).ok()
            })
            .collect::<Option<Vec<_>>>()?;
        let participants = cells
            .iter()
            .zip(&replacements)
            .map(|((position, expected), replacement)| Participant {
                position: *position,
                expected,
                replacement,
            })
            .collect::<Vec<_>>();
        let committed = if event.creative {
            multi_entity_cas::require()
                .ok()?
                .compare(event.world, &participants)
        } else {
            let player = event.player?;
            let slot = if event.main_hand {
                player.player_selected_slot()?
            } else {
                40
            };
            multi_entity_cas::require_player().ok()?.compare_player(
                event.world,
                player,
                &[SlotEdit {
                    slot,
                    expected: &before,
                    replacement: &worn,
                }],
                &participants,
                None,
            )
        };
        if !committed {
            return None;
        }
        for (position, _) in cells {
            tape_visual::refresh(event.world, position);
            tanks::refresh_contents(event.world, position);
            crate::upgrade_visual::refresh(event.world, position);
        }
        Some(())
    };
    Some(if apply().is_some() {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

fn player_break(event: PlayerBreak<'_>) -> BreakDecision {
    let Some(clicked) = event.world.entity_snapshot(event.position) else {
        return BreakDecision::Pass;
    };
    if crate::compression::floor::blocks_break(event.world, event.position, &clicked) {
        return BreakDecision::Denied;
    }
    if tanks::is_state(clicked.state) && crate::linked_storage::is_fluid_endpoint(&clicked.nbt) {
        if crate::linked_storage::is_fluid_column_shell(&clicked.nbt) {
            return if event.allowed
                && event.state == clicked.state
                && event.drop_block
                && creative(&event) == Some(false)
            {
                if crate::linked_storage::is_secondary_tank_segment(&clicked.nbt) {
                    let Ok(host) = block_output::require_player_split() else {
                        return BreakDecision::Denied;
                    };
                    split_linked_secondary(
                        event.world,
                        event.position,
                        &clicked,
                        |cells, archive| host.split(&event, cells, Some(archive)),
                    )
                } else {
                    linked_tank_column_break(event.world, event.position, &clicked)
                }
            } else {
                BreakDecision::Denied
            };
        }
        return crate::linked_storage::remove_tank_member(&event, &clicked);
    }
    if crate::decoration::is_state(event.state) {
        let Some(mut drops) = crate::decoration::break_contents(&clicked) else {
            return BreakDecision::Denied;
        };
        if drops.is_empty() {
            return BreakDecision::Pass;
        }
        if !event.allowed || event.state != clicked.state {
            return BreakDecision::Denied;
        }
        let Some(is_creative) = creative(&event) else {
            return BreakDecision::Denied;
        };
        if event.drop_block && !is_creative {
            let Some(table) = crate::decoration::table_drop() else {
                return BreakDecision::Denied;
            };
            drops.push(table);
        }
        return settle_removal(&event, &[(event.position, clicked)], &drops);
    }
    if double_chests::is_double(event.state) && crate::linked_storage::has_marker(&clicked.nbt) {
        return linked_player_break(&event, &clicked).unwrap_or(BreakDecision::Denied);
    }
    if let Some(storage) = blocks::storage(clicked.state)
        && storage.family == Family::Shulker
        && crate::linked_storage::has_marker(&clicked.nbt)
    {
        return crate::linked_storage::remove_shulker_member(&event, &clicked, storage);
    }
    let packed = packing::is_packed_bytes(&clicked.nbt);
    let automatic = crate::general_config::drop_packed();
    let grouped = is_group(event.state, &clicked.nbt);
    if !grouped {
        return if automatic && !packed {
            automatic_single_break(&event, clicked)
        } else {
            BreakDecision::Pass
        };
    }
    if !packed && !automatic {
        return BreakDecision::Pass;
    }
    if !event.allowed || event.state != clicked.state {
        return BreakDecision::Denied;
    }
    let Some(cells) = cells(event.world, event.position, event.state, packed) else {
        return BreakDecision::Denied;
    };
    let Some(creative) = creative(&event) else {
        return BreakDecision::Denied;
    };
    match group_output(&cells, packed, creative, event.drop_block) {
        Some(Some(drops)) => settle_removal(&event, &cells, &drops),
        Some(None) => BreakDecision::Pass,
        None => BreakDecision::Denied,
    }
}

/// A linked chest has a single bank but two paid physical blocks. Its
/// primary travels together; a secondary loses only the shell that was mined.
fn linked_player_break(event: &PlayerBreak<'_>, clicked: &EntitySnapshot) -> Option<BreakDecision> {
    if !event.allowed || clicked.state != event.state {
        return None;
    }
    let container = double_chests::Container::load(event.world, event.position)?;
    let primary = container.shared_bank()?.is_primary();
    let cells = [(container.position, container.snapshot), container.other?];
    let clicked_index = cells.iter().position(|(p, c)| {
        *p == event.position && c.incarnation == clicked.incarnation && c.nbt == clicked.nbt
    })?;
    let want_drop = event.drop_block && !creative(event)?;
    if primary {
        let drops = if want_drop {
            vec![Payload::from_cells(&cells)?.encode(&cells[0].1)?]
        } else {
            Vec::new()
        };
        return Some(settle_removal(event, &cells, &drops));
    }
    // Either half of a secondary pair can survive independently. Drop
    // an ordinary shell from the clicked side, not another membership.
    let (broken, state, after) = secondary_chest_images(&cells, clicked_index)?;
    let surviving = 1 - clicked_index;
    let mut edits = removal_edits(&cells)?;
    edits[surviving].replacement_state = state;
    edits[surviving].replacement = Some(&after);
    let drop = if want_drop {
        Some(crate::shulkers::ordinary_shell(
            cells[clicked_index].1.state,
            &fastnbt::to_bytes(&broken).ok()?,
        )?)
    } else {
        None
    };
    let slot = event.player.player_selected_slot()?;
    let hand = event
        .player
        .player_inventory_stack(slot)
        .unwrap_or_default();
    let drops: Vec<_> = drop.as_deref().into_iter().collect();
    multi_entity_cas::require_player_cells()
        .ok()?
        .compare(
            event.world,
            event.player,
            &[SlotEdit {
                slot,
                expected: &hand,
                replacement: &hand,
            }],
            &edits,
            &drops,
        )
        .then_some(BreakDecision::Committed)
}

/// Both causes keep the same paid member on the actual remaining half. Player
/// mining supplies its normal decorated shell explicitly; native destruction
/// uses its one actual loot roll (including zero).
fn secondary_chest_images(
    cells: &[(Pos, EntitySnapshot)],
    clicked: usize,
) -> Option<(Compound, u32, Vec<u8>)> {
    let [main, side] = cells else { return None };
    let (broken, survivor) = crate::linked_storage::split_pair(
        &fastnbt::from_bytes(&main.1.nbt).ok()?,
        &fastnbt::from_bytes(&side.1.nbt).ok()?,
        clicked == 0,
    )?;
    let state = double_chests::single_state(cells.get(1usize.checked_sub(clicked)?)?.1.state)?;
    Some((broken, state, fastnbt::to_bytes(&survivor).ok()?))
}

/// A missing decision rejects an invalid group. Some(None) leaves an empty,
/// unsealed chest to the native split path, unlike a tank column.
fn group_output(
    cells: &[(Pos, EntitySnapshot)],
    packed: bool,
    creative: bool,
    drop_block: bool,
) -> Option<Option<Vec<Vec<u8>>>> {
    let payload = Payload::from_cells(cells)?;
    let root = &cells.first()?.1;
    let tank = tanks::is_state(root.state);
    let has_contents = payload.has_contents();
    if !packed && !tank && !has_contents {
        return Some(None);
    }
    let drops = if creative
        && tank
        && !payload
            .data
            .iter()
            .any(|entity| entity.contains_key("tankFluid"))
    {
        // Empty creative tank columns eject upgrades without a portable item.
        tanks::packed_upgrade_drops(&payload.id, &payload.data)?
    } else if creative && !has_contents || !creative && !drop_block {
        Vec::new()
    } else {
        vec![payload.encode(root)?]
    };
    Some(Some(drops))
}

/// Explicit native destruction of packed or automatically packed storage
/// uses the same exact inventory preimages as player mining, without a hand
/// participant. Ordinary unsealed storage still uses native destruction.
fn non_player_break(event: NonPlayerBreak<'_>) -> BreakDecision {
    let Some(clicked) = event.world.entity_snapshot(event.position) else {
        return BreakDecision::Pass;
    };
    if clicked.state != event.state {
        return BreakDecision::Denied;
    }
    if crate::compression::floor::blocks_break(event.world, event.position, &clicked) {
        return BreakDecision::Denied;
    }
    if tanks::is_state(clicked.state) && crate::linked_storage::is_fluid_column_shell(&clicked.nbt)
    {
        if crate::linked_storage::is_secondary_tank_segment(&clicked.nbt) {
            let Ok(host) = block_output::require_non_player_split() else {
                return BreakDecision::Denied;
            };
            return split_linked_secondary(
                event.world,
                event.position,
                &clicked,
                |cells, archive| host.split(&event, cells, Some(archive)),
            );
        }
        return if event.drop_items {
            linked_tank_column_break(event.world, event.position, &clicked)
        } else {
            BreakDecision::Denied
        };
    }
    if crate::decoration::is_state(event.state) {
        let Some(mut drops) = crate::decoration::break_contents(&clicked) else {
            return BreakDecision::Denied;
        };
        if drops.is_empty() {
            return BreakDecision::Pass;
        }
        if event.drop_items {
            let Some(mut native) = event.drops_at(event.position, clicked.state) else {
                return BreakDecision::Denied;
            };
            drops.append(&mut native);
        } else {
            drops.clear();
        }
        let cell = (event.position, clicked);
        return settle_native_removal(&event, &cell.1, std::slice::from_ref(&cell), &drops);
    }
    if double_chests::is_double(event.state) && crate::linked_storage::has_marker(&clicked.nbt) {
        let apply = || {
            let container = double_chests::Container::load(event.world, event.position)?;
            let primary = container.shared_bank()?.is_primary();
            let cells = [(container.position, container.snapshot), container.other?];
            if !primary {
                let hit = cells.iter().position(|(p, c)| {
                    *p == event.position
                        && c.state == event.state
                        && c.incarnation == clicked.incarnation
                        && c.nbt == clicked.nbt
                })?;
                let (_, state, after) = secondary_chest_images(&cells, hit)?;
                let mut edits = removal_edits(&cells)?;
                edits[1 - hit].replacement_state = state;
                edits[1 - hit].replacement = Some(&after);
                return block_output::require_non_player_split()
                    .ok()?
                    .split(&event, &edits, None)
                    .then_some(BreakDecision::Committed);
            }
            // Consult the native loot table just once at the destroyed cell.
            // In particular an explosion that rolls no chest must not mint one.
            let drops = if event.drop_items {
                let rolled = event.drops_at(event.position, clicked.state)?;
                match rolled.as_slice() {
                    [] => Vec::new(),
                    [item]
                        if decode_stack(item).and_then(|stack| {
                            Some(filters::item_id(&stack)? == blocks::storage(clicked.state)?.id)
                        }) == Some(true) =>
                    {
                        vec![Payload::from_cells(&cells)?.encode(&cells[0].1)?]
                    }
                    _ => return None,
                }
            } else {
                Vec::new()
            };
            Some(settle_native_removal(&event, &clicked, &cells, &drops))
        };
        return apply().unwrap_or(BreakDecision::Denied);
    }
    if let Some(storage) = blocks::storage(clicked.state)
        && storage.family == Family::Shulker
        && crate::linked_storage::has_marker(&clicked.nbt)
    {
        return crate::linked_storage::destroy_shulker_member(&event, &clicked, storage);
    }
    let packed = packing::is_packed_bytes(&clicked.nbt);
    if !packed && !crate::general_config::drop_packed() {
        return BreakDecision::Pass;
    }
    if !is_group(event.state, &clicked.nbt) {
        if packed || !single_automatic_kind(event.state) {
            return BreakDecision::Pass;
        }
        return match automatic_single_output(&clicked, false, event.drop_items) {
            Some(Some(drops)) => {
                let cell = (event.position, clicked);
                settle_native_removal(&event, &cell.1, std::slice::from_ref(&cell), &drops)
            }
            Some(None) => BreakDecision::Pass,
            None => BreakDecision::Denied,
        };
    }
    let Some(cells) = cells(event.world, event.position, event.state, packed) else {
        return BreakDecision::Denied;
    };
    match group_output(&cells, packed, false, event.drop_items) {
        Some(Some(drops)) => settle_native_removal(&event, &clicked, &cells, &drops),
        Some(None) => BreakDecision::Pass,
        None => BreakDecision::Denied,
    }
}

/// Break the eligible physical column and authorize exactly one carried group,
/// in the same native output decision as the actual clicked drop.
fn linked_tank_column_break(world: World<'_>, pos: Pos, clicked: &EntitySnapshot) -> BreakDecision {
    let settle = || {
        let plan = crate::linked_storage::fluid_column_pickup(world, pos, clicked)?;
        let drop = Payload::from_cells(&plan.cells)?.encode(&plan.cells.first()?.1)?;
        let edits = removal_edits(&plan.cells)?;
        let hit = plan.cells.iter().position(|(p, _)| *p == pos)?;
        block_output::require()
            .ok()?
            .break_cells(world, &edits, hit, &[&drop], Some(plan.moved.edit()))
            .then_some(())
    };
    if settle().is_some() {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}

/// Both mining causes share the release's lower-linked, upper-ordinary split.
/// The native break callback alone decides the actual clicked block's loot.
fn split_linked_secondary(
    world: World<'_>,
    pos: Pos,
    clicked: &EntitySnapshot,
    settle: impl FnOnce(&[CellEdit<'_>], block_output::ArchiveEdit<'_>) -> bool,
) -> BreakDecision {
    let apply = || {
        let split = crate::linked_storage::split_secondary_column(world, pos, clicked)?;
        let mut edits = removal_edits(&split.cells)?;
        for (i, state, nbt) in &split.survivors {
            edits[*i].replacement_state = *state;
            edits[*i].replacement = Some(nbt);
        }
        if !settle(&edits, split.moved.edit()) {
            return None;
        }
        for (i, _, _) in &split.survivors {
            let pos = split.cells[*i].0;
            tanks::refresh_contents(world, pos);
            crate::upgrade_visual::refresh(world, pos);
            crate::pages::schedule_refresh(world, pos);
        }
        Some(BreakDecision::Committed)
    };
    apply().unwrap_or(BreakDecision::Denied)
}

fn settle_native_removal(
    event: &NonPlayerBreak<'_>,
    clicked: &EntitySnapshot,
    cells: &[(Pos, EntitySnapshot)],
    drops: &[Vec<u8>],
) -> BreakDecision {
    let apply = || {
        let edits = removal_edits(cells)?;
        let drop_cell = cells.iter().position(|(pos, snapshot)| {
            *pos == event.position
                && snapshot.state == clicked.state
                && snapshot.incarnation == clicked.incarnation
                && snapshot.nbt == clicked.nbt
        })?;
        let drops = drops.iter().map(Vec::as_slice).collect::<Vec<_>>();
        block_output::require()
            .ok()?
            .break_cells(event.world, &edits, drop_cell, &drops, None)
            .then_some(())
    };
    if apply().is_some() {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}

fn creative(event: &PlayerBreak<'_>) -> Option<bool> {
    Some(
        moddedmc_api::mobs::require()
            .ok()?
            .game_mode(event.player)?
            == 1,
    )
}

fn automatic_single_break(event: &PlayerBreak<'_>, clicked: EntitySnapshot) -> BreakDecision {
    if !single_automatic_kind(event.state) {
        return BreakDecision::Pass;
    }
    if !event.allowed || event.state != clicked.state {
        return BreakDecision::Denied;
    }
    let Some(creative) = creative(event) else {
        return BreakDecision::Denied;
    };
    match automatic_single_output(&clicked, creative, creative || event.drop_block) {
        Some(Some(drops)) => settle_removal(event, &[(event.position, clicked)], &drops),
        Some(None) => BreakDecision::Pass,
        None => BreakDecision::Denied,
    }
}

fn single_automatic_kind(state: u32) -> bool {
    blocks::storage(state).is_some_and(|storage| storage.family != Family::Shulker)
        || tanks::is_state(state)
}

/// None denies an invalid preimage; Some(None) leaves an ordinary drop to
/// native destruction. A selected packed removal can have zero drops.
fn automatic_single_output(
    clicked: &EntitySnapshot,
    creative: bool,
    drop_items: bool,
) -> Option<Option<Vec<Vec<u8>>>> {
    if let Some(storage) =
        blocks::storage(clicked.state).filter(|storage| storage.family != Family::Shulker)
    {
        let mut inventory = Inventory::read_storage(&clicked.nbt, storage)?;
        // The initial ordinary placed Infinity route never exports a live
        // partition as a portable handler. Normal drops recover its real
        // finite seed(s) and the one physical wrapper, not virtual results.
        if crate::infinity::has(inventory.entity_data()) {
            return Some(None);
        }
        // The ordinary workstation layout has no portable-compression
        // authority. An actual valid placed owner uses the existing physical
        // drop path instead of creating a new unsupported portable bank.
        if crate::compression::has_mode(inventory.entity_data())
            && crate::compression::has_workstation_upgrades(inventory.entity_data())
        {
            inventory.admit_ordinary_workstation_layout(storage, &clicked.nbt);
            return crate::compression::active_inventory(storage, &inventory).then_some(None);
        }
        if inventory.occupied().next().is_none()
            && !crate::stack_upgrades::has_installed(inventory.entity_data())
        {
            return Some(None);
        }
        if !drop_items {
            return Some(Some(Vec::new()));
        }
        let mut data: Compound = fastnbt::from_bytes(&clicked.nbt).ok()?;
        data.remove("controllerPos");
        crate::controller::automatic::forget(&mut data);
        let item =
            crate::shulkers::portable(storage, &fastnbt::to_bytes(&data).ok()?, clicked.state)?;
        Some(Some(vec![item]))
    } else {
        tanks::automatic_single_drops(clicked.state, &clicked.nbt, creative, drop_items)
    }
}

fn settle_removal(
    event: &PlayerBreak<'_>,
    cells: &[(Pos, EntitySnapshot)],
    drops: &[Vec<u8>],
) -> BreakDecision {
    let apply = || {
        let edits = removal_edits(cells)?;
        let slot = event.player.player_selected_slot()?;
        let hand = event
            .player
            .player_inventory_stack(slot)
            .unwrap_or_default();
        let slots = [SlotEdit {
            slot,
            expected: &hand,
            replacement: &hand,
        }];
        if drops.is_empty() {
            multi_entity_cas::require_player_removal()
                .ok()?
                .remove(event.world, event.player, &slots, &edits)
                .then_some(())
        } else {
            let drops = drops.iter().map(Vec::as_slice).collect::<Vec<_>>();
            multi_entity_cas::require_player_output()
                .ok()?
                .compare(event.world, event.player, &slots, &edits, &drops)
                .then_some(())
        }
    };
    if apply().is_some() {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}

fn removal_edits(cells: &[(Pos, EntitySnapshot)]) -> Option<Vec<CellEdit<'_>>> {
    let content = API.get()?.content;
    cells
        .iter()
        .map(|(position, expected)| {
            let description = content.describe_state(expected.state)?;
            let replacement = if property(&description, "waterlogged") == Some("true") {
                "minecraft:water"
            } else {
                "minecraft:air"
            };
            Some(CellEdit {
                position: *position,
                state: expected.state,
                incarnation: expected.incarnation,
                expected: Some(&expected.nbt),
                replacement_state: content.state(replacement)?,
                replacement: None,
            })
        })
        .collect()
}

/// Called before native placement with the exact physical hand and validated
/// block hit. Always consume the gesture for group items, including rejections.
pub(crate) fn place(ctx: &PreUseRay<'_>) -> bool {
    if !has_payload(ctx.stack_nbt) {
        return false;
    }
    if decode_stack(ctx.stack_nbt).is_some_and(|stack| {
        filters::item_id(&stack).is_some_and(tanks::is_id) && tanks::held::mode(&stack) != 0
    }) {
        return false;
    }
    let apply = || {
        if !ctx.may_build {
            return None;
        }
        let stack = decode_stack(ctx.stack_nbt)?;
        let mut payload = Payload::decode(&stack)?;
        // As in ordinary placement, the current item name wins over the
        // stored one. Restore it on the primary cell in the same transaction.
        crate::names::packed(&[&payload.id]).place(&payload.id, &stack, payload.data.first_mut()?);
        let (clicked, face) = ctx.block?;
        let fluids = fluid_world::require().ok()?;
        let origin = if fluids.inspect(ctx.world, clicked)?.replaceable {
            clicked
        } else {
            if face >= 6 {
                return None;
            }
            crate::controller::relative(clicked, usize::from(face))
        };
        let facing = horizontal_facing(ctx.player.view()?.yaw);
        let direction = HORIZONTAL[facing].0;
        let chest = !tanks::is_id(&payload.id);
        let positions = if chest {
            double_chests::packed_positions(origin, facing).to_vec()
        } else {
            (0..payload.data.len())
                .map(|index| Pos {
                    y: origin.y + index as i32,
                    ..origin
                })
                .collect()
        };
        let bank_move = if chest {
            crate::linked_storage::prepare_pair_move(
                ctx.world,
                positions[0],
                positions[1],
                &payload.data,
            )?
        } else {
            crate::linked_storage::prepare_fluid_column_move(
                ctx.world,
                positions[0],
                &payload.data,
            )?
        };
        let height = positions.len();
        let prepared = positions
            .into_iter()
            .zip(payload.data)
            .enumerate()
            .map(|(index, (pos, mut entity))| {
                let target = fluids.inspect(ctx.world, pos)?;
                if !target.replaceable {
                    return None;
                }
                let props = if chest {
                    let half = if index == 0 { "right" } else { "left" };
                    let wet = target.fluid.as_deref() == Some("minecraft:water");
                    let wood = payload
                        .wood
                        .as_ref()
                        .map_or(String::new(), |wood| format!(",wood={wood}"));
                    format!("facing={direction},type={half},waterlogged={wet}{wood}")
                } else {
                    let form = if index == 0 {
                        "bottom"
                    } else if index + 1 == height {
                        "top"
                    } else {
                        "middle"
                    };
                    format!("facing={direction},form={form}")
                };
                let state = API
                    .get()?
                    .content
                    .state(&format!("{}[{props}]", payload.id))?;
                entity.insert("x".into(), Value::Int(pos.x));
                entity.insert("y".into(), Value::Int(pos.y));
                entity.insert("z".into(), Value::Int(pos.z));
                Some((pos, target.state, state, fastnbt::to_bytes(&entity).ok()?))
            })
            .collect::<Option<Vec<_>>>()?;
        let edits = prepared
            .iter()
            .map(|(position, state, replacement_state, data)| CellEdit {
                position: *position,
                state: *state,
                incarnation: 0,
                expected: None,
                replacement_state: *replacement_state,
                replacement: Some(data),
            })
            .collect::<Vec<_>>();
        let slot = if ctx.main_hand {
            ctx.player.player_selected_slot()?
        } else {
            40
        };
        // The original chest placement checks the primary shape only; tank
        // columns check every segment. Both require all destinations in bounds.
        let collision_mask = if chest {
            1
        } else {
            u8::try_from((1u16 << edits.len()) - 1).ok()?
        };
        // Packed contents have a single owner, including in creative mode.
        multi_entity_cas::require_admitted_placement()
            .ok()?
            .place(
                ctx.world,
                ctx.player,
                &[SlotEdit {
                    slot,
                    expected: ctx.stack_nbt,
                    replacement: &[],
                }],
                &edits,
                bank_move
                    .as_ref()
                    .map(crate::linked_storage::PairMove::edit),
                collision_mask,
            )
            .then_some(())?;
        // Packed placement bypasses the normal block-item placement callback.
        // Apply the offhand tool to the restored chest pair once.
        if chest {
            crate::storage_tool::apply_on_placement(ctx.world, ctx.player, origin, ctx.main_hand);
        } else if !ctx.sneaking {
            // Join adjacent compatible tanks after the group owns its contents.
            tanks::join_placed_group(ctx.world, origin, face == 1);
        }
        Some(())
    };
    let _ = apply();
    true
}
