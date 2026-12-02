//! Create 6.0.10 lectern-mounted Linked Controller states.
use crate::{DIRECTIONS, StateIds};
use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, Content, ShapeBox, State},
};

pub(crate) const ID: &str = "create:lectern_controller";

fn sound(world: moddedmc_api::content::World<'_>, pos: moddedmc_api::Pos, id: &str) {
    if let Some(effects) = crate::EFFECTS.get() {
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5),
            id,
            moddedmc_api::effects::SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
}

fn properties() -> Vec<String> {
    DIRECTIONS[2..]
        .iter()
        .flat_map(|facing| {
            [true, false].into_iter().flat_map(move |book| {
                [false, true].into_iter().map(move |powered| {
                    format!("facing={facing},has_book={book},powered={powered}")
                })
            })
        })
        .collect()
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let props = properties();
    let physical: Vec<_> = props
        .iter()
        .map(|p| format!("minecraft:lectern[{p}]"))
        .collect();
    let shape = [
        ShapeBox {
            min: [0, 0, 0],
            max: [16, 2, 16],
        },
        ShapeBox {
            min: [4, 2, 4],
            max: [12, 14, 12],
        },
        ShapeBox {
            min: [0, 14, 0],
            max: [16, 16, 16],
        },
    ];
    let states: Vec<_> = props
        .iter()
        .zip(&physical)
        .enumerate()
        .map(|(i, (properties, physical))| State {
            properties,
            physical,
            model: "minecraft:block/lectern",
            rotating_model: "",
            x: 0,
            y: [0, 180, 270, 90][i / 4],
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &shape,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Lectern Controller",
            entity: ID,
            item_model: "",
            states: &states,
        },
        None,
    )?;
    for properties in &props {
        content.set_comparator_output(registry, &format!("{ID}[{properties}]"), 15)?;
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for properties in properties() {
        states.add(content, ID, &properties, None);
    }
}

pub(crate) fn convert(
    context: &mut moddedmc_api::interaction::UseOnBlock<'_>,
) -> Option<moddedmc_api::interaction::UseResult> {
    use moddedmc_api::{
        content::{self, BlockUpdate},
        interaction::UseResult,
    };
    if context.item != crate::linked_controller::ID
        || !context.player.is_some_and(|p| p.may_build())
    {
        return None;
    }
    let content = *crate::CONTENT.get()?;
    let world = context.world;
    let pos = context.position;
    let current = crate::belt_tunnel::read(world, pos);
    if context.sneaking {
        return crate::states()
            .and_then(|states| states.by_id.get(&current))
            .filter(|entry| entry.block == ID)
            .map(|_| {
                if swap(world, pos, &mut context.stack) {
                    UseResult::Success
                } else {
                    UseResult::Fail
                }
            });
    }
    let description = content.describe_state(current)?;
    let (block, properties) = description.split_once('[')?;
    if block != "minecraft:lectern" && block != "lectern" {
        return None;
    }
    let properties = properties.strip_suffix(']')?;
    if !properties.split(',').any(|p| p == "has_book=false") {
        return None;
    }
    let next = content.state(&format!(
        "{ID}[{}]",
        properties.replace("has_book=false", "has_book=true")
    ))?;
    let Some(stack) = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<fastnbt::Value>(&bytes).ok())
    else {
        return Some(UseResult::Fail);
    };
    let data = std::collections::HashMap::from([(
        "Controller".to_owned(),
        crate::belt_inventory::with_count(&stack, 1),
    )]);
    let Ok(bytes) = fastnbt::to_bytes(&data) else {
        return Some(UseResult::Fail);
    };
    if world.write(&[BlockUpdate {
        position: pos,
        state: next,
        flags: content::UPDATE_ALL,
    }]) != 1
    {
        return Some(UseResult::Fail);
    }
    if !world.set_entity(pos, &bytes) {
        world.write(&[BlockUpdate {
            position: pos,
            state: current,
            flags: content::UPDATE_ALL,
        }]);
        return Some(UseResult::Fail);
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    sound(world, pos, "minecraft:item.book.put");
    Some(UseResult::Success)
}

pub(crate) fn pre_use(
    context: &mut moddedmc_api::interaction::UseOnBlock<'_>,
) -> moddedmc_api::interaction::UseResult {
    convert(context).unwrap_or(moddedmc_api::interaction::UseResult::Pass)
}

pub(crate) fn controller(
    world: moddedmc_api::content::World<'_>,
    pos: moddedmc_api::Pos,
) -> Option<fastnbt::Value> {
    let tag: std::collections::HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(&world.entity(pos)?).ok()?;
    tag.get("Controller").cloned().filter(|stack| {
        crate::processing_recipes::item_id(stack) == Some(crate::linked_controller::ID)
    })
}

fn swap(
    world: moddedmc_api::content::World<'_>,
    pos: moddedmc_api::Pos,
    stack: &mut moddedmc_api::interaction::Stack<'_>,
) -> bool {
    let Some(held) = stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<fastnbt::Value>(&bytes).ok())
    else {
        return false;
    };
    if crate::processing_recipes::item_id(&held) != Some(crate::linked_controller::ID)
        || crate::belt_inventory::count(&held) != 1
    {
        return false;
    }
    let Some(old) = controller(world, pos) else {
        return false;
    };
    let Ok(old_bytes) = fastnbt::to_bytes(&old) else {
        return false;
    };
    let Some(before) = world.entity_snapshot(pos) else {
        return false;
    };
    let Ok(mut fields) =
        fastnbt::from_bytes::<std::collections::HashMap<String, fastnbt::Value>>(&before.nbt)
    else {
        return false;
    };
    if fields.get("Controller") != Some(&old) {
        return false;
    }
    fields.insert("Controller".to_owned(), held);
    let Ok(new_data) = fastnbt::to_bytes(&fields) else {
        return false;
    };
    if !world.compare_entity(pos, &before, &new_data) {
        return false;
    }
    if !stack.write(&old_bytes) {
        if let Some(after) = world.entity_snapshot(pos) {
            world.compare_entity(pos, &after, &before.nbt);
        }
        return false;
    }
    crate::linked_controller::remove_lectern(world, pos);
    sound(world, pos, "minecraft:item.book.put");
    true
}

pub(crate) fn use_block(
    context: &mut moddedmc_api::interaction::UseBlock<'_>,
) -> Option<moddedmc_api::interaction::BlockUseResult> {
    use moddedmc_api::{
        content::{self, BlockUpdate},
        interaction::BlockUseResult,
    };
    let content = *crate::CONTENT.get()?;
    let properties = properties()
        .into_iter()
        .find(|p| content.state(&format!("{ID}[{p}]")) == Some(context.state))?;
    if !context.main_hand {
        return Some(BlockUseResult::Success);
    }
    let Some(player) = context.player else {
        return Some(BlockUseResult::Fail);
    };
    if context.sneaking {
        if !player.may_build() {
            return Some(BlockUseResult::Fail);
        }
        if let Some(held) = context
            .stack
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<fastnbt::Value>(&bytes).ok())
            && crate::processing_recipes::item_id(&held) == Some(crate::linked_controller::ID)
        {
            return Some(
                if swap(context.world, context.position, &mut context.stack) {
                    BlockUseResult::Success
                } else {
                    BlockUseResult::Fail
                },
            );
        }
        let next = content.state(&format!(
            "minecraft:lectern[{}]",
            properties.replace("has_book=true", "has_book=false")
        ))?;
        if context.world.write(&[BlockUpdate {
            position: context.position,
            state: next,
            flags: content::UPDATE_ALL,
        }]) != 1
        {
            return Some(BlockUseResult::Fail);
        }
        sound(
            context.world,
            context.position,
            "minecraft:entity.item_frame.remove_item",
        );
        return Some(BlockUseResult::Success);
    }
    if in_range(player, context.position) && controller(context.world, context.position).is_some() {
        crate::linked_controller::activate_lectern(context.world, player.id(), context.position);
    }
    Some(BlockUseResult::Success)
}

pub(crate) fn in_range(player: moddedmc_api::entities::Entity<'_>, pos: moddedmc_api::Pos) -> bool {
    let Some(view) = player.view() else {
        return false;
    };
    let [x, y, z] = view.position;
    let dx = x - (f64::from(pos.x) + 0.5);
    let dy = y + player.eye_height().unwrap_or(1.62) - (f64::from(pos.y) + 0.5);
    let dz = z - (f64::from(pos.z) + 0.5);
    let range = 0.4
        * player
            .attribute_value("minecraft:block_interaction_range")
            .unwrap_or(4.5);
    dx * dx + dy * dy + dz * dz < range * range
}

pub(crate) fn replaced(
    world: moddedmc_api::content::World<'_>,
    event: &moddedmc_api::content::ContentEvent,
) {
    use moddedmc_api::content;
    let Some(states) = crate::states() else {
        return;
    };
    let is_lectern = |id| states.by_id.get(&id).is_some_and(|entry| entry.block == ID);
    if matches!(
        event.reason,
        content::UNLOADED | content::MOVED_STATE_CHANGED
    ) || !is_lectern(event.previous)
        || is_lectern(event.state)
    {
        return;
    }
    crate::linked_controller::remove_lectern(world, event.position);
    if let Some(stack) = controller(world, event.position)
        && let (Some(stacks), Ok(bytes)) = (crate::STACKS.get(), fastnbt::to_bytes(&stack))
    {
        let p = event.position;
        let direction = states
            .by_id
            .get(&event.previous)
            .and_then(|entry| {
                DIRECTIONS
                    .iter()
                    .position(|direction| entry.selector.contains(&format!("facing={direction},")))
            })
            .unwrap_or(2);
        let (dx, dz) = match direction {
            2 => (0.0, -0.25),
            3 => (0.0, 0.25),
            4 => (-0.25, 0.0),
            5 => (0.25, 0.0),
            _ => (0.0, 0.0),
        };
        stacks.spawn(
            world,
            [
                f64::from(p.x) + 0.5 + dx,
                f64::from(p.y) + 1.0,
                f64::from(p.z) + 0.5 + dz,
            ],
            [0.0, 0.125, 0.0],
            &bytes,
        );
    }
}
