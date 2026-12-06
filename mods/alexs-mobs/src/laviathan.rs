//! Laviathan from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:laviathan";
pub const PANIC: u64 = 64681;
pub const TEMPT: u64 = 64682;
pub const FIND_LIQUID: u64 = 64683;
pub const SWIM: u64 = 64684;
const FOOD: &str = "alexsmobs:laviathan_foodstuffs";
const BREED: &str = "alexsmobs:laviathan_breedables";
const HEIGHT: f64 = 2.4_f32 as f64;
const NORMAL_LOOT: &str = "alexsmobs:entities/laviathan";
const OBSIDIAN_LOOT: &str = "alexsmobs:entities/laviathan_obsidian";
const TACK: &str = "alexsmobs:straddle_helmet";
const SADDLE: &str = "alexsmobs:straddle_saddle";
const MASS_TRANSIT: &str = "alexsmobs:laviathan_four_passengers";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    obsidian: bool,
    head_gear: bool,
    body_gear: bool,
    chill: u16,
    conversion: u16,
    revenge: u16,
    last_hit: Option<i32>,
    attacker: Option<(i32, [u8; 16])>,
    destinations: [Option<[f64; 3]>; 3],
    tempt_cooldown: u8,
    previous_passengers: Vec<i32>,
    dismount_cooldown: u8,
    break_cooldown: u8,
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) else {
            return false;
        };
        m.set_state(mob, &b)
    }

    fn equip(&mut self, item: &str, adult: bool) -> bool {
        if !adult {
            return false;
        }
        let slot = match item {
            TACK => &mut self.head_gear,
            SADDLE => &mut self.body_gear,
            _ => return false,
        };
        !std::mem::replace(slot, true)
    }

    fn steerable(&self) -> bool {
        self.head_gear && self.body_gear
    }

    fn gear(&self) -> impl Iterator<Item = &'static str> {
        [(self.head_gear, TACK), (self.body_gear, SADDLE)]
            .into_iter()
            .filter_map(|(equipped, item)| equipped.then_some(item))
    }

    fn wet_tick(&mut self, water: bool) {
        if !self.obsidian && water {
            if self.conversion < 300 {
                self.conversion += 1;
            } else {
                self.obsidian = true;
            }
        }
    }

    fn armor(&self) -> f64 {
        if self.obsidian { 30. } else { 10. }
    }

    fn loot(&self) -> &'static str {
        if self.obsidian {
            OBSIDIAN_LOOT
        } else {
            NORMAL_LOOT
        }
    }

    fn chill_tick(&mut self, swimming: bool, roll: u64, duration: u64) {
        if self.chill > 0 {
            self.chill -= 1;
        } else if swimming && self.revenge == 0 && roll == 0 {
            self.chill = 100 + duration as u16;
        }
        self.revenge = self.revenge.saturating_sub(1);
    }

    fn reset_transient(&mut self) {
        self.conversion = 0;
        self.revenge = 0;
        self.last_hit = None;
        self.attacker = None;
        self.destinations = [None; 3];
        self.tempt_cooldown = 0;
        self.previous_passengers.clear();
        self.dismount_cooldown = 0;
        self.break_cooldown = 0;
    }

    fn detect_dismount(&mut self, passengers: &[i32], roll: u8) {
        if self
            .previous_passengers
            .iter()
            .any(|id| !passengers.contains(id))
        {
            self.dismount_cooldown = 40 + roll;
        }
        if self.previous_passengers.as_slice() != passengers {
            self.previous_passengers = passengers.to_vec();
        }
    }

    fn should_float(&self, controlled: bool) -> bool {
        !controlled && (self.chill > 0 || self.head_gear || self.dismount_cooldown > 0)
    }
}

fn pos([x, y, z]: [f64; 3]) -> Pos {
    Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    }
}
fn lava(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|f| matches!(f.as_str(), "minecraft:lava" | "minecraft:flowing_lava"))
}
fn liquid(world: World<'_>, p: Pos) -> bool {
    world.fluid_id(p).is_some_and(|f| {
        matches!(
            f.as_str(),
            "minecraft:lava"
                | "minecraft:flowing_lava"
                | "minecraft:water"
                | "minecraft:flowing_water"
        )
    })
}
fn air(world: World<'_>, p: Pos) -> bool {
    let mut state = [0];
    world.read(&[p], &mut state)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(state[0]))
            .is_some_and(|s| {
                matches!(
                    s.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
}

fn center(p: Pos) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ]
}

fn offset(p: Pos, x: i32, y: i32, z: i32) -> Pos {
    Pos {
        x: p.x + x,
        y: p.y + y,
        z: p.z + z,
    }
}

fn rand_offset(range: i32) -> i32 {
    random((2 * range + 1) as u64) as i32 - range
}

fn find_liquid(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    let mut target = None;
    for _ in 0..15 {
        let mut q = offset(p, rand_offset(7), 3, rand_offset(7));
        while q.y > 1 && air(world, q) {
            q.y -= 1;
        }
        if liquid(world, q) {
            target = Some(center(q));
        }
    }
    target
}

fn random_swim(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    for _ in 0..11 {
        let mut q = offset(p, rand_offset(16), rand_offset(5), rand_offset(16));
        if !liquid(world, q) {
            continue;
        }
        if random(3) == 0 {
            for _ in 0..384 {
                let up = offset(q, 0, 1, 0);
                if !liquid(world, up) {
                    break;
                }
                q = up;
            }
        }
        return Some(center(q));
    }
    None
}

fn fleeing_destination(world: World<'_>, p: Pos, attacker: [f64; 3]) -> Option<[f64; 3]> {
    let original = items::distance(center(p), attacker);
    let mut best = None;
    for _ in 0..10 {
        let q = offset(p, rand_offset(32), rand_offset(16), rand_offset(32));
        let distance = items::distance(center(q), attacker);
        if distance <= original
            || !(liquid(world, q)
                || (air(world, q) && world.block_solid(offset(q, 0, -1, 0)) == Some(true)))
        {
            continue;
        }
        if best.is_none_or(|(_, d)| distance > d) {
            best = Some((center(q), distance));
        }
    }
    best.map(|(at, _)| at)
}

fn panic_source(world: World<'_>, s: &State) -> Option<[f64; 3]> {
    if s.revenge == 0 {
        return None;
    }
    let (id, uuid) = s.attacker?;
    let m = mobs::require().ok()?;
    entities::require()
        .ok()?
        .with_entity(world, id, |e| {
            (m.uuid(e) == Some(uuid) && e.flags() & entities::ENTITY_ALIVE != 0)
                .then(|| e.view().map(|v| v.position))
                .flatten()
        })
        .flatten()
}

fn panic_herd(world: World<'_>, mob: Entity<'_>, s: &State, at: [f64; 3]) {
    let (Ok(es), Ok(m)) = (entities::require(), mobs::require()) else {
        return;
    };
    for id in es.entities_in(world, at.map(|v| v - 15.), at.map(|v| v + 15.), mob.id()) {
        es.with_entity(world, id, |other| {
            if m.kind(other) == Some(KIND) && other.flags() & entities::ENTITY_ALIVE != 0 {
                let mut herd = State::load(other);
                herd.attacker = s.attacker;
                herd.revenge = s.revenge;
                herd.chill = 0;
                herd.save(other);
            }
        });
    }
}

pub fn owns(key: u64) -> bool {
    matches!(key, PANIC | TEMPT | FIND_LIQUID | SWIM)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(m), Some(v)) = (mob_ai::require(), mobs::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    let p = pos(v.position);
    let wet = liquid(world, p);
    let ridden = !m.passengers(mob).is_empty();
    if key == TEMPT {
        if phase == goal_phase::STOP {
            ai.stop(mob);
            s.tempt_cooldown = 100;
            s.save(mob);
            return false;
        }
        if ridden || s.tempt_cooldown > 0 {
            return false;
        }
        let nearest = items::nearest(world, mob, 10., |player| {
            player.registry_id() == "minecraft:player"
                && m.game_mode(player) != Some(3)
                && [player.player_selected_slot(), Some(40)]
                    .into_iter()
                    .flatten()
                    .any(|slot| {
                        player
                            .player_inventory_item(slot)
                            .is_some_and(|id| items::tagged(FOOD, &id) || items::tagged(BREED, &id))
                    })
        });
        if phase == goal_phase::TICK
            && let Some((_, at)) = nearest
        {
            ai.look_at(mob, at);
            if items::distance(v.position, at) < 2.5 {
                ai.stop(mob);
            } else {
                ai.walk_to(mob, at, 1.1);
            }
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) && nearest.is_some();
    }
    let index = match key {
        PANIC => 0,
        FIND_LIQUID => 1,
        SWIM => 2,
        _ => return false,
    };
    match phase {
        goal_phase::CAN_START => {
            let at = match key {
                PANIC if !s.head_gear => {
                    panic_source(world, &s).and_then(|from| fleeing_destination(world, p, from))
                }
                FIND_LIQUID if !ridden && v.on_ground && !wet && random(30) == 0 => {
                    find_liquid(world, p)
                }
                SWIM if !ridden
                    && !s.head_gear
                    && !s.body_gear
                    && random(if wet { 22 } else { 44 }) == 0 =>
                {
                    random_swim(world, p)
                }
                _ => None,
            };
            if let Some(at) = at {
                s.destinations[index] = Some(at);
                s.save(mob);
                return true;
            }
        }
        goal_phase::CONTINUE => {
            return (key == PANIC || !ridden)
                && (key != PANIC || !s.head_gear)
                && (key != SWIM || (!s.head_gear && !s.body_gear))
                && (key != FIND_LIQUID || !wet)
                && s.destinations[index].is_some()
                && ai.navigating(mob);
        }
        goal_phase::START | goal_phase::TICK => {
            if (phase == goal_phase::START || key == FIND_LIQUID)
                && let Some(at) = s.destinations[index]
            {
                ai.walk_to(mob, at, 1.);
            }
        }
        goal_phase::STOP => {
            s.destinations[index] = None;
            s.save(mob);
            ai.stop(mob);
        }
        _ => {}
    }
    false
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let mut p = check.position;
    if !lava(world, p) {
        return false;
    }
    // IN_LAVA placement; the release requires air above the lava column.
    for _ in 0..384 {
        p.y += 1;
        if !lava(world, p) {
            return air(world, p);
        }
    }
    false
}

pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(
        damage,
        "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:lava"
            | "minecraft:hot_floor"
            | "minecraft:fall"
            | "minecraft:drown"
    )
}

fn death(world: World<'_>, mob: Entity<'_>) {
    let mut s = State::load(mob);
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, s.loot());
    }
    if let (Some(v), Ok(stacks)) = (mob.view(), stacks::require()) {
        for item in s.gear() {
            let stack = super::MobNbt::from([
                ("id".into(), fastnbt::Value::String(item.into())),
                ("count".into(), fastnbt::Value::Int(1)),
            ]);
            if let Ok(bytes) = fastnbt::to_bytes(&stack) {
                stacks.spawn(world, v.position, [0.; 3], &bytes);
            }
        }
    }
    s.head_gear = false;
    s.body_gear = false;
    s.save(mob);
}

fn tack_remainder(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut stack: super::MobNbt = fastnbt::from_bytes(bytes).ok()?;
    let fastnbt::Value::Int(count) = stack.get_mut("count")? else {
        return None;
    };
    match *count {
        1 => Some(Vec::new()),
        2.. => {
            *count -= 1;
            fastnbt::to_bytes(&stack).ok()
        }
        _ => None,
    }
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let held = click.stack.read();
    let item = held.as_deref().and_then(items::item).unwrap_or_default();
    if items::tagged(FOOD, &item) && m.health(mob).is_some_and(|(hp, max)| hp < max) {
        if !m.heal(mob, 10.) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        return UseResult::Success;
    }
    let Some(before) = m.state(mob) else {
        return UseResult::Pass;
    };
    let mut s = if before.is_empty() {
        State::default()
    } else if let Ok(state) = serde_json::from_slice(&before) {
        state
    } else {
        return UseResult::Fail;
    };
    let adult = !m.age(mob).is_some_and(|a| a < 0);
    if s.equip(&item, adult) {
        let committed = if click.creative {
            s.save(mob)
        } else {
            held.as_deref().is_some_and(|hand| {
                tack_remainder(hand)
                    .zip(serde_json::to_vec(&s).ok())
                    .is_some_and(|(remainder, after)| {
                        click.compare_hand_entity(hand, &remainder, &before, &after)
                    })
            })
        };
        return if committed {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    if items::tagged(BREED, &item) {
        return if m.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Pass
        };
    }
    if adult && s.body_gear && item != "minecraft:name_tag" {
        let riders = m.passengers(mob);
        if click.sneaking {
            if let Ok(es) = entities::require() {
                for id in riders {
                    es.with_entity(click.world, id, |e| e.stop_riding());
                }
            }
            return UseResult::Success;
        }
        let Some(v) = mob.view() else {
            return UseResult::Pass;
        };
        let eye = mob.eye_height().unwrap_or(2.04);
        if riders.len() < 4
            && !liquid(
                click.world,
                pos([v.position[0], v.position[1] + eye, v.position[2]]),
            )
        {
            if !configure_seats(m, mob) {
                return UseResult::Fail;
            }
            let Some(pv) = player.view() else {
                return UseResult::Fail;
            };
            let ray = rider_ray(
                pv.position,
                player.previous_position().unwrap_or(pv.position),
                player.eye_height().unwrap_or(1.62),
                pv.yaw,
                pv.pitch,
                v.position,
            );
            let occupied = riders
                .iter()
                .filter_map(|&id| m.stable_passenger_seat(mob, id));
            // The release picks blocks along the rider's look ray, not the
            // entity-interaction packet hit. A miss uses the ray endpoint.
            let Some(seat) = seat_from_ray(ray, v.position, v.yaw, occupied, |from, to| {
                click.world.outline(from, to).map(|hit| hit.location.0)
            }) else {
                return UseResult::Fail;
            };
            return if m.mount_stable_seat(mob, player, seat) {
                UseResult::Success
            } else {
                UseResult::Fail
            };
        }
    }
    UseResult::Pass
}

fn seat_offsets() -> [[f64; 3]; 4] {
    [(145_f64, 0.75), (-145., 0.75), (35., 0.95), (-35., 0.95)].map(|(angle, radius)| {
        let angle = angle.to_radians();
        [angle.sin() * radius, 2., -angle.cos() * radius]
    })
}

fn configure_seats(m: mobs::Mobs, mob: Entity<'_>) -> bool {
    m.configure_stable_seats(mob, &seat_offsets())
}

fn closest_open_seat(
    hit: [f64; 3],
    yaw: f32,
    occupied: impl IntoIterator<Item = usize>,
) -> Option<usize> {
    let mut taken = [false; 4];
    for index in occupied {
        if let Some(slot) = taken.get_mut(index) {
            *slot = true;
        }
    }
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let local = [
        hit[0] * cos + hit[2] * sin,
        hit[1],
        hit[2] * cos - hit[0] * sin,
    ];
    seat_offsets()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !taken[*i])
        .min_by(|(_, a), (_, b)| items::distance(*a, local).total_cmp(&items::distance(*b, local)))
        .map(|(i, _)| i)
}

fn rider_ray(
    position: [f64; 3],
    previous: [f64; 3],
    eye: f64,
    yaw: f32,
    pitch: f32,
    mob: [f64; 3],
) -> ([f64; 3], [f64; 3]) {
    let distance = items::distance(position, mob);
    let (yaw_sin, yaw_cos) = f64::from(yaw).to_radians().sin_cos();
    let (pitch_sin, pitch_cos) = f64::from(pitch).to_radians().sin_cos();
    let from = [previous[0], previous[1] + eye, previous[2]];
    let to = [
        from[0] - yaw_sin * pitch_cos * distance,
        from[1] - pitch_sin * distance,
        from[2] + yaw_cos * pitch_cos * distance,
    ];
    (from, to)
}

fn seat_from_ray(
    (from, to): ([f64; 3], [f64; 3]),
    mob: [f64; 3],
    yaw: f32,
    occupied: impl IntoIterator<Item = usize>,
    trace: impl FnOnce([f64; 3], [f64; 3]) -> Option<[f64; 3]>,
) -> Option<usize> {
    let hit = trace(from, to)?;
    closest_open_seat(std::array::from_fn(|i| hit[i] - mob[i]), yaw, occupied)
}

fn lowest_player_seat(players: impl IntoIterator<Item = (i32, Option<usize>)>) -> Option<i32> {
    players
        .into_iter()
        .filter_map(|(id, seat)| seat.filter(|&seat| seat < 4).map(|seat| (id, seat)))
        .min_by_key(|&(_, seat)| seat)
        .map(|(id, _)| id)
}

fn controlling_player(world: World<'_>, mob: Entity<'_>, passengers: &[i32]) -> Option<i32> {
    let (m, es) = (mobs::require().ok()?, entities::require().ok()?);
    lowest_player_seat(
        passengers
            .iter()
            .copied()
            .filter(|&id| {
                es.with_entity(world, id, |e| e.registry_id() == "minecraft:player") == Some(true)
            })
            .map(|id| (id, m.stable_passenger_seat(mob, id))),
    )
}

fn ridden_input(
    input: [f64; 3],
    pitch: f32,
    swimming: bool,
    depth: f64,
    height: f64,
    horizontal_collision: bool,
) -> [f64; 3] {
    if input[2] == 0. {
        return [0.; 3];
    }
    let difference = depth - height * 0.5;
    let y = if difference == 0. {
        -f64::from(pitch).to_radians().sin() * 0.1
    } else {
        difference.clamp(-0.15, 0.15)
    };
    let reverse = if input[2] < 0. { 0.5 } else { 1. };
    [
        input[0] * 0.25,
        y + if horizontal_collision { 0.4 } else { 0. },
        input[2] * if swimming { 0.75 } else { 0.25 } * reverse,
    ]
}

fn fluid_depth(world: World<'_>, position: [f64; 3]) -> f64 {
    let p = pos(position);
    let mut top = p.y;
    while top < p.y + 4 && liquid(world, Pos { y: top, ..p }) {
        top += 1;
    }
    (f64::from(top) - position[1]).max(0.)
}

pub fn travel(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    if !State::load(mob).steerable() {
        return None;
    }
    let (m, es, ai) = (
        mobs::require().ok()?,
        entities::require().ok()?,
        mob_ai::require().ok()?,
    );
    let v = mob.view()?;
    let (water, _, lava) = mob.water_contact().unwrap_or_default();
    let swimming = water || lava || liquid(world, pos(v.position));
    let height = mob.body().map_or(HEIGHT, |b| b.max[1] - b.min[1]);
    let rider = controlling_player(world, mob, &m.passengers(mob))?;
    es.with_entity(world, rider, |player| {
        if player.registry_id() != "minecraft:player" {
            return None;
        }
        let pv = player.view()?;
        let input = player.body()?.input;
        mob.change(&EntityChange {
            mask: entities::SET_YAW | entities::SET_BODY_YAW | entities::SET_HEAD_YAW,
            yaw: pv.yaw,
            body_yaw: pv.yaw,
            head_yaw: pv.head_yaw,
            ..Default::default()
        });
        mob.set_pitch(pv.pitch * 0.5);
        ai.stop(mob);
        ai.set_target(world, mob, None);
        Some(ridden_input(
            input,
            pv.pitch,
            swimming,
            fluid_depth(world, v.position),
            height,
            mob.horizontal_collision() == Some(true),
        ))
    })
    .flatten()
}

fn float_speed(depth: f64, height: f64) -> f64 {
    if depth >= height {
        0.12
    } else if depth >= height * 0.5 {
        0.08
    } else {
        0.
    }
}

fn chill_roll_bound(ridden: bool) -> u64 {
    if ridden { 200 } else { 2000 }
}

fn liquid_motion(motion: [f64; 3], ridden: bool, chilling: bool) -> [f64; 3] {
    let mut motion = motion.map(|d| d * if ridden { 0.5 } else { 0.9 });
    if !ridden && !chilling {
        motion[1] -= 0.01;
    }
    motion
}

fn break_bounds(min: [f64; 3], max: [f64; 3]) -> (Pos, Pos) {
    let mut min = pos(min.map(|v| v + 0.5));
    let mut max = pos(max.map(|v| v + 0.5));
    min.y -= 1;
    max.y = (max.y + 1).min(127);
    (min, max)
}

fn mass_transit_due(age: i32, passenger_count: usize) -> bool {
    age > 0 && age % 40 == 0 && passenger_count > 3
}

fn break_blocks(world: World<'_>, mob: Entity<'_>, s: &mut State, ridden: bool) {
    if s.break_cooldown > 0 {
        s.break_cooldown -= 1;
        return;
    }
    let (Ok(m), Ok(c), Ok(tags), Some(body), Some(v)) = (
        mobs::require(),
        content::require(),
        tags::require(),
        mob.body(),
        mob.view(),
    ) else {
        return;
    };
    if !ridden
        || m.boolean_gamerule(world, "minecraft:mob_griefing") != Some(true)
        || super::mob_nbt(mob)
            .is_some_and(|nbt| matches!(nbt.get("NoAI"), Some(fastnbt::Value::Byte(1))))
    {
        return;
    }
    let (min, max) = break_bounds(body.min, body.max);
    let mut motion = v.motion;
    let mut broke = false;
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                let p = Pos { x, y, z };
                let mut state = [0];
                if !world.read(&[p], &mut state) {
                    continue;
                }
                let Some(id) = c.describe_state(state[0]) else {
                    continue;
                };
                let id = id.split('[').next().unwrap_or(&id);
                // The release tag contains lily pads. The host exposes collision
                // rather than selection shapes; lily pads have a nonempty outline.
                if !matches!(
                    id,
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                ) && tags.contains("block", "alexsmobs:laviathan_breakables", id)
                    && world.fluid_id(p).as_deref() == Some("minecraft:empty")
                    && (id == "minecraft:lily_pad"
                        || world
                            .collision_shape(p)
                            .is_some_and(|shape| !shape.is_empty()))
                    && world.destroy(p, true)
                {
                    motion[0] *= 0.6_f32 as f64;
                    motion[2] *= 0.6_f32 as f64;
                    broke = true;
                }
            }
        }
    }
    if broke {
        s.break_cooldown = 10;
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    if mob.age() == Some(1) {
        s.reset_transient();
        if let Ok(g) = mob_ai::require_goal_control() {
            g.add(mob, native::LOOK_AROUND, 6, 1., "");
            g.add(mob, native::LOOK_AT_ENTITY, 7, 6., "minecraft:player");
        }
    }
    mob.set_step_height(1.3);
    if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(stamp)
    {
        s.last_hit = Some(stamp);
        s.revenge = 100 + random(150) as u16;
        s.chill = 0;
        s.attacker = entities::require().ok().and_then(|es| {
            es.with_entity(world, id, |attacker| {
                mobs::require().ok()?.uuid(attacker).map(|uuid| (id, uuid))
            })
            .flatten()
        });
        if s.attacker.is_some() {
            panic_herd(world, mob, &s, v.position);
        }
    }
    s.tempt_cooldown = s.tempt_cooldown.saturating_sub(1);
    let (water, _, in_lava) = mob.water_contact().unwrap_or_default();
    s.wet_tick(water);
    if let Ok(h) = mobs::require_health() {
        h.set_attribute(mob, "minecraft:armor", s.armor());
    }
    let p = pos(v.position);
    let swimming = water || in_lava || liquid(world, p);
    let passengers = mobs::require().map_or_else(|_| Vec::new(), |m| m.passengers(mob));
    // shortcut: there is no native passenger-removal callback. Detect a
    // disappeared rider on the next lifecycle tick.
    s.detect_dismount(&passengers, random(40) as u8);
    let ridden = !passengers.is_empty();
    if s.body_gear
        && mob.age() == Some(1)
        && let Ok(m) = mobs::require()
    {
        configure_seats(m, mob);
    }
    let controlled = s.steerable() && controlling_player(world, mob, &passengers).is_some();
    if mass_transit_due(mob.age().unwrap_or_default(), passengers.len())
        && let (Ok(m), Ok(es)) = (mobs::require(), entities::require())
    {
        for &id in &passengers {
            es.with_entity(world, id, |rider| {
                if rider.registry_id() == "minecraft:player" {
                    m.fire_criterion_trigger(rider, MASS_TRANSIT, "{}");
                }
            });
        }
    }
    s.chill_tick(swimming, random(chill_roll_bound(ridden)), random(500));
    if swimming {
        // shortcut: the ABI exposes fluid cells, not the actual fluid surface height.
        // Approximate depth using the contiguous column until a height query is available.
        let depth = fluid_depth(world, v.position);
        let height = mob.body().map_or(HEIGHT, |b| b.max[1] - b.min[1]);
        let mut motion = liquid_motion(v.motion, ridden, s.chill > 0 && depth <= height * 0.5);
        if s.should_float(controlled) {
            motion[1] = float_speed(depth, height);
        }
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(
            world,
            mob,
            if swimming { "swim" } else { "" },
            if s.obsidian { "obsidian" } else { "" },
        );
    }
    break_blocks(world, mob, &mut s, ridden);
    s.dismount_cooldown = s.dismount_cooldown.saturating_sub(1);
    s.save(mob);
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require()?.require_extension(MobsExtension::CriterionTriggers)?;
    content::require()?.require_extension(WorldExtension::Destroy)?;
    content::require()?.require_extension(WorldExtension::CollisionShape)?;
    content::require()?.require_extension(WorldExtension::FluidId)?;
    content::require()?.require_extension(WorldExtension::DescribeState)?;
    content::require()?.require_extension(WorldExtension::Outline)?;
    entities::require()?.require_extension(EntitiesExtension::PreviousPosition)?;
    entities::require()?.require_extension(EntitiesExtension::WaterContact)?;
    mobs::require()?.require_extension(MobsExtension::LogicalBreeding)?;
    mobs::require()?.require_extension(MobsExtension::PetsSeats)?;
    mobs::require()?.require_extension(MobsExtension::StableSeats)?;
    interaction::require()?
        .require_extension(interaction::InteractionExtension::HandEntityTransaction)?;
    stacks::require()?;
    mobs::require_health()?.require_attributes()?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_presentation()?;
    effects::require()?.require_mob_sounds()?;
    tags::require()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.register_criterion_trigger(reg, MASS_TRANSIT)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:strider",
            attributes: &[
                ("minecraft:max_health", 60.),
                ("minecraft:attack_damage", 1.),
                ("minecraft:armor", 10.),
                ("minecraft:movement_speed", 0.3_f32 as f64),
                ("minecraft:knockback_resistance", 1.),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [3.3, 2.4, 2.04], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "#minecraft:is_nether",
            category: SpawnCategory::Creature,
            weight: 15,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::InLava,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (PANIC, 0, goal_control::MOVE),
        (TEMPT, 3, goal_control::MOVE | goal_control::LOOK),
        (FIND_LIQUID, 4, goal_control::MOVE | goal_control::LOOK),
        (SWIM, 5, goal_control::MOVE),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls,
            },
        )?;
    }
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    m.add_breeding_goal(reg, KIND, 1, 1.)?;
    m.on_death(reg, KIND, death)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:laviathan_idle",
        "alexsmobs:laviathan_hurt",
        "alexsmobs:laviathan_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mass_transit_requires_four_riders_on_forty_tick_cadence() {
        assert!(!mass_transit_due(40, 3));
        assert!(!mass_transit_due(39, 4));
        assert!(!mass_transit_due(0, 4));
        assert!(mass_transit_due(40, 4));
        assert!(mass_transit_due(80, 4));
    }
    #[test]
    fn ridden_block_scan_rounds_and_caps_height() {
        let (min, max) = break_bounds([-1.5, 125.6, -0.6], [1.5, 129., 0.5]);
        assert_eq!((min.x, min.y, min.z), (-1, 125, -1));
        assert_eq!((max.x, max.y, max.z), (2, 127, 1));
    }
    #[test]
    fn riding_changes_liquid_drag_and_chill_frequency() {
        assert_eq!(chill_roll_bound(true), 200);
        assert_eq!(chill_roll_bound(false), 2000);
        assert_eq!(liquid_motion([1., 0., -1.], true, false), [0.5, 0., -0.5]);
        assert_eq!(
            liquid_motion([1., 0., -1.], false, false),
            [0.9, -0.01, -0.9]
        );
        assert_eq!(liquid_motion([0.; 3], false, true), [0.; 3]);
    }
    #[test]
    fn gear_requires_adults_and_both_pieces_to_steer() {
        let mut s = State::default();
        assert!(!s.equip(TACK, false));
        assert!(s.equip(SADDLE, true));
        assert!(!s.steerable());
        assert!(!s.equip(SADDLE, true));
        assert!(s.equip(TACK, true));
        assert!(s.steerable());
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.gear().collect::<Vec<_>>(), vec![TACK, SADDLE]);
        assert!(restored.steerable());
        assert!(!serde_json::from_str::<State>("{}").unwrap().steerable());
        assert_eq!(ridden_input([1., 0., 0.], 0., true, 1., 2., true), [0.; 3]);
        assert_eq!(
            ridden_input([1., 0., -1.], 0., true, 2., 2., false),
            [0.25, 0.15, -0.375]
        );
        assert_eq!(
            ridden_input([0., 0., 1.], 0., false, 0., 2., false),
            [0., -0.15, 0.25]
        );
        let collision = ridden_input([0., 0., 1.], 0., true, 0., 2., true);
        assert!((collision[1] - 0.25).abs() < 1e-9);
    }
    #[test]
    fn tack_debit_preserves_components_and_rejects_empty_stacks() {
        let mut stack = super::super::MobNbt::from([
            ("id".into(), fastnbt::Value::String(TACK.into())),
            ("count".into(), fastnbt::Value::Int(2)),
            (
                "components".into(),
                fastnbt::Value::Compound(std::collections::HashMap::from([(
                    "minecraft:custom_name".into(),
                    fastnbt::Value::String("test".into()),
                )])),
            ),
        ]);
        let original = fastnbt::to_bytes(&stack).unwrap();
        stack.insert("count".into(), fastnbt::Value::Int(1));
        let remaining = tack_remainder(&original).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<super::super::MobNbt>(&remaining).unwrap(),
            stack
        );
        assert_eq!(tack_remainder(&remaining), Some(Vec::new()));
        stack.insert("count".into(), fastnbt::Value::Int(0));
        assert_eq!(tack_remainder(&fastnbt::to_bytes(&stack).unwrap()), None);
        assert_eq!(tack_remainder(&[]), None);
    }
    #[test]
    fn nearest_vacant_seat_uses_release_geometry_and_yaw() {
        let seats = seat_offsets();
        assert!(seats[0][0] > 0. && seats[0][2] > 0.);
        assert!(seats[2][0] > 0. && seats[2][2] < 0.);
        for (i, seat) in seats.into_iter().enumerate() {
            assert_eq!(closest_open_seat(seat, 0., []), Some(i));
            let rotated = [-seat[2], seat[1], seat[0]];
            assert_eq!(closest_open_seat(rotated, 90., []), Some(i));
            assert_ne!(closest_open_seat(seat, 0., [i]), Some(i));
        }
        assert_eq!(closest_open_seat(seats[0], 0., [0, 1, 2, 3]), None);
        assert_eq!(
            rider_ray([0., 0., -3.], [0., 0., -4.], 1.62, 0., 0., [0.; 3]),
            ([0., 1.62, -4.], [0., 1.62, -1.])
        );
    }
    #[test]
    fn block_outline_hit_selects_seat_instead_of_packet_hit_or_endpoint() {
        let mob = [10., 64., 20.];
        let ray = ([10.5, 66., 17.], [10.5, 66., 21.]);
        assert_eq!(seat_from_ray(ray, mob, 0., [], |_, to| Some(to)), Some(0));
        assert_eq!(
            seat_from_ray(ray, mob, 0., [], |from, to| {
                assert_eq!((from, to), ray);
                Some([10.5, 66., 19.])
            }),
            Some(2)
        );
        assert_eq!(seat_from_ray(ray, mob, 0., [], |_, _| None), None);
    }
    #[test]
    fn lowest_occupied_player_seat_controls_independent_of_mount_order() {
        assert_eq!(
            lowest_player_seat([(7, Some(3)), (8, Some(1)), (9, Some(2))]),
            Some(8)
        );
        assert_eq!(lowest_player_seat([(7, Some(3)), (9, Some(2))]), Some(9));
        assert_eq!(lowest_player_seat([(7, None), (8, Some(4))]), None);
    }
    #[test]
    fn obsidian_conversion_accumulates_water_exposure_and_persists() {
        let mut state = State::default();
        for _ in 0..300 {
            state.wet_tick(true);
        }
        assert!(!state.obsidian);
        state.wet_tick(false);
        assert_eq!((state.armor(), state.loot()), (10., NORMAL_LOOT));
        state.wet_tick(true);
        assert_eq!((state.armor(), state.loot()), (30., OBSIDIAN_LOOT));
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        assert!(restored.obsidian);
    }
    #[test]
    fn chill_and_floating_boundaries() {
        let mut state = State::default();
        state.chill_tick(true, 0, 499);
        assert_eq!(state.chill, 599);
        state.chill_tick(true, 0, 0);
        assert_eq!(state.chill, 598);
        state.chill = 0;
        state.revenge = 1;
        state.chill_tick(true, 0, 0);
        assert_eq!(state.chill, 0);
        assert_eq!(state.revenge, 0);
        assert_eq!(float_speed(0.9, 2.4), 0.);
        assert_eq!(float_speed(1.2, 2.4), 0.08);
        assert_eq!(float_speed(2.4, 2.4), 0.12);
    }

    #[test]
    fn dismount_float_cooldown_and_unsaved_fields_reset() {
        let mut s = State::default();
        s.detect_dismount(&[10, 11], 0);
        assert!(!s.should_float(false));
        s.detect_dismount(&[11, 12], 39);
        assert_eq!(s.dismount_cooldown, 79);
        assert!(s.should_float(false));
        assert!(!s.should_float(true));
        s.chill = 100;
        s.conversion = 299;
        s.head_gear = true;
        s.reset_transient();
        assert_eq!(s.conversion, 0);
        assert_eq!(s.dismount_cooldown, 0);
        assert_eq!(s.chill, 100);
        assert!(s.head_gear);
    }
}
