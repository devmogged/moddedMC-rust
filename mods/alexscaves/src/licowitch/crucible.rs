//! The 2.0.2 Licowitch's idle Conversion Crucible routine.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, containers,
    content::{ContentEvent, EntitySnapshot, LOADED, World},
    effects::{self, SOUND_BLOCKS},
    entities::{self, ENTITY_ALIVE, Entity},
    equipment,
    mob_ai::{self, Goal, StatefulGoal, goal_control},
    player_transactions::BlockEntityEdit,
    stacks, world_points,
};

use super::{body, relocation};
use crate::{CONTENT, abyssal_altar::Nbt, licowitch};

mod conversion;

pub(crate) use conversion::{TREAT, use_block, use_treat};

const ID: &str = crate::release_machine_owners::CONVERSION_CRUCIBLE[0];
const ESSENCE: &str = "alexscaves:licowitch_radiant_essence";
const REMEMBERED: &str = "alexscaves:licowitch_crucible";
const MODE: &str = "WitchModeDuration";
const LEVEL: &str = "FilledLevel";
const BIOME: &str = "ConvertingToBiome";
const WANT: &str = "WantStack";
const SPLASH: &str = "SplashTimer";
const MAX_FILL: i32 = 6;
const LEASE: i32 = 10;

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    if !world_points::require().is_ok_and(|points| points.require_loaded_block_matching().is_ok())
        || containers::require_ground_block_entity_insert().is_err()
    {
        // Older runtimes can load existing Crucible blocks but cannot search
        // loaded positions or charge a real item into their owned entity.
        return Ok(());
    }
    conversion::register(reg)?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<Cook>(
            reg,
            &Goal {
                kind: licowitch::ID,
                key: 0x6c69_636f_6372_7563,
                priority: 2,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
            },
        )
}

fn number(nbt: &Nbt, key: &str) -> i32 {
    match nbt.get(key) {
        Some(Value::Int(value)) => *value,
        _ => 0,
    }
}

fn available(nbt: &Nbt) -> bool {
    number(nbt, MODE) > 0 || (!nbt.contains_key(BIOME) && number(nbt, LEVEL) == 0)
}

fn snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Nbt)> {
    let snap = world.entity_snapshot(pos)?;
    if CONTENT.get()?.state(ID)? != snap.state {
        return None;
    }
    let nbt = fastnbt::from_bytes(&snap.nbt).ok()?;
    Some((snap, nbt))
}

fn cue(world: World<'_>, pos: Pos) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(
            world,
            center(pos),
            "alexscaves:conversion_crucible_add",
            SOUND_BLOCKS,
            1.,
            1.,
        );
    }
}

fn essence() -> Nbt {
    Nbt::from([
        ("id".into(), Value::String(ESSENCE.into())),
        ("count".into(), Value::Int(1)),
    ])
}

fn refresh(world: World<'_>, pos: Pos) -> Option<bool> {
    let (before, mut nbt) = snapshot(world, pos)?;
    if !available(&nbt) {
        return None;
    }
    let first = number(&nbt, MODE) <= 0;
    if first {
        nbt.insert(WANT.into(), Value::Compound(essence()));
        nbt.insert(LEVEL.into(), Value::Int(0));
    }
    nbt.insert(MODE.into(), Value::Int(LEASE));
    let replacement = fastnbt::to_bytes(&nbt).ok()?;
    world.compare_entity(pos, &before, &replacement).then(|| {
        watch(world, pos);
        if first {
            cue(world, pos);
        }
        first
    })
}

// Only active bowls are visited. Restored active bowls rejoin on their real
// chunk-load event before a caster has to renew them. Both ground and bowl
// writes belong to the existing owned serial content tick, not the mob's AI.
type DueByDimension = HashMap<&'static str, HashSet<Pos>>;
static DUE: Mutex<Option<DueByDimension>> = Mutex::new(None);
static HAS_DUE: AtomicBool = AtomicBool::new(false);

fn watch(world: World<'_>, pos: Pos) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let mut worlds = DUE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    worlds
        .get_or_insert_with(HashMap::new)
        .entry(dimension)
        .or_default()
        .insert(pos);
    HAS_DUE.store(true, Ordering::Release);
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    if !events.is_empty()
        && let Some(state) = CONTENT.get().and_then(|content| content.state(ID))
    {
        for event in events
            .iter()
            .filter(|event| event.reason == LOADED && event.state == state)
        {
            if snapshot(world, event.position)
                .is_some_and(|(_, nbt)| number(&nbt, MODE) > 0 || conversion::is_active(&nbt))
            {
                watch(world, event.position);
            }
        }
    }
    if !HAS_DUE.load(Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let due = {
        let mut worlds = DUE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(worlds) = worlds.as_mut() else {
            return;
        };
        let due = worlds.remove(dimension);
        HAS_DUE.store(!worlds.is_empty(), Ordering::Release);
        due
    };
    for pos in due.into_iter().flatten() {
        step(world, pos);
    }
}

fn step(world: World<'_>, pos: Pos) {
    let Some((before, mut nbt)) = snapshot(world, pos) else {
        return;
    };
    let remaining = number(&nbt, MODE);
    if remaining <= 0 {
        conversion::step(world, pos, &before, nbt);
        return;
    }
    if remaining == 1 {
        for key in [MODE, WANT, BIOME, "BiomeColor", "DisplayStack", SPLASH] {
            nbt.remove(key);
        }
        nbt.insert(LEVEL.into(), Value::Int(0));
    } else {
        nbt.insert(MODE.into(), Value::Int(remaining - 1));
        let splash = number(&nbt, SPLASH);
        if splash > 0 {
            nbt.insert(SPLASH.into(), Value::Int(splash - 1));
        }
    }
    let checked_items = world.game_time().is_some_and(|now| now.rem_euclid(5) == 0);
    if remaining > 1 && checked_items && consume_one(world, pos, &before, &nbt) {
        cue(world, pos);
    } else if let Ok(after) = fastnbt::to_bytes(&nbt) {
        world.compare_entity(pos, &before, &after);
    }
    if remaining > 1 {
        watch(world, pos);
    }
}

fn consume_one(world: World<'_>, pos: Pos, before: &EntitySnapshot, nbt: &Nbt) -> bool {
    let (Ok(stacks), Ok(actors), Ok(tx)) = (
        stacks::require(),
        entities::require(),
        containers::require_ground_block_entity_insert(),
    ) else {
        return false;
    };
    let mut nbt = nbt.clone();
    let level = number(&nbt, LEVEL).clamp(0, MAX_FILL - 1) + 1;
    nbt.insert(LEVEL.into(), Value::Int(level));
    nbt.insert(SPLASH.into(), Value::Int(10));
    let Ok(after) = fastnbt::to_bytes(&nbt) else {
        return false;
    };
    ground_items(world, pos).into_iter().any(|id| {
        actors.with_entity(world, id, |item| {
            let Some(raw) = stacks.entity_stack(item) else {
                return false;
            };
            if !is_essence(&raw) {
                return false;
            }
            tx.compare(
                world,
                item,
                &raw,
                1,
                BlockEntityEdit {
                    position: pos,
                    expected: before,
                    replacement: &after,
                },
            )
        }) == Some(true)
    })
}

fn ground_items(world: World<'_>, pos: Pos) -> Vec<i32> {
    let Ok(ground) = stacks::require_ground_entities() else {
        return Vec::new();
    };
    let [x, y, z] = [pos.x, pos.y, pos.z].map(f64::from);
    // The original uses the inside of the bowl plus the 4/16 layer above its rim.
    let boxes = [
        (
            [x + 3. / 16., y + 2. / 16., z + 3. / 16.],
            [x + 13. / 16., y + 1., z + 13. / 16.],
        ),
        ([x, y + 1., z], [x + 1., y + 20. / 16., z + 1.]),
    ];
    let mut seen = HashSet::new();
    boxes
        .into_iter()
        .flat_map(|(min, max)| ground.query(world, min, max, false))
        .filter(|&id| seen.insert(id))
        .collect()
}

fn is_essence(raw: &[u8]) -> bool {
    fastnbt::from_bytes::<Nbt>(raw).is_ok_and(|nbt| {
        nbt.get("id")
            .is_some_and(|id| matches!(id, Value::String(name) if name == ESSENCE))
    })
}

#[derive(Default)]
struct Cook {
    retries: Option<i32>,
    target: Option<Pos>,
    near_ticks: u16,
    windup: Option<i32>,
    delay: i32,
    dropped: Option<i32>,
    reach_in: i32,
}

impl StatefulGoal for Cook {
    fn can_start(&mut self, world: World<'_>, witch: Entity<'_>) -> bool {
        if !idle(world, witch) {
            return false;
        }
        let remaining = self.retries.get_or_insert(10);
        *remaining -= 1;
        if *remaining > 0 {
            return false;
        }
        let Some(jitter) = witch.combat_random_int(200) else {
            return false;
        };
        *remaining = 350 + jitter;
        let remembered = recall(witch);
        let target = remembered.filter(|&pos| available_at(world, pos));
        let target = if target.is_some() {
            *remaining = 10;
            target
        } else {
            if remembered.is_some() {
                witch.set_opaque_data(REMEMBERED, &[]);
            }
            witch
                .view()
                .and_then(|view| closest(world, feet(view.position)))
        };
        let Some(target) = target.filter(|_| witch.combat_random_int(4) == Some(0)) else {
            return false;
        };
        self.target = Some(target);
        remember(witch, target);
        true
    }

    fn should_continue(&mut self, world: World<'_>, witch: Entity<'_>) -> bool {
        idle(world, witch)
            && self.near_ticks < 300
            && self.target.is_some_and(|pos| available_at(world, pos))
    }

    fn start(&mut self, _world: World<'_>, _witch: Entity<'_>) {
        self.reach_in = 0;
    }

    fn tick(&mut self, world: World<'_>, witch: Entity<'_>) {
        self.delay = (self.delay - 1).max(0);
        let (Some(pos), Some(view), Ok(ai)) = (self.target, witch.view(), mob_ai::require()) else {
            return;
        };
        self.reach_in = (self.reach_in - 1).max(0);
        if self.reach_in == 0
            && let Some(jitter) = witch.combat_random_int(40)
        {
            self.reach_in = 100 + jitter;
            if relocation::cooldown(witch) == 0
                && !body::bowl_jump_pending(world, witch)
                && !relocation::can_reach(witch, ai, [pos.x, pos.y, pos.z].map(f64::from))
                && let Some(at) = witch
                    .combat_random_int(4)
                    .and_then(|side| relocation::bowl_landing(pos, side))
                && body::start_bowl_jump(world, witch, at)
            {
                self.windup = None;
                return;
            }
        }
        if body::bowl_jump_pending(world, witch) {
            return;
        }
        let at = center(pos);
        // The released cooking goal measures horizontal distance to the bowl,
        // not three-dimensional squared distance against linear thresholds.
        let distance = horizontal_distance(at, view.position);
        if distance < 8. {
            let mut gaze = at;
            gaze[1] += 1.0 - (f64::from(self.near_ticks) * 0.2).sin() * 0.2;
            ai.look_at(witch, gaze);
        }
        if distance > 2.5 {
            self.windup = None;
            ai.walk_to(witch, [at[0], f64::from(pos.y), at[2]], 1.);
            return;
        }
        ai.stop(witch);
        ai.strafe(witch, if distance < 1.25 { 0.1 } else { 0. }, 0.);
        let Some(eye) = witch.eye_height() else {
            return;
        };
        let shown = world
            .clip_colliders(
                [view.position[0], view.position[1] + eye, view.position[2]],
                at,
            )
            .is_some_and(|hit| !hit.hit || hit.block == pos);
        if !shown {
            self.windup = None;
            return;
        }
        let Some(active_now) = refresh(world, pos) else {
            return;
        };
        self.near_ticks += 1;
        if active_now {
            self.windup = None;
            self.delay = 5;
            return;
        }
        let (0, Some(age)) = (self.delay, witch.age()) else {
            return;
        };
        match self.windup {
            None => {
                if let Ok(equipment) = equipment::require() {
                    equipment.swing_living_arm(witch, true);
                }
                self.windup = Some(age);
            }
            Some(start) if age.saturating_sub(start) >= 4 => {
                self.windup = None;
                self.delay = 50;
                self.remove_throw(world);
                self.dropped = toss(world, witch, pos);
            }
            Some(_) => {}
        }
    }

    fn stop(&mut self, world: World<'_>, witch: Entity<'_>) {
        self.remove_throw(world);
        self.target = None;
        self.near_ticks = 0;
        self.delay = 0;
        self.windup = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(witch);
        }
    }
}

impl Cook {
    fn remove_throw(&mut self, world: World<'_>) {
        let (Some(id), Ok(actors), Ok(stacks), Ok(ground)) = (
            self.dropped.take(),
            entities::require(),
            stacks::require(),
            stacks::require_ground_entities(),
        ) else {
            return;
        };
        actors.with_entity(world, id, |item| {
            if let Some(raw) = stacks.entity_stack(item)
                && is_essence(&raw)
            {
                // The rest of any merged stack belongs to the world, not this cast.
                ground.take_items(item, &raw, 1, false);
            }
        });
    }
}

fn idle(world: World<'_>, witch: Entity<'_>) -> bool {
    if witch.flags() & ENTITY_ALIVE == 0 {
        return false;
    }
    let (Ok(ai), Ok(actors)) = (mob_ai::require(), entities::require()) else {
        return false;
    };
    ai.target(witch).is_none_or(|id| {
        actors.with_entity(world, id, |target| target.flags() & ENTITY_ALIVE == 0) != Some(false)
    })
}

fn available_at(world: World<'_>, pos: Pos) -> bool {
    snapshot(world, pos).is_some_and(|(_, nbt)| available(&nbt))
}

fn closest(world: World<'_>, from: Pos) -> Option<Pos> {
    let state = CONTENT.get()?.state(ID)?;
    let hits =
        world_points::require()
            .ok()?
            .match_loaded_blocks(world, from, 32, &[state], 1024)?;
    hits.into_iter()
        .filter(|hit| available_at(world, hit.pos))
        .min_by_key(|hit| {
            (
                cell_distance(hit.pos, from),
                hit.pos.x,
                hit.pos.y,
                hit.pos.z,
            )
        })
        .map(|hit| hit.pos)
}

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5)
}

fn feet(at: [f64; 3]) -> Pos {
    Pos {
        x: at[0].floor() as i32,
        y: at[1].floor() as i32,
        z: at[2].floor() as i32,
    }
}

fn horizontal_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn cell_distance(a: Pos, b: Pos) -> u64 {
    u64::from(a.x.abs_diff(b.x)).pow(2)
        + u64::from(a.y.abs_diff(b.y)).pow(2)
        + u64::from(a.z.abs_diff(b.z)).pow(2)
}

fn recall(witch: Entity<'_>) -> Option<Pos> {
    let memory = witch.opaque_data(REMEMBERED)?;
    let [x, y, z]: [[u8; 4]; 3] = [
        memory.get(0..4)?.try_into().ok()?,
        memory.get(4..8)?.try_into().ok()?,
        memory.get(8..12)?.try_into().ok()?,
    ];
    (memory.len() == 12).then(|| Pos {
        x: i32::from_le_bytes(x),
        y: i32::from_le_bytes(y),
        z: i32::from_le_bytes(z),
    })
}

fn remember(witch: Entity<'_>, pos: Pos) {
    let bytes: [u8; 12] =
        std::array::from_fn(|i| [pos.x, pos.y, pos.z][i / 4].to_le_bytes()[i % 4]);
    witch.set_opaque_data(REMEMBERED, &bytes);
}

fn toss(world: World<'_>, witch: Entity<'_>, pos: Pos) -> Option<i32> {
    let view = witch.view()?;
    let angle = -f64::from(view.body_yaw).to_radians();
    let (sin, cos) = angle.sin_cos();
    let side = if witch.is_right_handed().unwrap_or(true) {
        -0.25
    } else {
        0.25
    };
    let forward = f64::from(0.45_f32);
    let offset = [
        side * cos + forward * sin,
        f64::from(1.45_f32),
        forward * cos - side * sin,
    ];
    let from = std::array::from_fn(|i| view.position[i] + offset[i]);
    let motion = ingredient_motion(pos, from)?;
    let data = fastnbt::to_bytes(&essence()).ok()?;
    stacks::require().ok()?.spawn(world, from, motion, &data)
}

// The held approach and the projected ingredient share the real block
// coordinate, but the release aims the throw at its three-axis center.
fn ingredient_motion(pos: Pos, from: [f64; 3]) -> Option<[f64; 3]> {
    let at = center(pos);
    let diff: [f64; 3] = std::array::from_fn(|i| at[i] - from[i]);
    let len = (diff[0].powi(2) + diff[1].powi(2) + diff[2].powi(2)).sqrt();
    if len == 0. {
        return None;
    }
    let speed = f64::from(0.13_f32);
    Some([
        diff[0] / len * speed,
        diff[1] / len * speed + f64::from(0.4_f32),
        diff[2] / len * speed,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooking_ranges_are_linear_and_ignore_vertical_offset() {
        let origin = [18.5, 150.5, 0.5];
        assert_eq!(horizontal_distance(origin, [16.0, 150.0, 0.5]), 2.5);
        assert_eq!(horizontal_distance(origin, [17.25, 160.0, 0.5]), 1.25);
        assert_eq!(horizontal_distance(origin, [18.5, 140.0, 8.5]), 8.0);
        assert_eq!(horizontal_distance(origin, [15.5, 150.0, 4.5]), 5.0);
        assert!(horizontal_distance(origin, [15.999, 150.0, 0.5]) > 2.5);
        assert!(horizontal_distance(origin, [16.001, 150.0, 0.5]) < 2.5);
    }

    #[test]
    fn ingredient_aims_at_the_three_axis_center_with_released_coefficients() {
        let bowl = Pos { x: 18, y: 150, z: 0 };
        let speed = f64::from(0.13_f32);
        let boost = f64::from(0.4_f32);
        assert_eq!(
            ingredient_motion(bowl, [16.5, 150.5, 0.5]),
            Some([speed, boost, 0.])
        );
        assert_eq!(
            ingredient_motion(bowl, [18.5, 149.5, 0.5]),
            Some([0., boost + speed, 0.])
        );
        assert_eq!(ingredient_motion(bowl, [18.5, 150.5, 0.5]), None);
    }
}
