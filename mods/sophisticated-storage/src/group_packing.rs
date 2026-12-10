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
        self.wood.is_none() && tanks::validate_group_data(&self.id, &self.data)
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
        let item = crate::names::decorate_item(&item, &root.nbt).unwrap_or(item);
        let mut item: Compound = fastnbt::from_bytes(&packing::wrap_item(&item)?).ok()?;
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

pub(crate) fn has_payload(bytes: &[u8]) -> bool {
    decode_stack(bytes).is_some_and(|stack| {
        filters::compound(&stack, "components")
            .and_then(|data| filters::compound(data, "minecraft:custom_data"))
            .is_some_and(|data| data.contains_key(GROUP))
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
    let Some(payload) = Payload::from_cells(&cells) else {
        return BreakDecision::Denied;
    };
    let tank = tanks::is_state(event.state);
    let has_contents = payload.has_contents();
    // Unlike tank columns, an empty, unpacked double chest still splits normally.
    if !packed && !tank && !has_contents {
        return BreakDecision::Pass;
    }
    let Some(creative) = creative(&event) else {
        return BreakDecision::Denied;
    };
    let drops = if creative
        && tank
        && !payload
            .data
            .iter()
            .any(|entity| entity.contains_key("tankFluid"))
    {
        // The original removes an empty creative tank column and ejects its
        // installed upgrades instead of creating a portable column item.
        let Some(drops) = tanks::packed_upgrade_drops(&payload.id, &payload.data) else {
            return BreakDecision::Denied;
        };
        drops
    } else if creative && !has_contents || !creative && !event.drop_block {
        Vec::new()
    } else {
        let Some(item) = payload.encode(&cells[0].1) else {
            return BreakDecision::Denied;
        };
        vec![item]
    };
    settle_removal(&event, &cells, &drops)
}

/// Explicit native destruction of packed or automatically packed storage
/// uses the same exact inventory preimages as player mining, without a hand
/// participant. Ordinary unsealed storage still uses native destruction.
fn non_player_break(event: NonPlayerBreak<'_>) -> BreakDecision {
    let Some(clicked) = event.world.entity_snapshot(event.position) else {
        return BreakDecision::Pass;
    };
    let packed = packing::is_packed_bytes(&clicked.nbt);
    let automatic = crate::general_config::drop_packed();
    if !is_group(event.state, &clicked.nbt) {
        if packed || !automatic || !single_automatic_kind(event.state) {
            return BreakDecision::Pass;
        }
        if clicked.state != event.state {
            return BreakDecision::Denied;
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
    if !packed && !automatic {
        return BreakDecision::Pass;
    }
    if clicked.state != event.state {
        return BreakDecision::Denied;
    }
    let Some(cells) = cells(event.world, event.position, event.state, packed) else {
        return BreakDecision::Denied;
    };
    let Some(payload) = Payload::from_cells(&cells) else {
        return BreakDecision::Denied;
    };
    if !packed && !tanks::is_state(event.state) && !payload.has_contents() {
        return BreakDecision::Pass;
    }
    let drops = if event.drop_items {
        let Some(item) = payload.encode(&cells[0].1) else {
            return BreakDecision::Denied;
        };
        vec![item]
    } else {
        Vec::new()
    };
    settle_native_removal(&event, &clicked, &cells, &drops)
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
        let inventory = Inventory::read_storage(&clicked.nbt, storage)?;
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
        crate::names::restore_item_name(&stack, payload.data.first_mut()?);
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
                None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crafted_tank_column_uses_target_tier_slots_and_fluid_partitions() {
        let source = "sophisticatedstorage:copper_tank";
        let target = "sophisticatedstorage:iron_tank";
        let cell = |joints, amount| {
            Compound::from([
                ("id".into(), Value::String(source.into())),
                ("tankJoints".into(), Value::Byte(joints)),
                ("tankUpgradeSlots".into(), Value::Byte(1)),
                (
                    "tankFluid".into(),
                    Value::Compound(Compound::from([
                        ("id".into(), Value::String("minecraft:water".into())),
                        ("amount".into(), Value::Int(amount)),
                    ])),
                ),
            ])
        };
        let mut lower = cell(2, 12_000);
        let upgrade = Value::List(vec![Value::Compound(Compound::from([
            (
                "id".into(),
                Value::String("sophisticatedstorage:xp_pump_upgrade".into()),
            ),
            ("count".into(), Value::Int(1)),
            ("Slot".into(), Value::Byte(0)),
        ]))]);
        lower.insert("UpgradeItems".into(), upgrade.clone());
        lower.insert("probe".into(), Value::Int(7));
        let mut item = Compound::from([
            ("id".into(), Value::String(source.into())),
            ("count".into(), Value::Int(1)),
        ]);
        links::tool_data(&mut item).unwrap().insert(
            GROUP.into(),
            Value::Compound(Compound::from([(
                "cells".into(),
                Value::List(vec![
                    Value::Compound(lower),
                    Value::Compound(cell(1, 1_250)),
                ]),
            )])),
        );
        let source_bytes = fastnbt::to_bytes(&item).unwrap();
        let target_bytes = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String(target.into())),
            ("count".into(), Value::Int(1)),
        ]))
        .unwrap();
        let result = finish_upgrade(&moddedmc_api::crafting::Finish {
            recipe: "sophisticatedstorage:iron_tank_from_copper_tank",
            grid: vec![&source_bytes],
            result: &target_bytes,
        })
        .unwrap();
        let result = decode_stack(&result.result).unwrap();
        let cells = tank_cells(&result).unwrap();
        assert_eq!(cells.len(), 2);
        for cell in &cells {
            assert_eq!(filters::item_id(cell), Some(target));
            assert_eq!(cell.get("tankUpgradeSlots"), Some(&Value::Byte(2)));
        }
        assert_eq!(cells[0].get("UpgradeItems"), Some(&upgrade));
        assert_eq!(cells[0].get("probe"), Some(&Value::Int(7)));
        assert_eq!(
            filters::compound(&cells[0], "tankFluid")
                .unwrap()
                .get("amount"),
            Some(&Value::Int(13_250))
        );
        assert!(!cells[1].contains_key("tankFluid"));
    }
}
