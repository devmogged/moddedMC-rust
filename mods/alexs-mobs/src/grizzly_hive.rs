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
    tags.contains("block", "alexsmobs:grizzly_beehive", block)
        .then_some(state[0])
}

fn nearest_hive(
    world: World<'_>,
    at: Pos,
    content: content::Content,
    tags: tags::Tags,
) -> Option<Pos> {
    // Only read columns in loaded chunks. Check the nearest horizontal rings first.
    let valid = honey_states(content);
    let mut points = Vec::new();
    let mut states = [0; 1024];
    for distance in 0_i32..=32 {
        points.clear();
        for dx in -distance..=distance {
            for dz in -distance..=distance {
                if dx.abs().max(dz.abs()) != distance {
                    continue;
                }
                for dy in [0, 1, -1, 2, -2, 3, -3, 4, -4, 5, -5, 6, -6, 7, -7, 8, -8] {
                    points.push(Pos {
                        x: at.x + dx,
                        y: at.y + dy,
                        z: at.z + dz,
                    });
                }
            }
        }
        for positions in points.chunks(states.len()) {
            let results = &mut states[..positions.len()];
            if world.read(positions, results)
                && let Some(pos) = positions.iter().zip(results).find_map(|(&pos, state)| {
                    let block = valid.get(state)?;
                    tags.contains("block", "alexsmobs:grizzly_beehive", block)
                        .then_some(pos)
                })
            {
                return Some(pos);
            }
        }
    }
    None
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
    if matches!(saved.get("Deadline"), Some(Value::Long(deadline)) if now > *deadline) {
        saved.remove("Hive");
        saved.remove("Deadline");
        saved.remove("Wait");
    }
    let mut wait = match saved.get("Wait") {
        Some(Value::Int(ticks)) => *ticks,
        _ => 0,
    };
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
            saved.insert("Deadline".into(), Value::Long(now.saturating_add(1200)));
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
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    let horizontal = (destination[0] - view.position[0]).hypot(destination[2] - view.position[2]);
    let has_reached = horizontal < 2. && (destination[1] - view.position[1]).abs() <= 3.;
    if has_reached {
        ai.stop(mob);
        ai.look_at(mob, destination);
        if wait >= 20 {
            if let Some(honey) = world.harvest_beehive(pos, state, mob, 15., 100, 400) {
                drop_honeycomb(world, pos, honey);
            }
            saved.remove("Hive");
            saved.remove("Wait");
            saved.insert(
                "Next".into(),
                Value::Long(now.saturating_add(200 + super::random(200) as i64)),
            );
            mob.set_data(RAID, &fastnbt::to_bytes(&saved).ok()?);
            return Some(true);
        }
        wait += 1;
    } else if !ai.navigating(mob) || now.is_multiple_of(20) {
        ai.walk_to(mob, destination, 1.);
    }
    saved.insert(
        "Hive".into(),
        Value::IntArray(fastnbt::IntArray::new(vec![pos.x, pos.y, pos.z])),
    );
    saved.insert("Wait".into(), Value::Int(wait));
    mob.set_data(RAID, &fastnbt::to_bytes(&saved).ok()?);
    Some(has_reached)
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
