//! Grizzly bear approach, wait and native honey harvest.
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{self, World},
    entities::{Entity, EntityView},
    mob_ai, mobs, stacks, tags,
};
use std::{collections::HashMap, sync::OnceLock};

const RAID: &str = "alexsmobs:grizzly_raid";
static HONEY_STATES: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();

fn honey_states(content: content::Content) -> &'static HashMap<u32, &'static str> {
    HONEY_STATES.get_or_init(|| {
        let mut states = HashMap::new();
        for block in ["minecraft:bee_nest", "minecraft:beehive"] {
            for facing in ["north", "south", "east", "west"] {
                for level in 1..=5 {
                    if let Some(state) =
                        content.state(&format!("{block}[facing={facing},honey_level={level}]"))
                    {
                        states.insert(state, block);
                    }
                }
            }
        }
        states
    })
}

fn honeyed_hive(
    world: World<'_>,
    position: Pos,
    content: content::Content,
    tags: tags::Tags,
) -> Option<u32> {
    let mut state = [0];
    if !world.read(&[position], &mut state) {
        return None;
    }
    let block = honey_states(content).get(&state[0])?;
    (tags.contains("block", "alexsmobs:grizzly_beehive", block)
        && world.block_entity(position).is_some())
    .then_some(state[0])
}

fn nearest_hive(
    world: World<'_>,
    at: Pos,
    content: content::Content,
    tags: tags::Tags,
) -> Option<Pos> {
    // MoveToBlockGoal checks alternating vertical layers, then horizontal
    // rings in its alternating signed-coordinate order. Only read loaded cells.
    let valid = honey_states(content);
    let mut points = Vec::new();
    let mut states = [0; 1024];
    for dy in alternating(0, 8) {
        for distance in 0_i32..32 {
            points.clear();
            for dx in alternating(0, distance) {
                let first_z = if dx.abs() < distance { distance } else { 0 };
                for dz in alternating(first_z, distance) {
                    points.push(Pos {
                        x: at.x + dx,
                        y: at.y + dy - 1,
                        z: at.z + dz,
                    });
                }
            }
            for positions in points.chunks(states.len()) {
                let results = &mut states[..positions.len()];
                if world.read(positions, results)
                    && let Some(pos) = positions.iter().zip(results).find_map(|(&pos, state)| {
                        let block = valid.get(state)?;
                        (tags.contains("block", "alexsmobs:grizzly_beehive", block)
                            && world.block_entity(pos).is_some())
                        .then_some(pos)
                    })
                {
                    return Some(pos);
                }
            }
        }
    }
    None
}

fn alternating(first: i32, last: i32) -> impl Iterator<Item = i32> {
    std::iter::successors(Some(first), |&n| Some(if n > 0 { -n } else { 1 - n }))
        .take_while(move |&n| n <= last)
}

fn reached_xz(pos: Pos, at: [f64; 3]) -> bool {
    let dx = f64::from(pos.x) - at[0].floor();
    let dz = f64::from(pos.z) - at[2].floor();
    dx * dx + dz * dz < 4.
}

pub(super) fn stop(mob: Entity<'_>) {
    let Some(mut saved) = mob
        .data(RAID)
        .and_then(|raw| fastnbt::from_bytes::<super::MobNbt>(&raw).ok())
    else {
        return;
    };
    if saved.remove("Hive").is_some() {
        saved.remove("Wait");
        saved.remove("Try");
        saved.remove("SafeWait");
        saved.remove("Deadline");
        if let Ok(bytes) = fastnbt::to_bytes(&saved) {
            mob.set_data(RAID, &bytes);
        }
    }
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>, view: EntityView) -> Option<bool> {
    let (mobs, ai, content, tags) = (
        mobs::require().ok()?,
        mob_ai::require().ok()?,
        content::require().ok()?,
        tags::require().ok()?,
    );
    if mobs.age(mob)? < 0 || mobs.boolean_gamerule(world, "minecraft:mob_griefing") != Some(true) {
        mob.set_data(RAID, &[]);
        return None;
    }
    let now = world.game_time()?;
    let mut saved = mob
        .data(RAID)
        .and_then(|raw| fastnbt::from_bytes::<super::MobNbt>(&raw).ok())
        .unwrap_or_default();
    let mut trying = match saved.get("Try") {
        Some(Value::Int(ticks)) => *ticks,
        _ => 0,
    };
    let mut safe_wait = match saved.get("SafeWait") {
        Some(Value::Int(ticks)) => *ticks,
        _ => 1200,
    };
    if trying > 1200 || trying < -safe_wait {
        saved.remove("Hive");
        saved.remove("Wait");
        trying = 0;
        saved.remove("Try");
        saved.remove("SafeWait");
        mob.set_data(RAID, &fastnbt::to_bytes(&saved).ok()?);
    }
    let mut wait = match saved.get("Wait") {
        Some(Value::Int(ticks)) => *ticks,
        _ => 0,
    };
    let mut starting = false;
    let pos = match saved.get("Hive") {
        Some(Value::IntArray(values)) if values.len() == 3 => Pos {
            x: values[0],
            y: values[1],
            z: values[2],
        },
        _ => {
            if matches!(saved.get("Next"), Some(Value::Long(next)) if now < *next) {
                return None;
            }
            saved.insert(
                "Next".into(),
                Value::Long(now.saturating_add(200 + super::random(200) as i64)),
            );
            mob.set_data(RAID, &fastnbt::to_bytes(&saved).ok()?);
            let [x, y, z] = view.position.map(|axis| axis.floor() as i32);
            let pos = nearest_hive(world, Pos { x, y, z }, content, tags)?;
            starting = true;
            trying = 0;
            wait = 0;
            safe_wait = 1200 + super::random(1200 + super::random(1200)) as i32;
            pos
        }
    };
    let Some(state) = honeyed_hive(world, pos, content, tags) else {
        saved.remove("Hive");
        saved.remove("Wait");
        mob.set_data(RAID, &fastnbt::to_bytes(&saved).ok()?);
        return None;
    };
    let destination = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 1.,
        f64::from(pos.z) + 0.5,
    ];
    let target_center = [destination[0], destination[1] + 0.5, destination[2]];
    if starting {
        ai.walk_to(mob, destination, 1.);
    }
    // The base goal advances its try counter using 3-D distance. The
    // release then updates it again based on its overridden XZ reach test.
    if super::pack2_items::distance(target_center, view.position) < 2. {
        trying -= 1;
    } else {
        trying += 1;
        if trying % 40 == 0 {
            ai.walk_to(mob, destination, 1.);
        }
    }
    let horizontal_reached = reached_xz(pos, view.position);
    if horizontal_reached {
        trying -= 1;
    } else {
        trying += 1;
        if trying % 40 == 0 {
            ai.walk_to(mob, destination, 1.);
        }
    }
    let has_reached = horizontal_reached && (f64::from(pos.y) - view.position[1]).abs() <= 3.;
    let standing = view.position[1] + 2. < f64::from(pos.y);
    if has_reached {
        ai.stop(mob);
        ai.look_at(mob, [destination[0], f64::from(pos.y), destination[2]]);
        if wait >= 20 {
            if let Some(honey) = world.harvest_beehive(pos, state, mob, 15., 100, 400) {
                drop_honeycomb(world, pos, honey);
            }
            saved.remove("Hive");
            saved.remove("Wait");
            saved.remove("Try");
            saved.remove("SafeWait");
            saved.insert(
                "Next".into(),
                Value::Long(now.saturating_add(200 + super::random(200) as i64)),
            );
            mob.set_data(RAID, &fastnbt::to_bytes(&saved).ok()?);
            return Some(standing);
        }
        wait += 1;
    }
    saved.insert(
        "Hive".into(),
        Value::IntArray(fastnbt::IntArray::new(vec![pos.x, pos.y, pos.z])),
    );
    saved.insert("Wait".into(), Value::Int(wait));
    saved.insert("Try".into(), Value::Int(trying));
    saved.insert("SafeWait".into(), Value::Int(safe_wait));
    mob.set_data(RAID, &fastnbt::to_bytes(&saved).ok()?);
    Some(has_reached && standing)
}

fn drop_honeycomb(world: World<'_>, position: Pos, amount: u8) {
    let Ok(stacks) = stacks::require() else {
        return;
    };
    let Ok(stack) = fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:honeycomb".into())),
        ("count".into(), Value::Int(1)),
    ])) else {
        return;
    };
    for _ in 0..amount {
        let at = [position.x, position.y, position.z]
            .map(|axis| f64::from(axis) + world.random_double().unwrap_or(0.5));
        stacks.spawn(world, at, [0., 0.1, 0.], &stack);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_to_block_search_uses_release_signed_order_and_integer_xz_reach() {
        assert_eq!(alternating(0, 2).collect::<Vec<_>>(), [0, 1, -1, 2, -2]);
        assert_eq!(alternating(2, 2).collect::<Vec<_>>(), [2, -2]);
        let pos = Pos { x: 0, y: 4, z: 0 };
        assert!(reached_xz(pos, [1.99, 0., 0.99]));
        assert!(!reached_xz(pos, [2., 4., 0.]));
    }
}
