//! Windmill sails and frames.
use std::{
    collections::{HashSet, VecDeque},
    hash::{BuildHasher, RandomState},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ShapeBox, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock},
};

use crate::{
    DIRECTIONS, EFFECTS, StateIds,
    contraption::PaletteEntry,
    kinetics::{FACES, face_axis},
    offset,
    piston::axial_box,
    processing_recipes::item_id,
};

const FRAME: &str = "create:sail_frame";
const SAILS: [(&str, &str); 17] = [
    ("create:sail_frame", "Windmill Sail Frame"),
    ("create:white_sail", "Windmill Sail"),
    ("create:orange_sail", "Orange Sail"),
    ("create:magenta_sail", "Magenta Sail"),
    ("create:light_blue_sail", "Light Blue Sail"),
    ("create:yellow_sail", "Yellow Sail"),
    ("create:lime_sail", "Lime Sail"),
    ("create:pink_sail", "Pink Sail"),
    ("create:gray_sail", "Gray Sail"),
    ("create:light_gray_sail", "Light Gray Sail"),
    ("create:cyan_sail", "Cyan Sail"),
    ("create:purple_sail", "Purple Sail"),
    ("create:blue_sail", "Blue Sail"),
    ("create:brown_sail", "Brown Sail"),
    ("create:green_sail", "Green Sail"),
    ("create:red_sail", "Red Sail"),
    ("create:black_sail", "Black Sail"),
];
const MAX_DYE_SEARCH: usize = 101;

pub(crate) fn is_sail(block: &str) -> bool {
    SAILS.iter().any(|(id, _)| *id == block)
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let properties = DIRECTIONS.map(|facing| format!("facing={facing}"));
    for (id, display_name) in SAILS {
        let path = &id["create:".len()..];
        let model = format!("create:block/{path}");
        let item_model = format!("create:item/{path}");
        let shapes = std::array::from_fn::<_, 6, _>(|face| collision(face as u8, id == FRAME));
        let states = std::array::from_fn::<_, 6, _>(|face| {
            let [x, y] = [[180, 0], [0, 0], [90, 0], [90, 180], [90, 270], [90, 90]][face];
            State {
                properties: &properties[face],
                physical: "minecraft:oak_planks",
                model: &model,
                rotating_model: "",
                x,
                y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &shapes[face],
            }
        });
        content.add_block(
            registry,
            &Block {
                id,
                display_name,
                entity: id,
                item_model: &item_model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
    }
    Ok(())
}

fn collision(face: u8, frame: bool) -> Vec<ShapeBox> {
    let slab = axial_box(face, 5, if frame { 9 } else { 10 }, 0, 16);
    if !frame {
        return vec![slab];
    }
    let u = (usize::from(face_axis(face)) + 1) % 3;
    let v = (u + 1) % 3;
    let mut sides = [slab; 4];
    sides[0].max[u] = 2;
    sides[1].min[u] = 14;
    sides[2].min[u] = 2;
    sides[2].max[u] = 14;
    sides[2].max[v] = 2;
    sides[3].min[u] = 2;
    sides[3].max[u] = 14;
    sides[3].min[v] = 14;
    sides.to_vec()
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for (block, _) in SAILS {
        for facing in DIRECTIONS {
            states.add(content, block, &format!("facing={facing}"), None);
        }
    }
}

pub(crate) fn plane(entry: &PaletteEntry) -> Option<u8> {
    is_sail(&entry.name).then_some(())?;
    let name = entry.properties.get("facing")?;
    DIRECTIONS
        .iter()
        .position(|facing| facing == name)
        .map(|face| face_axis(face as u8))
}

pub(crate) fn prefer_neighbor(states: &StateIds, support: u32, face: u8) -> Option<u8> {
    let neighbor = states.by_id.get(&support)?;
    is_sail(neighbor.block).then_some(())?;
    let (_, facing) = neighbor.selector.strip_suffix(']')?.rsplit_once('=')?;
    let facing = DIRECTIONS.iter().position(|name| *name == facing)? as u8;
    (face_axis(facing) != face_axis(face)).then_some(facing)
}

fn state_at(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut state = [content::UNLOADED_STATE];
    world.read(&[pos], &mut state).then_some(state[0])
}

fn edge_order(context: &UseBlock<'_>, axis: u8) -> Vec<(u8, [i32; 3])> {
    let pos = context.position;
    let center = [pos.x, pos.y, pos.z].map(|v| v as f32 + 0.5);
    let inward = std::array::from_fn::<_, 3, _>(|i| center[i] - context.hit[i]);
    let mut sides: Vec<_> = FACES
        .into_iter()
        .enumerate()
        .filter(|(face, _)| face_axis(*face as u8) != axis)
        .map(|(face, step)| (face as u8, step))
        .collect();
    let distance = |step: [i32; 3]| -> f32 { (0..3).map(|i| inward[i] * step[i] as f32).sum() };
    sides.sort_by(|(_, a), (_, b)| distance(*a).total_cmp(&distance(*b)));
    sides
}

fn apply_dye(context: &UseBlock<'_>, states: &StateIds, entry: &PaletteEntry, dye: &str, axis: u8) {
    let Some(facing) = entry.properties.get("facing") else {
        return;
    };
    let Some(target) = states.lookup(&format!("{dye}[facing={facing}]")) else {
        return;
    };
    let replace = |position| {
        context.world.write(&[BlockUpdate {
            position,
            state: target,
            flags: content::UPDATE_ALL,
        }]);
    };
    if entry.name != dye {
        replace(context.position);
        return;
    }
    let candidate = |position: Pos| {
        let state = state_at(context.world, position)?;
        let known = states.by_id.get(&state)?;
        let same_facing = known
            .selector
            .strip_suffix(']')
            .and_then(|selector| selector.rsplit_once('='))
            .is_some_and(|(_, value)| value == facing);
        (is_sail(known.block) && same_facing).then_some(known.block)
    };
    for (_, step) in edge_order(context, axis) {
        let position = offset(context.position, step);
        if candidate(position).is_some_and(|id| id != FRAME && id != dye) {
            replace(position);
            return;
        }
    }
    let mut pending = VecDeque::from([context.position]);
    let mut visited = HashSet::from([context.position]);
    for _ in 0..MAX_DYE_SEARCH {
        let Some(position) = pending.pop_front() else {
            break;
        };
        for (face, step) in FACES.into_iter().enumerate() {
            if face_axis(face as u8) == axis {
                continue;
            }
            let neighbor = offset(position, step);
            if !visited.insert(neighbor) {
                continue;
            }
            let Some(id) = candidate(neighbor) else {
                continue;
            };
            if id == FRAME && dye != FRAME {
                continue;
            }
            if id != dye {
                replace(neighbor);
            }
            pending.push_back(neighbor);
        }
    }
}

fn play_sound(context: &UseBlock<'_>, sound: &str, pitch: f32) {
    if let Some(effects) = EFFECTS.get() {
        let pos = context.position;
        effects.play_sound(
            context.world,
            [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5),
            sound,
            SOUND_BLOCKS,
            1.0,
            pitch,
        );
    }
}

pub(crate) fn use_item_on(
    context: &mut UseBlock<'_>,
    states: &StateIds,
    selector: &str,
) -> BlockUseResult {
    let Some(bytes) = context.stack.read() else {
        return BlockUseResult::TryEmptyHand;
    };
    let Ok(stack) = fastnbt::from_bytes::<fastnbt::Value>(&bytes) else {
        return BlockUseResult::TryEmptyHand;
    };
    let entry = PaletteEntry::parse(selector);
    let Some(axis) = plane(&entry) else {
        return BlockUseResult::Pass;
    };
    match item_id(&stack) {
        Some(id)
            if is_sail(id)
                && !context.sneaking
                && context.player.is_some_and(|player| player.may_build()) =>
        {
            for (face, step) in edge_order(context, axis) {
                if state_at(context.world, offset(context.position, step))
                    .is_some_and(|state| states.replaceable.contains(&state))
                    && context.place_held_block(context.position, face)
                {
                    if !context.creative {
                        context.stack.shrink(1);
                    }
                    return BlockUseResult::Success;
                }
            }
            BlockUseResult::Fail
        }
        Some("minecraft:shears") => {
            play_sound(context, "minecraft:entity.sheep.shear", 1.0);
            apply_dye(context, states, &entry, FRAME, axis);
            BlockUseResult::Success
        }
        Some(id) if entry.name != FRAME => {
            let Some(color) = id
                .strip_prefix("minecraft:")
                .and_then(|id| id.strip_suffix("_dye"))
            else {
                return BlockUseResult::TryEmptyHand;
            };
            let target = format!("create:{color}_sail");
            if !is_sail(&target) {
                return BlockUseResult::TryEmptyHand;
            }
            let sample = (RandomState::new().hash_one(color) >> 48) as u16;
            let pitch = 1.1 - 0.2 * f32::from(sample) / 65_536.0;
            play_sound(context, "minecraft:item.dye.use", pitch);
            apply_dye(context, states, &entry, &target, axis);
            BlockUseResult::Success
        }
        _ => BlockUseResult::TryEmptyHand,
    }
}
