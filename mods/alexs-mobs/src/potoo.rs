//! Potoo from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:potoo";
const LURE: super::release_diets::Tempt = super::release_diets::Tempt::POTOO.calm();
pub const TEMPT: u64 = 0x504f_5401;
pub const PERCH: u64 = 0x504f_5402;
pub const MELEE: u64 = 0x504f_5403;
pub const IDLE: u64 = 0x504f_5404;
const FOOD: &str = crate::release_diets::food::POTOO;
const PERCHES: &str = "alexsmobs:potoo_perches";
const GLOVE: &str = "alexsmobs:falconry_glove";
const SIDES: [[i32; 2]; 4] = [[0, -1], [0, 1], [-1, 0], [1, 0]];

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
struct Perch {
    block: [i32; 3],
    side: usize,
}
impl Perch {
    fn pos(self) -> Pos {
        let [x, y, z] = self.block;
        Pos { x, y, z }
    }
    fn at(self) -> [f64; 3] {
        let [dx, dz] = SIDES[self.side % 4];
        [
            self.block[0] as f64 + 0.5 + dx as f64 * 0.35,
            self.block[1] as f64 + 1.,
            self.block[2] as f64 + 0.5 + dz as f64 * 0.35,
        ]
    }
    fn approach(self, position: [f64; 3], flying: bool) -> [f64; 3] {
        let mut at = center(self.pos());
        let close = (position[0] - at[0]).powi(2) + (position[2] - at[2]).powi(2) < 1.;
        at[1] += if close || !flying { 1. } else { 2. };
        at
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct State {
    flying: bool,
    flight_ticks: u16,
    perching: bool,
    sleeping: bool,
    perch: Option<Perch>,
    perch_ticks: u32,
    perch_cooldown: u16,
    search_cooldown: u16,
    path_cooldown: u8,
    tempt_cooldown: u8,
    destination: Option<[f64; 3]>,
    bite: u8,
    mouth: u8,
    mouth_progress: u8,
    since_call: u32,
    brightness: [u8; 11],
    light_index: usize,
}
impl Default for State {
    fn default() -> Self {
        Self {
            flying: false,
            flight_ticks: 0,
            perching: false,
            sleeping: false,
            perch: None,
            perch_ticks: 0,
            perch_cooldown: 100,
            search_cooldown: 0,
            path_cooldown: 0,
            tempt_cooldown: 0,
            destination: None,
            bite: 0,
            mouth: 0,
            mouth_progress: 0,
            since_call: 0,
            brightness: [15; 11],
            light_index: 0,
        }
    }
}
impl State {
    fn load(e: Entity<'_>) -> Self {
        crate::load_mob_state_cached(e)
    }
    fn save(&self, e: Entity<'_>) {
        crate::save_mob_state_cached(e, self);
    }
    fn fly(&mut self, m: mobs::Mobs, e: Entity<'_>, enabled: bool) {
        self.flying = enabled && m.age(e).unwrap_or(0) >= 0;
        m.set_no_gravity(e, self.flying);
        if !self.flying {
            self.flight_ticks = 0;
        }
    }
    fn open(&mut self, duration: u8) {
        self.mouth = duration;
        self.since_call = 0;
    }
    fn advance_mouth(&mut self) {
        self.mouth_progress = if self.mouth > 0 {
            (self.mouth_progress + 1).min(5)
        } else {
            self.mouth_progress.saturating_sub(1)
        };
        self.mouth = self.mouth.saturating_sub(1);
        self.since_call = self.since_call.saturating_add(1);
    }
    fn delayed_light(&mut self, light: u8) -> u8 {
        self.light_index = (self.light_index + 1) % self.brightness.len();
        let delayed = self.brightness[self.light_index];
        self.brightness[self.light_index] = light;
        delayed
    }
    fn leave_perch(&mut self, roll: u64) {
        self.perching = false;
        self.sleeping = false;
        self.perch_cooldown = 120 + (roll % 1200) as u16;
    }
    fn stop_temptation(&mut self) {
        self.tempt_cooldown = 100;
    }

    fn temptation_ready(&self) -> bool {
        self.tempt_cooldown == 0
    }

    fn advance_temptation(&mut self) {
        // shortcut: lifecycle ticks approximate vanilla's reduced selector delay.
        self.tempt_cooldown = self.tempt_cooldown.saturating_sub(1);
    }
}
fn call_due(light: u8, elapsed: u32, roll: u64) -> bool {
    if light == 0 {
        elapsed > 40
    } else {
        light < 7 && elapsed > 300 && elapsed.is_multiple_of(300) && roll == 0
    }
}
fn day(world: World<'_>) -> bool {
    world
        .day_time()
        .is_some_and(|t| !t.fixed_time && t.ticks.rem_euclid(24000) < 12000)
}
fn pos(at: [f64; 3]) -> Pos {
    Pos::from_coords(at)
}
fn wander_radial_start(sampled: [f64; 3]) -> Pos {
    Pos {
        x: sampled[0] as i32,
        y: sampled[1] as i32,
        z: sampled[2] as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    p.center()
}
fn block(world: World<'_>, p: Pos) -> Option<String> {
    let mut out = [content::UNLOADED_STATE];
    if !world.read(&[p], &mut out) || out[0] == content::UNLOADED_STATE {
        return None;
    }
    Some(
        content::require()
            .ok()?
            .describe_state(out[0])?
            .split('[')
            .next()?
            .to_owned(),
    )
}
fn tagged(world: World<'_>, p: Pos, tag: &str) -> bool {
    block(world, p).is_some_and(|id| tags::require().is_ok_and(|t| t.contains("block", tag, &id)))
}
fn air(world: World<'_>, p: Pos) -> bool {
    block(world, p).is_some_and(|id| {
        matches!(
            id.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    })
}
fn valid_perch(world: World<'_>, perch: Perch) -> bool {
    let p = perch.pos();
    let [dx, dz] = SIDES[perch.side % 4];
    let side = Pos {
        x: p.x + dx,
        z: p.z + dz,
        ..p
    };
    tagged(world, p, PERCHES)
        && world.block_solid(Pos { y: p.y + 1, ..p }) == Some(false)
        && world.block_solid(side) == Some(false)
        && !tagged(world, side, PERCHES)
}
fn find_perch(world: World<'_>, at: [f64; 3]) -> Option<Perch> {
    let p = pos(at);
    let below = [p.x, p.y - 1, p.z];
    for side in 0..4 {
        let perch = Perch { block: below, side };
        if valid_perch(world, perch) {
            return Some(perch);
        }
    }
    for _ in 0..15 {
        let mut p = Pos {
            x: p.x + random(14) as i32 - 7,
            y: p.y + 3,
            z: p.z + random(14) as i32 - 7,
        };
        while p.y > -64 && air(world, p) {
            p.y -= 1;
        }
        let perch = Perch {
            block: [p.x, p.y, p.z],
            side: random(3) as usize,
        };
        if valid_perch(world, perch) {
            return Some(perch);
        }
    }
    None
}
fn ground(world: World<'_>, mut p: Pos) -> Option<Pos> {
    while p.y < 320 && world.fluid_id(p)?.as_str() != "minecraft:empty" {
        p.y += 1;
    }
    while p.y > -64 && !world.block_solid(p)? && world.fluid_id(p)?.as_str() == "minecraft:empty" {
        p.y -= 1;
    }
    Some(p)
}
fn visible(world: World<'_>, e: Entity<'_>, at: [f64; 3]) -> bool {
    let Some(v) = e.view() else {
        return false;
    };
    let mut eye = v.position;
    eye[1] += e.eye_height().unwrap_or(0.68);
    world
        .raycast(eye, at, Some(e.id()))
        .is_some_and(|(hit, _)| hit.is_none())
}
fn idle_destination(world: World<'_>, e: Entity<'_>, s: &State) -> Option<[f64; 3]> {
    let v = e.view()?;
    let p = pos(v.position);
    let current = ground(world, p)?;
    let over_water = current.y <= -64
        || world.fluid_id(current)?.as_str() != "minecraft:empty"
        || block(world, current).as_deref() == Some("minecraft:vine");
    if s.flight_ticks >= 200 && !over_water {
        let at = center(Pos {
            y: current.y + 1,
            ..current
        });
        return visible(world, e, at).then_some(at);
    }
    let radius = (5 + random(5)) as f64;
    let angle = f64::from(v.body_yaw).to_radians() + 3.15 + random(2001) as f64 / 1000. - 1.;
    let g = ground(
        world,
        wander_radial_start([
            v.position[0] - radius * angle.sin(),
            v.position[1],
            v.position[2] + radius * angle.cos(),
        ]),
    )?;
    let height = if tagged(world, g, "minecraft:leaves") {
        1 + random(3)
    } else {
        5 + random(5)
    };
    let at = center(Pos {
        y: g.y + height as i32,
        ..g
    });
    (items::distance(v.position, at) > 1. && visible(world, e, at)).then_some(at)
}
fn steering(
    position: [f64; 3],
    velocity: [f64; 3],
    at: [f64; 3],
    speed: f64,
    movement: f64,
) -> [f64; 3] {
    let d = items::distance(position, at);
    if d < (0.6 + 0.8 + 0.6) / 3. {
        return velocity.map(|x| x * 0.5);
    }
    let mut motion =
        std::array::from_fn(|i| velocity[i] + (at[i] - position[i]) * speed * 0.03 / d);
    motion[1] += movement * 0.36 * (at[1] - position[1]).clamp(-1., 1.);
    motion
}
fn steer(e: Entity<'_>, at: [f64; 3], speed: f64) {
    let Some(v) = e.view() else {
        return;
    };
    let motion = steering(
        v.position,
        v.motion,
        at,
        speed,
        e.attribute_value("minecraft:movement_speed").unwrap_or(0.2),
    );
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    e.change(&abi::EntityChange {
        mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}
fn perch_slide_motion(
    position: [f64; 3],
    velocity: [f64; 3],
    perch: Perch,
    recovery_bottom: Option<f64>,
) -> [f64; 3] {
    let at = perch.at();
    let d = items::distance(position, at);
    let factor = if d > 1. { 0.25 / d } else { 0.1 };
    let mut motion = std::array::from_fn(|i| velocity[i] + (at[i] - position[i]) * factor);
    if recovery_bottom.is_some_and(|bottom| bottom < f64::from(perch.block[1] as f32 + 1.2)) {
        motion[1] += f64::from(0.2_f32);
    }
    motion
}
fn slide(e: Entity<'_>, perch: Perch, recovering: bool) {
    let Some(v) = e.view() else {
        return;
    };
    let recovery_bottom = recovering.then(|| e.body().map_or(v.position[1], |b| b.min[1]));
    let motion = perch_slide_motion(v.position, v.motion, perch, recovery_bottom);
    let p = center(perch.pos());
    let yaw = -(p[0] - v.position[0])
        .atan2(p[2] - v.position[2])
        .to_degrees() as f32;
    e.change(&abi::EntityChange {
        mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_BODY_YAW | abi::SET_HEAD_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..Default::default()
    });
}
fn holding(e: Entity<'_>, accept: impl Fn(&str) -> bool) -> bool {
    [e.player_selected_slot(), Some(40)]
        .into_iter()
        .flatten()
        .any(|slot| e.player_inventory_item(slot).is_some_and(|id| accept(&id)))
}
fn live(e: Entity<'_>) -> bool {
    e.flags() & entities::ENTITY_ALIVE != 0
}
fn prey(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let (Ok(ai), Ok(es), Ok(m)) = (mob_ai::require(), entities::require(), mobs::require()) else {
        return None;
    };
    ai.target(mob).filter(|&id| {
        es.with_entity(world, id, |e| live(e) && m.kind(e) == Some("alexsmobs:fly"))
            .unwrap_or(false)
    })
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    let below = Pos { y: p.y - 1, ..p };
    world.raw_brightness(p, 0).is_some_and(|light| light > 8)
        && world.fluid_id(p).as_deref() == Some("minecraft:empty")
        && tagged(world, below, PERCHES)
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(e), Some(player), Ok(m), Ok(es), Ok(ai)) = (
        click.mob,
        click.player,
        mobs::require(),
        entities::require(),
        mob_ai::require(),
    ) else {
        return UseResult::Pass;
    };
    let food = click
        .stack
        .read()
        .as_deref()
        .and_then(items::item)
        .is_some_and(|id| items::tagged(FOOD, &id));
    let fed = food && m.feed_breeding(e, player, &mut click.stack);
    if m.age(e).unwrap_or(0) >= 0 && holding(player, |id| id == GLOVE) {
        let occupied = m.passengers(player).into_iter().any(|id| {
            es.with_entity(click.world, id, |bird| {
                matches!(m.kind(bird), Some(KIND | "alexsmobs:bald_eagle"))
            })
            .unwrap_or(false)
        });
        if !occupied && e.start_riding(player.id(), true) {
            for id in m.passengers(e) {
                es.with_entity(click.world, id, |rider| rider.stop_riding());
            }
            let mut s = State::load(e);
            s.fly(m, e, false);
            s.perching = false;
            s.sleeping = false;
            s.save(e);
            ai.stop(e);
            ai.set_target(click.world, e, None);
            return UseResult::Success;
        }
    }
    if fed {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}
pub fn hurt(world: World<'_>, mob: Entity<'_>, damage: &str) -> bool {
    if matches!(damage, "minecraft:fall" | "minecraft:in_wall") {
        return false;
    }
    if let (Ok(ai), Ok(es)) = (mob_ai::require(), entities::require())
        && let Some((_, direct)) = ai.damage_source()
        && es
            .with_entity(world, direct, |e| {
                e.view().is_some_and(|v| {
                    v.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER) != 0
                })
            })
            .unwrap_or(false)
    {
        let mut s = State::load(mob);
        s.perching = false;
        s.sleeping = false;
        s.save(mob);
    }
    true
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(mob, native::SWIM, 0, 1., "");
        g.add(mob, native::ESCAPE_DANGER, 3, 1., "");
    }
    let mut s = State::load(mob);
    if let Some(id) = mob.vehicle() {
        if !es
            .with_entity(world, id, |e| live(e) && holding(e, |id| id == GLOVE))
            .unwrap_or(false)
        {
            mob.stop_riding();
        }
        s.fly(m, mob, false);
        s.perching = false;
        s.sleeping = false;
    }
    let mut target = prey(world, mob);
    if target.is_none() && mob.vehicle().is_none() && random(100) == 0 {
        target = items::nearest(world, mob, 16., |e| {
            live(e)
                && m.kind(e) == Some("alexsmobs:fly")
                && e.view().is_some_and(|v| visible(world, mob, v.position))
        })
        .map(|(id, _)| id);
        ai.set_target(world, mob, target);
    }
    if s.flying {
        s.flight_ticks = s.flight_ticks.saturating_add(1);
        if v.on_ground && s.flight_ticks > 20 {
            s.fly(m, mob, false);
        } else if !v.on_ground && !mob.water_contact().is_some_and(|w| w.0) {
            mob.change(&abi::EntityChange {
                mask: abi::SET_MOTION,
                motion: [v.motion[0], v.motion[1] * 0.6, v.motion[2]],
                ..Default::default()
            });
        }
    }
    if s.perching {
        if let Some(perch) = s.perch
            && tagged(world, perch.pos(), PERCHES)
            && items::distance(v.position, center(perch.pos())) <= 1.5
        {
            slide(mob, perch, false);
        } else {
            s.perching = false;
        }
    }
    s.sleeping = s.perching && day(world) && target.is_none() && m.passengers(mob).is_empty();
    s.perch_cooldown = s.perch_cooldown.saturating_sub(1);
    s.advance_temptation();
    s.advance_mouth();
    let light = world
        .sky_darken()
        .and_then(|d| world.raw_brightness(pos(v.position), d))
        .unwrap_or(15);
    let delayed = s.delayed_light(light);
    if !s.sleeping && target.is_none() && call_due(delayed, s.since_call, random(4)) {
        s.open(30);
        if let Ok(fx) = effects::require() {
            fx.play_sound(world, v.position, "alexsmobs:potoo_call", 5, 1., 1.);
            fx.emit_game_event(world, "minecraft:entity_action", v.position, Some(mob.id()));
        }
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if s.sleeping {
                "sleep"
            } else if s.perching {
                "perch"
            } else if s.flying {
                "fly"
            } else {
                "ground"
            },
            if s.mouth > 0 { "mouth_open" } else { "" },
        );
    }
    super::aerial::potoo(world, mob, s.sleeping, s.mouth_progress, delayed);
    s.save(mob);
}
pub fn owns(key: u64) -> bool {
    matches!(key, TEMPT | PERCH | MELEE | IDLE)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return false;
    };
    let mut s = State::load(mob);
    let target = prey(world, mob);
    let passenger = mob.vehicle().is_some();
    let check = matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    if phase == goal_phase::STOP {
        if key == TEMPT {
            s.stop_temptation();
        }
        if key == PERCH {
            s.leave_perch(random(1200));
        }
        if key == IDLE {
            s.destination = None;
        }
        s.save(mob);
        ai.stop(mob);
        return false;
    }
    if passenger {
        return false;
    }
    match key {
        TEMPT => {
            if phase == goal_phase::CAN_START && !s.temptation_ready() {
                return false;
            }
            let at = items::nearest_player(world, mob, 10., |e| LURE.attracts(e)).map(|(_, p)| p);
            if check {
                return at.is_some();
            }
            if let Some(at) = at {
                s.perching = false;
                ai.look_at(mob, at);
                if items::distance(v.position, at) < 2.5 {
                    ai.stop(mob);
                } else if s.flying {
                    steer(mob, at, LURE.speed);
                } else {
                    ai.walk_to(mob, at, LURE.speed);
                }
            }
        }
        PERCH => {
            if target.is_some() {
                return false;
            }
            if phase == goal_phase::CAN_START {
                if s.search_cooldown > 0 {
                    s.search_cooldown -= 1;
                    s.save(mob);
                    return false;
                }
                if s.perching || s.perch_cooldown > 0 || random(35) != 0 {
                    return false;
                }
                s.perch_ticks = 0;
                s.path_cooldown = 0;
                s.perch = s
                    .perch
                    .filter(|p| valid_perch(world, *p))
                    .or_else(|| find_perch(world, v.position));
                s.search_cooldown = 120 + random(140) as u16;
                s.save(mob);
                return s.perch.is_some();
            }
            if phase == goal_phase::CONTINUE {
                return s.perch.is_some() && (s.perch_ticks < 300 || day(world));
            }
            if let Some(p) = s.perch {
                if !valid_perch(world, p) {
                    s.perch = None;
                    s.perching = false;
                } else if s.perching {
                    s.perch_ticks = s.perch_ticks.saturating_add(1);
                    ai.stop(mob);
                    if s.perch_ticks > 10 && items::distance(v.position, p.at()).powi(2) > 2.3 {
                        s.perching = false;
                    } else if items::distance(v.position, p.at()) > 1. {
                        slide(mob, p, true);
                    }
                } else if pos([v.position[0], v.position[1] - 0.1, v.position[2]]) == p.pos() {
                    mob.change(&abi::EntityChange {
                        mask: abi::SET_MOTION,
                        motion: [0.; 3],
                        ..Default::default()
                    });
                    s.perching = true;
                    s.fly(m, mob, false);
                    ai.stop(mob);
                } else {
                    if items::distance(v.position, center(p.pos())) > 10. {
                        s.fly(m, mob, true);
                    }
                    let at = p.approach(v.position, s.flying);
                    if s.path_cooldown == 0 {
                        ai.walk_to(mob, at, 1.);
                        s.path_cooldown = 30 + random(30) as u8;
                    }
                    if s.flying {
                        steer(mob, at, 1.);
                    }
                    s.path_cooldown = s.path_cooldown.saturating_sub(1);
                }
            }
        }
        MELEE => {
            let Some(id) = target else {
                return false;
            };
            if check {
                return !s.sleeping;
            }
            if phase != goal_phase::TICK {
                return false;
            }
            s.bite = s.bite.saturating_sub(1);
            s.fly(m, mob, true);
            s.perching = false;
            es.with_entity(world, id, |e| {
                let Some(t) = e.view() else {
                    return;
                };
                let mut at = t.position;
                if let Some(body) = e.body() {
                    at[1] += (body.max[1] - body.min[1]) * 0.5;
                }
                steer(mob, at, 1.5);
                if items::distance(v.position, t.position) < 1.4 {
                    if s.bite == 0 {
                        s.open(7);
                        s.bite = 10;
                    }
                    if s.mouth_progress >= 5 {
                        ai.attack(world, mob, id, 2.);
                        if e.body().is_some_and(|b| b.max[0] - b.min[0] <= 0.5) {
                            e.discard();
                        }
                    }
                }
            });
        }
        IDLE => {
            if target.is_some() || s.perching || !m.passengers(mob).is_empty() {
                return false;
            }
            if phase == goal_phase::CAN_START {
                if !s.flying && random(45) != 0 {
                    return false;
                }
                if m.age(mob).unwrap_or(0) < 0 {
                    return false;
                }
                s.destination = idle_destination(world, mob, &s);
                s.save(mob);
                return s.destination.is_some();
            }
            if phase == goal_phase::CONTINUE {
                return s.flying
                    && s.destination
                        .is_some_and(|at| items::distance(v.position, at).powi(2) > 5.);
            }
            if let Some(at) = s.destination {
                if phase == goal_phase::START {
                    s.fly(m, mob, true);
                }
                if s.flying {
                    steer(mob, at, 1.);
                }
                if v.on_ground && s.flight_ticks > 10 {
                    s.fly(m, mob, false);
                }
            }
        }
        _ => return false,
    }
    s.save(mob);
    false
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, "alexsmobs:entities/potoo");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for ext in [
        WorldExtension::DescribeState,
        WorldExtension::BlockSolid,
        WorldExtension::FluidId,
        WorldExtension::RawBrightness,
        WorldExtension::Survival,
        WorldExtension::Raycast,
    ] {
        c.require_extension(ext)?;
    }
    let m = mobs::require()?;
    m.require_extension(MobsExtension::Taming)?;
    m.require_extension(MobsExtension::LogicalBreeding)?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    mob_ai::require_goal_control()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    let es = entities::require()?;
    for ext in [
        entities::EntitiesExtension::Carriers,
        entities::EntitiesExtension::PlayerInventory,
        entities::EntitiesExtension::WaterContact,
    ] {
        es.require_extension(ext)?;
    }
    tags::require()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cat",
            attributes: &[
                ("minecraft:max_health", 8.),
                ("minecraft:attack_damage", 1.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.6, 0.8, 0.68], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:dark_forest",
            category: SpawnCategory::Creature,
            weight: 15,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (
            TEMPT,
            LURE.priority,
            goal_control::MOVE | goal_control::LOOK,
        ),
        (PERCH, 4, goal_control::MOVE | goal_control::LOOK),
        (MELEE, 5, goal_control::MOVE | goal_control::LOOK),
        (IDLE, 6, goal_control::MOVE),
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
    super::release_goals::register(reg, KIND)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:potoo_hurt",
        "alexsmobs:potoo_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    Ok(())
}

#[cfg(test)]
mod wander_radial_start_tests {
    use super::wander_radial_start;

    #[test]
    fn sampled_wander_coordinates_cast_toward_zero() {
        for (sampled, expected) in [
            ([-4.75, -2.5, 3.75], [-4, -2, 3]),
            ([4.75, 2.5, -3.75], [4, 2, -3]),
            ([-0.75, 0.75, -0.5], [0, 0, 0]),
            ([-4., 2., -3.], [-4, 2, -3]),
            ([2.25, -0.75, 4.], [2, 0, 4]),
        ] {
            let p = wander_radial_start(sampled);
            assert_eq!([p.x, p.y, p.z], expected);
        }
    }
}
