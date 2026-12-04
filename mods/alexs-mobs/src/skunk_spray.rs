//! Skunk spray residue and bottled spray (Alex's Mobs 1.22.9).
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, State, World},
    effects,
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    items::{self, Item},
    loaded_volume, mobs,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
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
fn replace(world: World<'_>, pos: Pos, old: u32, next: u32) -> bool {
    loaded_volume::require_cell_replace().is_ok_and(|r| r.replace_state(world, pos, old, next))
}
pub(super) fn deposit(world: World<'_>, hit: Pos, eye: [f64; 3], delta: [f64; 3]) {
    if let Some((pos, face)) = entry_face(hit, eye, delta) {
        place(world, pos, face);
    }
}
fn entry_face(hit: Pos, eye: [f64; 3], delta: [f64; 3]) -> Option<(Pos, u8)> {
    let min = [f64::from(hit.x), f64::from(hit.y), f64::from(hit.z)];
    let (axis, _) = (0..3)
        .filter(|&i| delta[i].abs() > 1e-9)
        .map(|i| {
            (
                i,
                (min[i] + if delta[i] < 0. { 1. } else { 0. } - eye[i]) / delta[i],
            )
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let face = if delta[axis] > 0. {
        [5, 1, 3][axis]
    } else {
        [4, 0, 2][axis]
    };
    Some((offset(hit, face ^ 1), face))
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
    .map_err(|_| RegistrationError::InvalidDefinition)?;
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
    state(c, mask | (1 << face), age, wet).is_some_and(|next| replace(world, pos, old[0], next))
}
fn replaceable_for_bottle(name: &str) -> bool {
    parse(name).is_some_and(|(mask, _, _)| mask != 63)
        || matches!(
            name,
            "minecraft:air"
                | "minecraft:cave_air"
                | "minecraft:void_air"
                | "minecraft:water[level=0]"
        )
}

fn placement_faces(yaw: f32, pitch: f32, preferred: Option<u8>) -> [u8; 6] {
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    let look = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let dot = |face: u8| {
        OFFSETS[usize::from(face)]
            .into_iter()
            .zip(look)
            .map(|(a, b)| f64::from(a) * b)
            .sum::<f64>()
    };
    let mut faces = [0, 1, 2, 3, 4, 5];
    faces.sort_by(|a, b| dot(*b).total_cmp(&dot(*a)));
    if let Some(index) = faces.iter().position(|face| Some(*face) == preferred) {
        faces[..=index].rotate_right(1);
    }
    faces
}

pub fn bottle_place(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if ctx.face >= 6 || ctx.stack.count() == 0 {
        return UseResult::Fail;
    }
    let Some(empty) = stack("minecraft:glass_bottle") else {
        return UseResult::Fail;
    };
    let Ok(c) = content::require() else {
        return UseResult::Fail;
    };
    let mut clicked = [0];
    if !ctx.world.read(&[ctx.position], &mut clicked) {
        return UseResult::Fail;
    }
    let replace_clicked = c
        .describe_state(clicked[0])
        .is_some_and(|name| replaceable_for_bottle(&name));
    let pos = if replace_clicked {
        ctx.position
    } else {
        offset(ctx.position, ctx.face)
    };
    let (yaw, pitch) = ctx
        .player
        .and_then(|p| p.view())
        .map_or((0., 0.), |v| (v.yaw, v.pitch));
    let faces = placement_faces(yaw, pitch, (!replace_clicked).then_some(ctx.face ^ 1));
    if !faces.into_iter().any(|face| place(ctx.world, pos, face)) {
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    ctx.give(&empty);
    // ItemStinkBottle.java:18–28 delegates to BlockItem.place; the
    // residue uses SoundType.FROGSPAWN (BlockSkunkSpray.java:39–41).
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    if let Ok(fx) = effects::require() {
        fx.play_sound(
            ctx.world,
            center,
            "minecraft:block.frogspawn.place",
            effects::SOUND_BLOCKS,
            1.,
            0.8,
        );
        fx.emit_game_event(
            ctx.world,
            "minecraft:block_place",
            center,
            ctx.player.map(|player| player.id()),
        );
    }
    if let (Some(player), Ok(mobs)) = (ctx.player, mobs::require()) {
        let _ = mobs.award_stat(player, "minecraft:used", BOTTLE, 1);
    }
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
    if !replace(ctx.world, ctx.position, ctx.state, next) {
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
static DECAY: LazyLock<Mutex<HashMap<usize, HashMap<Pos, i64>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
fn schedule(world: World<'_>, pos: Pos) {
    if let Some(now) = world.game_time() {
        DECAY
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(world.id())
            .or_default()
            .entry(pos)
            .or_insert(now + 50 + super::random(51) as i64);
    }
}
pub(super) fn tick(world: World<'_>) {
    let Some(now) = world.game_time() else { return };
    let due = {
        let mut queue = DECAY.lock().unwrap_or_else(|e| e.into_inner());
        let Some(positions) = queue.get_mut(&world.id()) else {
            return;
        };
        let due: Vec<_> = positions
            .iter()
            .filter_map(|(&pos, &at)| (at <= now).then_some(pos))
            .collect();
        for pos in &due {
            positions.remove(pos);
        }
        due
    };
    for pos in due {
        let mut id = [0];
        if world.read(&[pos], &mut id) {
            random_tick(world, pos, id[0]);
        }
    }
}
pub fn random_tick(world: World<'_>, pos: Pos, id: u32) {
    let Ok(c) = content::require() else { return };
    if c.describe_state(id).as_deref().and_then(parse).is_none() {
        return;
    }
    if super::random(8) != 0 {
        schedule(world, pos);
        return;
    }
    for p in (0..6).map(|f| offset(pos, f)).chain(std::iter::once(pos)) {
        let mut current = [0];
        if !world.read(&[p], &mut current) || (p == pos && current[0] != id) {
            continue;
        }
        if let Some((mask, age, wet)) = c.describe_state(current[0]).as_deref().and_then(parse) {
            let next = next_age(age)
                .map_or_else(|| c.state("minecraft:air"), |age| state(c, mask, age, wet));
            if let Some(next) = next
                && replace(world, p, current[0], next)
                && p != pos
                && age < 3
            {
                schedule(world, p);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bottle_can_extend_existing_spray_and_tries_alternate_faces() {
        assert!(replaceable_for_bottle(&format!(
            "{SPRAY}[{}]",
            properties(8, 2, true)
        )));
        assert!(!replaceable_for_bottle(&format!(
            "{SPRAY}[{}]",
            properties(63, 2, true)
        )));
        assert!(!replaceable_for_bottle("minecraft:stone"));
        assert_eq!(placement_faces(0., 0., None)[0], 3);
        assert_eq!(placement_faces(0., 90., None)[0], 0);
        let faces = placement_faces(0., 0., Some(2));
        assert_eq!(faces[..2], [2, 3]);
        assert_eq!(
            faces.into_iter().find(|face| [0, 3].contains(face)),
            Some(3)
        );
    }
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
    #[test]
    fn spray_lands_on_near_face_of_hit_block() {
        let hit = Pos { x: 3, y: 2, z: 1 };
        assert_eq!(
            entry_face(hit, [0.5, 2.5, 1.5], [5., 0., 0.]),
            Some((Pos { x: 2, ..hit }, 5))
        );
        assert_eq!(
            entry_face(hit, [3.5, 5., 1.5], [0., -5., 0.]),
            Some((Pos { y: 3, ..hit }, 0))
        );
    }
}
