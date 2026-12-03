//! Skunk spray residue and bottled spray (Alex's Mobs 1.22.9).
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, State, World},
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    items::{self, Item},
};

pub const SPRAY: &str = "alexsmobs:skunk_spray";
pub const BOTTLE: &str = "alexsmobs:stink_bottle";
const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const OFFSETS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

fn offset(p: Pos, face: u8) -> Pos {
    let [x, y, z] = OFFSETS[usize::from(face)];
    Pos {
        x: p.x + x,
        y: p.y + y,
        z: p.z + z,
    }
}
fn properties(mask: u8, age: u8, wet: bool) -> String {
    let mut props = vec![format!("age={age}"), format!("waterlogged={wet}")];
    for (i, face) in FACES.iter().enumerate() {
        props.push(format!("{face}={}", mask & (1 << i) != 0));
    }
    props.sort();
    props.join(",")
}
fn parse(name: &str) -> Option<(u8, u8, bool)> {
    let props = name
        .strip_prefix(SPRAY)?
        .strip_prefix('[')?
        .strip_suffix(']')?;
    let mut mask = 0;
    for (i, face) in FACES.iter().enumerate() {
        if props
            .split(',')
            .any(|p| p.strip_suffix("=true") == Some(*face))
        {
            mask |= 1 << i;
        }
    }
    let age = props
        .split(',')
        .find_map(|p| p.strip_prefix("age="))?
        .parse()
        .ok()?;
    let wet = props.split(',').any(|p| p == "waterlogged=true");
    Some((mask, age, wet))
}
fn state(c: content::Content, mask: u8, age: u8, wet: bool) -> Option<u32> {
    if mask == 0 {
        c.state("minecraft:air")
    } else {
        c.state(&format!("{SPRAY}[{}]", properties(mask, age, wet)))
    }
}
pub(super) fn stack(id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
    ]))
    .ok()
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let c = content::require().map_err(missing)?;
    let mut variants = Vec::new();
    for mask in 1..64 {
        for age in 0..=3 {
            for wet in [false, true] {
                let props = properties(mask, age, wet);
                let physical = format!(
                    "minecraft:glow_lichen[{}]",
                    props
                        .split(',')
                        .filter(|p| !p.starts_with("age="))
                        .collect::<Vec<_>>()
                        .join(",")
                );
                variants.push((props, physical));
            }
        }
    }
    let states: Vec<_> = variants
        .iter()
        .map(|(props, physical)| State {
            properties: props,
            physical,
            model: "minecraft:block/glow_lichen",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect();
    c.add_block(
        reg,
        &Block {
            id: SPRAY,
            display_name: "Skunk Spray",
            entity: "",
            item_model: "",
            states: &states,
        },
        None,
    )?;
    let bytes = fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:glass_bottle".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(16),
            )])),
        ),
    ]))
    .map_err(missing)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: BOTTLE,
            display_name: "Stink Bottle",
            carrier: "minecraft:glass_bottle",
            model: "minecraft:item/honey_bottle",
        },
        &bytes,
    )
}

pub fn place(world: World<'_>, pos: Pos, face: u8) -> bool {
    if face >= 6 || !world.face_sturdy(offset(pos, face), face ^ 1) {
        return false;
    }
    let Ok(c) = content::require() else {
        return false;
    };
    let mut old = [0];
    if !world.read(&[pos], &mut old) {
        return false;
    }
    let Some(name) = c.describe_state(old[0]) else {
        return false;
    };
    let (mask, age, wet) = match parse(&name) {
        Some((mask, age, wet)) if mask & (1 << face) == 0 => (mask, age, wet),
        Some(_) => return false,
        None if matches!(
            name.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        ) =>
        {
            (0, 0, false)
        }
        None if name == "minecraft:water[level=0]" => (0, 0, true),
        _ => return false,
    };
    state(c, mask | (1 << face), age, wet)
        .is_some_and(|next| world.compare_state(pos, old[0], next))
}
pub fn bottle_place(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if ctx.face >= 6 || ctx.stack.count() == 0 {
        return UseResult::Fail;
    }
    let Some(empty) = stack("minecraft:glass_bottle") else {
        return UseResult::Fail;
    };
    let pos = offset(ctx.position, ctx.face);
    if !place(ctx.world, pos, ctx.face ^ 1) {
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    ctx.give(&empty);
    UseResult::Success
}
pub fn bottle_collect(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    if ctx.face >= 6
        || ctx
            .stack
            .read()
            .as_deref()
            .and_then(super::pack2_items::item)
            .as_deref()
            != Some("minecraft:glass_bottle")
    {
        return BlockUseResult::Pass;
    }
    let Ok(c) = content::require() else {
        return BlockUseResult::Pass;
    };
    let Some((mask, age, wet)) = c.describe_state(ctx.state).as_deref().and_then(parse) else {
        return BlockUseResult::Pass;
    };
    let bit = 1 << (ctx.face ^ 1);
    if mask & bit == 0 {
        return BlockUseResult::Pass;
    }
    let (Some(next), Some(full)) = (state(c, mask & !bit, age, wet), stack(BOTTLE)) else {
        return BlockUseResult::Fail;
    };
    if !ctx.world.compare_state(ctx.position, ctx.state, next) {
        return BlockUseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    ctx.give(&full);
    BlockUseResult::Success
}
fn next_age(age: u8) -> Option<u8> {
    (age < 3).then(|| age + 1)
}
pub fn random_tick(world: World<'_>, pos: Pos, id: u32) {
    if super::random(8) != 0 {
        return;
    }
    let Ok(c) = content::require() else { return };
    for p in std::iter::once(pos).chain((0..6).map(|f| offset(pos, f))) {
        let mut current = [0];
        if !world.read(&[p], &mut current) || (p == pos && current[0] != id) {
            continue;
        }
        if let Some((mask, age, wet)) = c.describe_state(current[0]).as_deref().and_then(parse) {
            let next = next_age(age)
                .map_or_else(|| c.state("minecraft:air"), |age| state(c, mask, age, wet));
            if let Some(next) = next {
                world.compare_state(p, current[0], next);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_face_and_age_round_trips() {
        for mask in 1..64 {
            for age in 0..=3 {
                for wet in [false, true] {
                    assert_eq!(
                        parse(&format!("{SPRAY}[{}]", properties(mask, age, wet))),
                        Some((mask, age, wet))
                    );
                }
            }
        }
        assert_eq!(next_age(0), Some(1));
        assert_eq!(next_age(2), Some(3));
        assert_eq!(next_age(3), None);
    }
}
