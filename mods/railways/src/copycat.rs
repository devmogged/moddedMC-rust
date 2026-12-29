use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    sync::{LazyLock, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    block_displays::{self, BlockDisplay},
    block_output,
    content::{self, Content, ContentEvent, World},
    effects::{self, ParticleOption},
    entities::Entity,
    interaction::{BlockUseResult, PlayerWillDestroy, UseBlock},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
    stacks,
};

mod material;

use material::Material;

pub(super) const ID: &str = "railways:copycat_headstock";
const MATERIAL: &str = "Material";
const CONSUMED: &str = "ConsumedItem";

pub(super) fn paint_material(world: World<'_>, content: Content, position: Pos) -> Option<u32> {
    let data = fastnbt::from_bytes::<Compound>(&world.entity_snapshot(position)?.nbt).ok()?;
    Material::read(data.get(MATERIAL)?)?.state(content)
}

pub(super) fn repaint_material(
    world: World<'_>,
    content: Content,
    position: Pos,
    previous: u32,
    next: u32,
) -> bool {
    let applied = (|| {
        let snapshot = world.entity_snapshot(position)?;
        copycat_kind(content, snapshot.state)?;
        let mut data = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
        if Material::read(data.get(MATERIAL)?)?.state(content)? != previous {
            return None;
        }
        let material = Material::from_state(content, next)?;
        if let Some(Value::Compound(stack)) = data.get_mut(CONSUMED) {
            stack.insert("id".into(), Value::String(material.name.clone()));
        }
        data.insert(MATERIAL.into(), material.save());
        let replacement = fastnbt::to_bytes(&data).ok()?;
        world
            .compare_entity(position, &snapshot, &replacement)
            .then_some(())
    })()
    .is_some();
    if applied {
        refresh(world, content, position);
    }
    applied
}
/// Plan the ordinary paid Brush path from one exact owned Copycat cell.
/// The material and paid returned item change together; the block state stays
/// untouched. Do not borrow the projectile's independently committed edit.
pub(super) fn plan_brush_repaint(
    world: World<'_>,
    content: Content,
    position: Pos,
    state: u32,
    repaint: impl FnOnce(u32) -> Option<u32>,
) -> Option<(content::EntitySnapshot, Vec<u8>)> {
    let kind = copycat_kind(content, state)?;
    let saved = world.entity_snapshot(position)?;
    if saved.state != state || saved.incarnation == 0 {
        return None;
    }
    let mut data = fastnbt::from_bytes::<Compound>(&saved.nbt).ok()?;
    if !matches!(data.get("id"), Some(Value::String(id)) if id == kind) {
        return None;
    }
    let material = Material::read(data.get(MATERIAL)?)?;
    let before = material.state(content)?;
    let next = repaint(before).filter(|&next| next != before)?;
    let old_item = content.block_item(before)?;
    let new_item = content.block_item(next)?;
    repaint_paid_item(&mut data, &old_item, &new_item)?;
    data.insert(MATERIAL.into(), Material::from_state(content, next)?.save());
    Some((saved, fastnbt::to_bytes(&data).ok()?))
}

fn repaint_paid_item(data: &mut Compound, old_item: &str, new_item: &str) -> Option<()> {
    let Some(Value::Compound(stack)) = data.get_mut(CONSUMED) else {
        return None;
    };
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == old_item)
        || stack.get("count") != Some(&Value::Int(1))
        || old_item == new_item
    {
        return None;
    }
    stack.insert("id".into(), Value::String(new_item.to_owned()));
    Some(())
}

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
    let block = copycat_kind(content, context.state)?;
    let headstock = block == ID;
    let player = context.player.filter(|player| player.may_build())?;
    let world = context.world;
    let position = context.position;
    let old = context.stack.read()?;
    let mut held: Compound = fastnbt::from_bytes(&old).ok()?;
    let Value::String(item) = held.get("id")? else {
        return None;
    };
    let wrench = item == "create:wrench";
    if headstock && wrench && !context.sneaking && context.face < 2 {
        return rotate(context, content);
    }
    let saved = world.entity_snapshot(position)?;
    let mut data: Compound = fastnbt::from_bytes(&saved.nbt).ok()?;
    let mut particle = None;
    let mut cycled = false;
    let success = if let Some(color) = dye(item).filter(|_| headstock) {
        let value = Value::Int(color as i32);
        if data.get(COLOR) == Some(&value) {
            return None;
        }
        data.insert(COLOR.into(), value);
        let (color, _) = super::caps::COLORS[color];
        particle = content.state(&format!("minecraft:{color}_wool"));
        world.compare_entity(position, &saved, &fastnbt::to_bytes(&data).ok()?)
    } else if wrench {
        data.remove(MATERIAL)?;
        let consumed = data.remove(CONSUMED);
        let replacement = fastnbt::to_bytes(&data).ok()?;
        particle = Some(saved.state);
        if let Some(Value::Compound(stack)) = consumed
            && !context.creative
        {
            refund(
                world,
                player,
                stack,
                BlockEntityEdit {
                    position,
                    expected: &saved,
                    replacement: &replacement,
                },
            )
            .unwrap_or(false)
        } else {
            world.compare_entity(position, &saved, &replacement)
        }
    } else if let Some(previous) = data.get(MATERIAL) {
        let mut material = Material::read(previous)?;
        if context.sneaking || &material.name != item {
            return None;
        }
        material.cycle(content)?;
        data.insert(MATERIAL.into(), material.save());
        cycled = true;
        world.compare_entity(position, &saved, &fastnbt::to_bytes(&data).ok()?)
    } else {
        if context.sneaking || item == block {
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
        let mut material = Material::from_state(content, material)?;
        material.orient(content, context.face);
        data.insert(MATERIAL.into(), material.save());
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
        if cycled && let Ok(effects) = effects::require() {
            effects.play_sound(
                world,
                center(position),
                "minecraft:entity.item_frame.add_item",
                moddedmc_api::abi::SOUND_BLOCKS,
                0.75,
                0.95,
            );
        }
        if let (Some(state), Ok(effects)) = (particle, effects::require()) {
            effects.particles_with_options(
                world,
                "minecraft:block",
                center(position),
                [0.3; 3],
                0.1,
                64,
                ParticleOption::Block(state),
                None,
            );
        }
    }
    Some(if success {
        BlockUseResult::Success
    } else if wrench {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    })
}

fn refund(
    world: World<'_>,
    player: Entity<'_>,
    mut stack: Compound,
    block: BlockEntityEdit<'_>,
) -> Option<bool> {
    let raw = fastnbt::to_bytes(&stack).ok()?;
    let stacks = stacks::require().ok()?;
    let item = stack.remove("id")?;
    let count = stacks.info(&raw)?.count;
    let mut empty = None;
    let transactions = player_transactions::require().ok()?;
    for slot in 0..36 {
        let Some(current) = player.player_inventory_stack(slot) else {
            empty.get_or_insert(slot);
            continue;
        };
        let Ok(mut next) = fastnbt::from_bytes::<Compound>(&current) else {
            continue;
        };
        let Some(info) = stacks.info(&current) else {
            continue;
        };
        let total = info.count + count;
        if total <= info.max_count
            && next.get("id") == Some(&item)
            && stacks.matches_components(&raw, &current, true, true) == Some(true)
        {
            next.insert("count".into(), Value::Int(total as i32));
            return Some(transactions.compare(
                world,
                player,
                &[SlotEdit {
                    slot,
                    expected: &current,
                    replacement: &fastnbt::to_bytes(&next).ok()?,
                }],
                Some(block),
            ));
        }
    }
    if let Some(slot) = empty {
        return Some(transactions.compare(
            world,
            player,
            &[SlotEdit {
                slot,
                expected: &[],
                replacement: &raw,
            }],
            Some(block),
        ));
    }
    let mut position = player.view()?.position;
    position[1] += 0.5;
    Some(
        block_output::require_positioned()
            .ok()?
            .item(world, block, &raw, position, [0.0; 3]),
    )
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

fn rotate(context: &UseBlock<'_>, content: Content) -> Option<BlockUseResult> {
    let state = content.describe_state(context.state)?;
    let facing = state.split_once("facing=")?.1.split(',').next()?;
    let next = material::clockwise(facing)?;
    let rotated = content.state(&state.replacen(
        &format!("facing={facing}"),
        &format!("facing={next}"),
        1,
    ))?;
    if context.world.can_survive(context.position, rotated) != Some(true) {
        return None;
    }
    if !context
        .world
        .compare_state(context.position, context.state, rotated)
    {
        return Some(BlockUseResult::Fail);
    }
    if let Ok(effects) = effects::require() {
        let pitch = f32::from(RandomState::new().hash_one(context.position) as u16) / 65_536.0;
        effects.play_sound(
            context.world,
            center(context.position),
            "minecraft:block.wooden_trapdoor.close",
            moddedmc_api::abi::SOUND_BLOCKS,
            0.25,
            1.25 * (0.5 + pitch),
        );
    }
    Some(BlockUseResult::Success)
}

pub(super) fn copycat_kind(content: Content, state: u32) -> Option<&'static str> {
    let selector = content.describe_state(state)?;
    match selector.split('[').next()? {
        ID => Some(ID),
        super::vent::ID => Some(super::vent::ID),
        _ => None,
    }
}

pub(super) fn player_will_destroy(context: &PlayerWillDestroy<'_>) {
    if content::require().is_ok_and(|content| copycat_kind(content, context.state).is_some()) {
        if context.creative {
            super::suppress_drop(context.world, context.position);
        } else {
            super::suppressed(context.world, context.position);
        }
    }
}

pub(super) fn replaced(world: World<'_>, event: &ContentEvent) {
    let Ok(content) = content::require() else {
        return;
    };
    let before = copycat_kind(content, event.previous);
    if event.reason != content::STATE_CHANGED
        || before.is_none()
        || before == copycat_kind(content, event.state)
        || super::suppressed(world, event.position)
    {
        return;
    }
    let stored = || {
        let data: Compound = fastnbt::from_bytes(&world.entity(event.position)?).ok()?;
        let Value::Compound(stack) = data.get(CONSUMED)? else {
            return None;
        };
        fastnbt::to_bytes(stack).ok()
    };
    if let (Some(stack), Ok(stacks)) = (stored(), stacks::require()) {
        stacks.spawn(world, center(event.position), [0.0, 0.125, 0.0], &stack);
    }
}

pub(super) fn events(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Ok(content) = content::require() else {
        return;
    };
    for event in events {
        if copycat_kind(content, event.state).is_some()
            || copycat_kind(content, event.previous).is_some()
        {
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

pub(super) fn refresh(world: World<'_>, content: Content, pos: Pos) {
    remove(world, pos);
    let spawn = || {
        let api = block_displays::require().ok()?;
        let saved = world.entity_snapshot(pos)?;
        let state = content.describe_state(saved.state)?;
        let (id, properties) = state.strip_suffix(']')?.split_once('[')?;
        let facing = properties
            .split(',')
            .find_map(|pair| pair.strip_prefix("facing="));
        let upside = properties.split(',').any(|pair| pair == "upside_down=true");
        let facing = match facing {
            Some("north") => 0,
            Some("east") => 1,
            Some("south") => 2,
            Some("west") => 3,
            None if id == super::vent::ID => 0,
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
        let (min, max) = if id == super::vent::ID {
            ([0.0; 3], [1.0; 3])
        } else {
            ([-0.001, 0.249, 0.8115], [1.001, 1.001, 1.001])
        };
        let material = data
            .get(MATERIAL)
            .and_then(Material::read)
            .and_then(|material| material.state(content))
            .and_then(|state| project(state, min, max));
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

#[cfg(test)]
mod brush_tests {
    use super::*;

    #[test]
    fn repainting_one_paid_material_retains_every_component_and_other_field() {
        let mut data = Compound::from([
            (COLOR.into(), Value::Int(14)),
            (
                CONSUMED.into(),
                fastnbt::nbt!({
                    "id": "railways:locometal_pillar", "count": 1_i32,
                    "components": {"minecraft:custom_data": {"Paid": 71_i32},
                        "minecraft:custom_name": {"text": "Owned"}}
                }),
            ),
        ]);
        let mut expected = data.clone();
        let Some(Value::Compound(stack)) = expected.get_mut(CONSUMED) else {
            panic!("fixture consumed item");
        };
        stack.insert(
            "id".into(),
            Value::String("railways:red_locometal_pillar".into()),
        );
        assert_eq!(
            repaint_paid_item(
                &mut data,
                "railways:locometal_pillar",
                "railways:red_locometal_pillar"
            ),
            Some(())
        );
        assert_eq!(data, expected);
        assert_eq!(
            repaint_paid_item(
                &mut data,
                "railways:locometal_pillar",
                "railways:red_locometal_pillar"
            ),
            None
        );
        assert_eq!(data, expected);
    }

    #[test]
    fn repainting_refuses_missing_or_non_singleton_paid_material() {
        let mut data = Compound::new();
        assert_eq!(
            repaint_paid_item(
                &mut data,
                "railways:locometal_pillar",
                "railways:red_locometal_pillar"
            ),
            None
        );
        data.insert(
            CONSUMED.into(),
            fastnbt::nbt!({
                "id": "railways:locometal_pillar", "count": 2_i32
            }),
        );
        let before = data.clone();
        assert_eq!(
            repaint_paid_item(
                &mut data,
                "railways:locometal_pillar",
                "railways:red_locometal_pillar"
            ),
            None
        );
        assert_eq!(data, before);
    }
}
