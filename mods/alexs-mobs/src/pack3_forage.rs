//! Gorilla leaf foraging from GorillaAIForageLeaves.
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{self, UNLOADED_STATE, World},
    entities::Entity,
    mob_ai::{self, goal_phase},
    mobs, stacks, tags,
};
use std::collections::HashMap;

pub const FORAGE: u64 = 3011;
const TARGET: &str = "alexsmobs:gorilla_forage_target";
const NEXT: &str = "alexsmobs:gorilla_forage_next";
const BREAKABLE: &str = "alexsmobs:gorilla_breakables";
const BANANAS: &str = "alexsmobs:drops_bananas";

fn reached(position: [f64; 3], target: Pos) -> bool {
    let dx = position[0].floor() - f64::from(target.x);
    let dz = position[2].floor() - f64::from(target.z);
    dx * dx + dz * dz < 4. && (position[1] - f64::from(target.y)).abs() <= 3.
}

fn ring(origin: Pos, radius: i32, height_offsets: &[i32]) -> Vec<Pos> {
    let mut positions = Vec::new();
    for &y in height_offsets {
        for x in -radius..=radius {
            for z in -radius..=radius {
                if x.abs().max(z.abs()) == radius {
                    positions.push(Pos {
                        x: origin.x + x,
                        y: origin.y + y,
                        z: origin.z + z,
                    });
                }
            }
        }
    }
    positions
}

fn block_name(content: content::Content, state: u32) -> Option<String> {
    if state == UNLOADED_STATE {
        return None;
    }
    content
        .describe_state(state)
        .map(|name| name.split('[').next().unwrap_or(&name).to_owned())
}

pub(super) fn find_tagged(
    world: World<'_>,
    origin: Pos,
    tag: &str,
    height_offsets: &[i32],
) -> Option<Pos> {
    let (content, tags) = (content::require().ok()?, tags::require().ok()?);
    let mut eligible = HashMap::new();
    for radius in 0..=32 {
        let positions = ring(origin, radius, height_offsets);
        for batch in positions.chunks(moddedmc_api::abi::MAX_WORLD_BATCH) {
            let mut states = vec![UNLOADED_STATE; batch.len()];
            if !world.read(batch, &mut states) {
                continue;
            }
            for (&pos, state) in batch.iter().zip(states) {
                if *eligible.entry(state).or_insert_with(|| {
                    block_name(content, state)
                        .is_some_and(|name| tags.contains("block", tag, &name))
                }) {
                    return Some(pos);
                }
            }
        }
    }
    None
}

fn decode(bytes: &[u8]) -> Option<(Pos, u8)> {
    let [
        x0,
        x1,
        x2,
        x3,
        y0,
        y1,
        y2,
        y3,
        z0,
        z1,
        z2,
        z3,
        ticks @ 0..=20,
    ] = bytes
    else {
        return None;
    };
    Some((
        Pos {
            x: i32::from_le_bytes([*x0, *x1, *x2, *x3]),
            y: i32::from_le_bytes([*y0, *y1, *y2, *y3]),
            z: i32::from_le_bytes([*z0, *z1, *z2, *z3]),
        },
        *ticks,
    ))
}

fn save(mob: Entity<'_>, pos: Pos, ticks: u8) -> bool {
    let mut bytes = [0; 13];
    bytes[..4].copy_from_slice(&pos.x.to_le_bytes());
    bytes[4..8].copy_from_slice(&pos.y.to_le_bytes());
    bytes[8..12].copy_from_slice(&pos.z.to_le_bytes());
    bytes[12] = ticks;
    mob.set_opaque_data(TARGET, &bytes)
}

fn drop_stack(world: World<'_>, pos: Pos, item: &str) {
    if item == "minecraft:air" {
        return;
    }
    let stack = super::MobNbt::from([
        ("id".into(), Value::String(item.into())),
        ("count".into(), Value::Int(1)),
    ]);
    if let (Ok(stacks), Ok(bytes)) = (stacks::require(), fastnbt::to_bytes(&stack)) {
        let position =
            [pos.x, pos.y, pos.z].map(|v| f64::from(v) + super::random(1000) as f64 / 1000.);
        stacks.spawn(world, position, [0.; 3], &bytes);
    }
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(mobs), Ok(content), Ok(tags), Some(now), Some(view)) = (
        mob_ai::require(),
        mobs::require(),
        content::require(),
        tags::require(),
        world.game_time(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_opaque_data(TARGET, &[]);
        ai.stop(mob);
        return false;
    }
    if mobs.age(mob).is_none_or(|age| age < 0)
        || super::pack3::ordered_sit(mob)
        || super::pack3::has_meal(mob)
        || mob.vehicle().is_some()
        || mobs.boolean_gamerule(world, "minecraft:mob_griefing") != Some(true)
    {
        return false;
    }
    if phase == goal_phase::CAN_START {
        let next = mob
            .opaque_data(NEXT)
            .and_then(|bytes| bytes.try_into().ok())
            .map(i64::from_le_bytes)
            .unwrap_or(0);
        if now < next {
            return false;
        }
        if !mob.set_opaque_data(
            NEXT,
            &(now.saturating_add(200 + super::random(200) as i64)).to_le_bytes(),
        ) {
            return false;
        }
        let [x, y, z] = view.position.map(|v| v.floor() as i32);
        return find_tagged(world, Pos { x, y, z }, BREAKABLE, &[-1, 0, -2, 1, -3, 2, 3])
            .is_some_and(|pos| save(mob, pos, 0));
    }
    let Some((pos, ticks)) = mob.opaque_data(TARGET).and_then(|bytes| decode(&bytes)) else {
        return false;
    };
    let mut state = [UNLOADED_STATE];
    if !world.read(&[pos], &mut state) {
        return false;
    }
    let Some(name) = block_name(content, state[0]) else {
        return false;
    };
    if !tags.contains("block", BREAKABLE, &name) {
        return false;
    }
    if phase != goal_phase::TICK {
        return true;
    }
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    if !reached(view.position, pos) {
        ai.walk_to(mob, center, 1.);
        return true;
    }
    ai.stop(mob);
    ai.look_at(mob, center);
    if ticks < 20 {
        return save(mob, pos, ticks + 1);
    }
    let Some(item) = content.block_item(state[0]) else {
        return false;
    };
    if world.destroy(pos, false) {
        drop_stack(world, pos, &item);
        if tags.contains("block", BANANAS, &name) && super::random(30) == 0 {
            drop_stack(world, pos, "alexsmobs:banana");
        }
    }
    mob.set_opaque_data(TARGET, &[]);
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forage_search_rings_and_reach_match_source_bounds() {
        let origin = Pos { x: -2, y: 64, z: 1 };
        let heights = [-1, 0, -2, 1, -3, 2, 3];
        assert_eq!(ring(origin, 0, &heights).len(), 7);
        assert_eq!(ring(origin, 32, &heights).len(), 32 * 8 * 7);
        assert!(reached([-1.1, 67., 1.1], origin));
        assert!(!reached([0., 64., 1.], origin));
        assert!(!reached([-2., 67.01, 1.], origin));
    }
}
