//! Disguised players can travel through the same connected vents as conductors.

use std::collections::HashSet;

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{self, Content, World},
    entities::{self, Entity},
    interaction::{BlockUseResult, UseBlock},
    tags,
};

pub(super) const ID: &str = "railways:conductor_vent";
const HEAD_SLOT: u32 = 39;
const DIRECTIONS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

pub(super) fn use_block(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    let content = content::require().ok()?;
    if !is_vent(&content.describe_state(context.state)?) {
        return None;
    }
    let player = context.player.filter(|player| disguised(*player))?;
    let view = player.view()?;
    let world = context.world;
    let direction = usize::from(context.face ^ 1);
    let target = exit_position(world, content, context.position, direction)?;
    let destination = [
        f64::from(target.x) + 0.5,
        f64::from(target.y),
        f64::from(target.z) + 0.5,
    ];
    if entities::require_dimension_travel().ok()?.teleport(
        player,
        world.dimension_id()?,
        destination,
        view.yaw,
        view.pitch,
        |_| {},
    ) {
        Some(BlockUseResult::Success)
    } else {
        None
    }
}

fn disguised(player: Entity<'_>) -> bool {
    let Some(stack) = player.player_inventory_stack(HEAD_SLOT) else {
        return false;
    };
    let Ok(stack) = fastnbt::from_bytes::<super::painting::Stack>(&stack) else {
        return false;
    };
    let Some(id) = super::painting::item(&stack) else {
        return false;
    };
    if !tags::require().is_ok_and(|tags| tags.contains("item", "railways:conductor_caps", id)) {
        return false;
    }
    let Some(Value::Compound(components)) = stack.get("components") else {
        return false;
    };
    let name = match components.get("minecraft:custom_name") {
        Some(Value::String(name)) => serde_json::from_str::<serde_json::Value>(name)
            .ok()
            .and_then(|json| {
                json.as_str()
                    .or_else(|| json.get("text")?.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| name.clone()),
        Some(Value::Compound(name)) => match name.get("text") {
            Some(Value::String(name)) => name.clone(),
            _ => return false,
        },
        _ => return false,
    };
    name == "sus" || name.starts_with("[sus]")
}

pub(super) fn is_vent(selector: &str) -> bool {
    selector.split('[').next() == Some(ID)
}

fn exit_position(
    world: World<'_>,
    content: Content,
    mut end: Pos,
    mut direction: usize,
) -> Option<Pos> {
    if direction >= DIRECTIONS.len() {
        return None;
    }
    let mut visited = HashSet::new();
    let state = |position| {
        let mut state = [content::UNLOADED_STATE];
        world
            .read(&[position], &mut state)
            .then(|| content.describe_state(state[0]))
            .flatten()
    };
    let air = |position| {
        state(position).is_some_and(|name| {
            matches!(
                name.as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            )
        })
    };
    for _ in 0..=super::server_config::CONFIG
        .max_conductor_vent_length
        .max(1)
    {
        let forward = offset(end, direction);
        if visited.contains(&forward) {
            return None;
        }
        if state(forward).is_some_and(|name| is_vent(&name)) {
            visited.insert(forward);
            end = forward;
            continue;
        }

        let sides =
            (0..DIRECTIONS.len()).filter(|&side| side != direction && side != direction ^ 1);
        let mut next = None;
        for side in sides.clone() {
            let position = offset(end, side);
            if visited.contains(&position) {
                return None;
            }
            if state(position).is_some_and(|name| is_vent(&name)) {
                next = Some((side, position));
                break;
            }
        }
        if let Some((side, position)) = next {
            visited.insert(position);
            direction = side;
            end = position;
            continue;
        }

        let mut exit = forward;
        if !air(exit) {
            let mut open = None;
            for side in sides {
                let position = offset(end, side);
                if visited.contains(&position) {
                    return None;
                }
                if air(position) {
                    open = Some(position);
                    break;
                }
            }
            exit = open?;
        }
        return Some(if air(offset(exit, 1)) {
            exit
        } else {
            offset(exit, 0)
        });
    }
    None
}

fn offset(position: Pos, direction: usize) -> Pos {
    let [x, y, z] = DIRECTIONS[direction];
    Pos {
        x: position.x + x,
        y: position.y + y,
        z: position.z + z,
    }
}
