use fastnbt::{IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::ShapeBox,
    content::{Block, BlockMaterial, Content, Placement, State, World},
    interaction::{Interaction, InteractionExtension, UseItem, UseOnBlock, UseResult},
    items::{self, Item},
    multi_entity_cas::{self, Participant},
};

use crate::{
    API,
    blocks::{self, FACES, storage},
    controller,
    double_chests::Container,
    inventory::Compound,
    storage_tool::{self, ID as TOOL},
};

const ID: &str = "sophisticatedstorage:storage_link";
const MODEL: &str = "sophisticatedstorage:block/storage_link";
const ROOT: &str = "controllerPos";
const MEMBERS: &str = "linkedBlocks";
const CUSTOM_DATA: &str = "minecraft:custom_data";

pub(crate) fn require(interaction: Interaction) -> Result<(), InterfaceUnavailable> {
    interaction.require_extension(InteractionExtension::PreBlockUse)?;
    interaction.require_extension(InteractionExtension::ImmediateItemUse)
}

pub(crate) fn register(
    content: Content,
    interaction: Interaction,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    const SHAPES: [[ShapeBox; 1]; 6] = [
        [ShapeBox {
            min: [1, 14, 1],
            max: [15, 16, 15],
        }],
        [ShapeBox {
            min: [1, 0, 1],
            max: [15, 2, 15],
        }],
        [ShapeBox {
            min: [1, 1, 14],
            max: [15, 15, 16],
        }],
        [ShapeBox {
            min: [1, 1, 0],
            max: [15, 15, 2],
        }],
        [ShapeBox {
            min: [14, 1, 1],
            max: [16, 15, 15],
        }],
        [ShapeBox {
            min: [0, 1, 1],
            max: [2, 15, 15],
        }],
    ];
    let properties = FACES.map(|(face, _, _)| format!("facing={face},opaque=true"));
    let states = [1, 0, 2, 3, 4, 5].map(|i| {
        let (_, x, y) = FACES[i];
        State {
            properties: &properties[i],
            physical: "minecraft:stone",
            model: MODEL,
            rotating_model: "",
            x,
            y,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &SHAPES[i],
        }
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Storage Link",
            entity: ID,
            item_model: MODEL,
            states: &states,
        },
        Some(blocks::place),
    )?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:stone",
            hardness: Some(2.5),
            map_color: None,
        },
    )?;
    let defaults = fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: TOOL,
                display_name: "Storage Tool",
                carrier: "minecraft:paper",
                model: "minecraft:item/tripwire_hook",
            },
            &defaults,
        )?;
    interaction.on_pre_use_on_block(registry, |event| {
        if event.stack.read().is_some_and(|bytes| {
            crate::group_packing::has_payload(&bytes)
                && (!crate::tanks::is_id(event.item)
                    || crate::inventory::decode_stack(&bytes)
                        .is_none_or(|stack| crate::tanks::held::mode(&stack) == 0))
        }) {
            return UseResult::Fail;
        }
        crate::tanks::held::placement_guard(event).unwrap_or_else(|| tool_on_block(event))
    })?;
    interaction.on_use_item(registry, clear_tool)
}

fn link_facing(state: u32) -> Option<usize> {
    let description = API.get()?.content.describe_state(state)?;
    let face = description
        .strip_prefix(ID)?
        .strip_prefix("[facing=")?
        .split_once(',')?
        .0;
    FACES
        .iter()
        .position(|(direction, _, _)| *direction == face)
}

pub(crate) fn placement(p: Placement<'_>) -> Option<u32> {
    link_facing(p.state)?;
    let i = usize::from(p.face ^ 1);
    FACES.get(i)?;
    let neighbor = controller::relative(p.position, i ^ 1);
    let adjacent = state(p.world, neighbor).and_then(link_facing);
    let facing = if adjacent == Some(i) { i ^ 1 } else { i };
    API.get()?.content.state(&format!(
        "{ID}[facing={},opaque=true]",
        FACES.get(facing)?.0
    ))
}

pub(crate) fn controller_of(saved: &[u8]) -> Option<Pos> {
    controller_in(&fastnbt::from_bytes(saved).ok()?)
}

pub(crate) fn controller_in(data: &Compound) -> Option<Pos> {
    read_pos(data.get(ROOT)?)
}

pub(crate) fn seeds(world: World<'_>, origin: Pos, saved: &[u8]) -> Vec<(Pos, bool)> {
    let Some(saved) = fastnbt::from_bytes::<Compound>(saved).ok() else {
        return Vec::new();
    };
    linked_positions(&saved)
        .filter(|pos| controller::in_range(origin, *pos))
        .filter_map(|pos| {
            let snapshot = world.entity_snapshot(pos)?;
            if controller_of(&snapshot.nbt) != Some(origin) {
                return None;
            }
            if let Some(face) = link_facing(snapshot.state) {
                Some((controller::relative(pos, face ^ 1), true))
            } else {
                (storage(snapshot.state).is_some() || crate::tanks::is_state(snapshot.state))
                    .then_some((pos, false))
            }
        })
        .collect()
}

fn state(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut output = [0];
    world.read(&[pos], &mut output).then_some(output[0])
}

fn linked_positions(data: &Compound) -> impl Iterator<Item = Pos> + '_ {
    data.get(MEMBERS)
        .into_iter()
        .filter_map(|value| match value {
            Value::IntArray(values) => Some(values),
            _ => None,
        })
        .flat_map(|values| values.as_chunks::<3>().0)
        .map(|&[x, y, z]| Pos { x, y, z })
}

fn read_pos(value: &Value) -> Option<Pos> {
    let Value::IntArray(values) = value else {
        return None;
    };
    let [x, y, z] = **values else { return None };
    Some(Pos { x, y, z })
}

fn write_pos(pos: Pos) -> Value {
    Value::IntArray(IntArray::new(vec![pos.x, pos.y, pos.z]))
}

pub(crate) fn tool_data(stack: &mut Compound) -> Option<&mut Compound> {
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    match components
        .entry(CUSTOM_DATA.into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    {
        Value::Compound(data) => Some(data),
        _ => None,
    }
}

fn clear_tool(event: &mut UseItem<'_>) -> UseResult {
    if event.item != TOOL || !event.sneaking() {
        return UseResult::Pass;
    }
    let mut clear = || {
        let mut stack: Compound = fastnbt::from_bytes(&event.stack.read()?).ok()?;
        tool_data(&mut stack)?.remove(ROOT)?;
        Some(event.stack.write(&fastnbt::to_bytes(&stack).ok()?))
    };
    if clear() == Some(true) {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}

fn tool_on_block(event: &mut UseOnBlock<'_>) -> UseResult {
    if event.item != TOOL {
        return UseResult::Pass;
    }
    let mut bind = || {
        let snapshot = event.world.entity_snapshot(event.position)?;
        if let Some(storage) = crate::blocks::storage(snapshot.state)
            && fastnbt::from_bytes::<Compound>(&snapshot.nbt).is_ok_and(|d| {
                crate::compression::floor::access(storage, &d)
                    != crate::compression::floor::Access::Ordinary
            })
        {
            return Some(false);
        }
        let mut stack: Compound = fastnbt::from_bytes(&event.stack.read()?).ok()?;
        let data = tool_data(&mut stack)?;
        let mode = storage_tool::mode(data);
        if mode != storage_tool::Mode::Link {
            if !event.player.is_some_and(|actor| {
                actor.may_build()
                    && actor
                        .as_player()
                        .is_some_and(|player| crate::within_storage_reach(&player, event.position))
            }) {
                return Some(false);
            }
            return crate::locking::apply(event.world, event.position, &snapshot, mode);
        }
        if controller::is_controller(snapshot.state) {
            data.insert(ROOT.into(), write_pos(event.position));
            return Some(event.stack.write(&fastnbt::to_bytes(&stack).ok()?));
        }
        let (position, snapshot) = if link_facing(snapshot.state).is_some()
            || crate::storage_io::is_port(snapshot.state)
            || crate::tanks::is_state(snapshot.state)
                && !crate::packing::is_packed_bytes(&snapshot.nbt)
        {
            (event.position, snapshot)
        } else {
            let container = Container::load(event.world, event.position)?;
            (container.position, container.snapshot)
        };
        let next = data.get(ROOT).and_then(read_pos);
        change_link(event.world, position, snapshot, next)
    };
    match bind() {
        Some(true) => UseResult::Success,
        Some(false) => UseResult::Fail,
        None => UseResult::Pass,
    }
}

pub(crate) fn link_placed(world: World<'_>, pos: Pos, data: &Compound) -> Option<bool> {
    let snapshot = world.entity_snapshot(pos)?;
    let next = data.get(ROOT).and_then(read_pos);
    if crate::tanks::is_state(snapshot.state) && !crate::packing::is_packed_bytes(&snapshot.nbt) {
        return change_link(world, pos, snapshot, next);
    }
    let container = Container::from_snapshot(world, pos, snapshot)?;
    change_link(world, container.position, container.snapshot, next)
}

fn change_link(
    world: World<'_>,
    position: Pos,
    snapshot: moddedmc_api::content::EntitySnapshot,
    next: Option<Pos>,
) -> Option<bool> {
    let previous = controller_of(&snapshot.nbt);
    if previous.is_none() && next.is_none() {
        return Some(true);
    }
    if next.is_some_and(|pos| !controller::in_range(position, pos)) {
        return Some(false);
    }
    let mut changes = Vec::new();
    let old = previous.filter(|&pos| Some(pos) != next);
    for (pos, add) in [(old, false), (next, true)] {
        let Some(pos) = pos else { continue };
        let Some(controller) = world
            .entity_snapshot(pos)
            .filter(|cell| controller::is_controller(cell.state))
        else {
            if add {
                return Some(false);
            }
            continue;
        };
        let mut data: Compound = fastnbt::from_bytes(&controller.nbt).ok()?;
        if add && previous == next && linked_positions(&data).any(|linked| linked == position) {
            return Some(true);
        }
        let mut links = linked_positions(&data)
            .filter(|linked| *linked != position)
            .collect::<Vec<_>>();
        if add {
            links.push(position);
        }
        let links = links.into_iter().flat_map(|p| [p.x, p.y, p.z]).collect();
        data.insert(MEMBERS.into(), Value::IntArray(IntArray::new(links)));
        changes.push((pos, controller, fastnbt::to_bytes(&data).ok()?));
    }
    let mut saved: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    if let Some(next) = next {
        saved.insert(ROOT.into(), write_pos(next));
    } else {
        saved.remove(ROOT);
    }
    changes.push((position, snapshot, fastnbt::to_bytes(&saved).ok()?));
    let participants = changes
        .iter()
        .map(|(position, expected, replacement)| Participant {
            position: *position,
            expected,
            replacement,
        })
        .collect::<Vec<_>>();
    Some(
        multi_entity_cas::require()
            .ok()?
            .compare(world, &participants),
    )
}
