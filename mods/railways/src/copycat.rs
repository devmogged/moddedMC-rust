use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    block_displays::{self, BlockDisplay},
    content::{self, Content, ContentEvent, World},
    interaction::{BlockUseResult, UseBlock},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
};

pub(super) const ID: &str = "railways:copycat_headstock";
const MATERIAL: &str = "Material";
const CONSUMED: &str = "ConsumedItem";
const COLOR: &str = "Color";
type Compound = HashMap<String, Value>;
type Displays = HashMap<(usize, Pos), (Option<i32>, Option<i32>)>;
static DISPLAYS: LazyLock<Mutex<Displays>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn dye(id: &str) -> Option<usize> {
    let id = id.strip_prefix("minecraft:")?.strip_suffix("_dye")?;
    super::caps::COLORS
        .iter()
        .position(|(color, _)| *color == id)
}

pub(super) fn use_block(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !context.with_item {
        return None;
    }
    let content = content::require().ok()?;
    if !is_headstock(content, context.state) {
        return None;
    }
    let player = context.player.filter(|player| player.may_build())?;
    let world = context.world;
    let position = context.position;
    let old = context.stack.read()?;
    let mut held: Compound = fastnbt::from_bytes(&old).ok()?;
    let Value::String(item) = held.get("id")? else {
        return None;
    };
    let saved = world.entity_snapshot(position)?;
    let mut data: Compound = fastnbt::from_bytes(&saved.nbt).ok()?;
    let success = if let Some(color) = dye(item) {
        let color = Value::Int(color as i32);
        if data.get(COLOR) == Some(&color) {
            return None;
        }
        data.insert(COLOR.into(), color);
        world.compare_entity(position, &saved, &fastnbt::to_bytes(&data).ok()?)
    } else if item == "create:wrench" {
        data.remove(MATERIAL)?;
        let consumed = data.remove(CONSUMED);
        let replacement = fastnbt::to_bytes(&data).ok()?;
        if let Some(Value::Compound(stack)) = consumed
            && !context.creative
        {
            let slot = (0..36).find(|&slot| player.player_inventory_stack(slot).is_none())?;
            player_transactions::require().ok()?.compare(
                world,
                player,
                &[SlotEdit {
                    slot,
                    expected: &[],
                    replacement: &fastnbt::to_bytes(&stack).ok()?,
                }],
                Some(BlockEntityEdit {
                    position,
                    expected: &saved,
                    replacement: &replacement,
                }),
            )
        } else {
            world.compare_entity(position, &saved, &replacement)
        }
    } else {
        if context.sneaking || data.contains_key(MATERIAL) || item == ID {
            return None;
        }
        let material = content.state(item)?;
        if content.block_item(material).as_deref() != Some(item)
            || item.ends_with("_slab")
            || item.ends_with("_stairs")
            || item.ends_with("_fence")
            || item.ends_with("_wall")
        {
            return None;
        }
        let Value::Int(count) = held.get("count")? else {
            return None;
        };
        let count = *count;
        if count < 1 {
            return Some(BlockUseResult::Fail);
        }
        data.insert(
            MATERIAL.into(),
            Value::Compound(Compound::from([(
                "Name".into(),
                Value::String(item.clone()),
            )])),
        );
        if context.creative {
            world.compare_entity(position, &saved, &fastnbt::to_bytes(&data).ok()?)
        } else {
            held.insert("count".into(), Value::Int(1));
            data.insert(CONSUMED.into(), Value::Compound(held.clone()));
            let remaining = if count == 1 {
                Vec::new()
            } else {
                held.insert("count".into(), Value::Int(count - 1));
                fastnbt::to_bytes(&held).ok()?
            };
            context.compare_hand_block(&old, &remaining, &saved, &fastnbt::to_bytes(&data).ok()?)
        }
    };
    if success {
        refresh(world, content, position);
    }
    Some(if success {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

fn is_headstock(content: Content, state: u32) -> bool {
    content
        .describe_state(state)
        .is_some_and(|state| state.starts_with("railways:copycat_headstock["))
}

pub(super) fn events(world: World<'_>, events: &[ContentEvent]) {
    let Ok(content) = content::require() else {
        return;
    };
    for event in events {
        if is_headstock(content, event.state) || is_headstock(content, event.previous) {
            if event.reason == content::UNLOADED {
                remove(world, event.position);
            } else {
                refresh(world, content, event.position);
            }
        }
    }
}

fn remove(world: World<'_>, pos: Pos) {
    if let Some((material, dye)) = DISPLAYS
        .lock()
        .ok()
        .and_then(|mut displays| displays.remove(&(world.id(), pos)))
        && let Ok(api) = block_displays::require()
    {
        for handle in [material, dye].into_iter().flatten() {
            api.remove(world, handle);
        }
    }
}

fn refresh(world: World<'_>, content: Content, pos: Pos) {
    remove(world, pos);
    let spawn = || {
        let api = block_displays::require().ok()?;
        let saved = world.entity_snapshot(pos)?;
        let state = content.describe_state(saved.state)?;
        let (_, properties) = state.strip_suffix(']')?.split_once('[')?;
        let mut parts = properties.split(',');
        let facing = parts.find_map(|pair| pair.strip_prefix("facing="))?;
        let upside = properties.split(',').any(|pair| pair == "upside_down=true");
        let facing = match facing {
            "north" => 0,
            "east" => 1,
            "south" => 2,
            "west" => 3,
            _ => return None,
        };
        let data: Compound = fastnbt::from_bytes(&saved.nbt).ok()?;
        let project = |state: u32, mut min: [f64; 3], mut max: [f64; 3]| {
            if upside {
                (min[1], max[1]) = (1.0 - max[1], 1.0 - min[1]);
                (min[2], max[2]) = (1.0 - max[2], 1.0 - min[2]);
            }
            for _ in 0..facing {
                (min[0], min[2], max[0], max[2]) = (1.0 - max[2], min[0], 1.0 - min[2], max[0]);
            }
            api.spawn(
                world,
                state,
                &BlockDisplay {
                    position: [
                        f64::from(pos.x) + min[0],
                        f64::from(pos.y) + min[1],
                        f64::from(pos.z) + min[2],
                    ],
                    translation: [0.0; 3],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: std::array::from_fn(|axis| (max[axis] - min[axis]) as f32),
                    transform_interpolation: 0,
                    position_interpolation: 0,
                    brightness: -1,
                },
            )
        };
        let material = match data.get(MATERIAL) {
            Some(Value::Compound(material)) => match material.get("Name") {
                Some(Value::String(name)) => content.state(name),
                _ => None,
            },
            _ => None,
        }
        .and_then(|state| project(state, [-0.001, 0.249, 0.8115], [1.001, 1.001, 1.001]));
        let accent = match data.get(COLOR) {
            Some(Value::Int(color)) => usize::try_from(*color)
                .ok()
                .and_then(|index| super::caps::COLORS.get(index)),
            _ => None,
        }
        .and_then(|(color, _)| {
            let state = content.state(&format!("minecraft:{color}_wool"))?;
            project(state, [0.0, 0.875, 0.81], [1.0, 1.0, 0.8125])
        });
        Some((material, accent))
    };
    if let Some((material, dye)) = spawn()
        && (material.is_some() || dye.is_some())
        && let Ok(mut displays) = DISPLAYS.lock()
    {
        displays.insert((world.id(), pos), (material, dye));
    }
}
