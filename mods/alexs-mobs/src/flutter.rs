//! Flutter from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    interaction::{self, UseMob, UseOnBlock, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:flutter";
pub const POT: &str = "alexsmobs:potted_flutter";
const EGG: &str = "alexsmobs:spawn_egg_flutter";
const BREED: &str = "alexsmobs:flutter_breedables";
pub const ATTACK: u64 = 64881;
pub const SIT: u64 = 64882;
pub const TEMPT: u64 = 64883;
pub const FOLLOW: u64 = 64884;
pub const WANDER: u64 = 64885;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    flowers: Vec<String>,
    owner: Option<[u8; 16]>,
    command: u8,
    potted: bool,
    flying: bool,
    flight_ticks: u16,
    rotation: f64,
    rotation_speed: f64,
    motion_speed: f64,
    flap_cooldown: u8,
    tempt_cooldown: u8,
    shooting: u8,
    cooldown: u8,
    owner_hit: Option<i64>,
    owner_attack: Option<i64>,
    target: Option<(i32, [u8; 16])>,
    destination: Option<[f64; 3]>,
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
        mobs::require().is_ok_and(|m| serde_json::to_vec(self).is_ok_and(|b| m.set_state(mob, &b)))
    }
    fn eat(&mut self, flower: &str, roll: u64) -> Option<bool> {
        if self.flowers.iter().any(|f| f == flower) {
            return None;
        }
        self.flowers.push(flower.to_owned());
        Some(self.flowers.len() > 6 || (self.flowers.len() > 3 && roll == 0))
    }
    fn shoot_step(&mut self, can_start: bool, roll: u64) -> bool {
        self.cooldown = self.cooldown.saturating_sub(1);
        if self.shooting > 0 {
            self.shooting -= 1;
            // The attack goal gates setup by range, but the entity tick releases
            // a charged shot at its current target even beyond that range.
            return self.shooting == 0;
        }
        if can_start && self.cooldown == 0 {
            self.shooting = 5;
            self.cooldown = 10 + roll as u8;
        }
        false
    }
    fn flight_step(&mut self, ground: bool) {
        if self.flying {
            self.flight_ticks = self.flight_ticks.saturating_add(1);
            if self.command == 2 || (ground && self.flight_ticks > 20) {
                self.flying = false;
            }
        } else {
            self.flight_ticks = 0;
        }
    }
    fn temptation_allowed(&self) -> bool {
        self.owner.is_none() && self.tempt_cooldown == 0
    }
    fn flight_pulse(&mut self) -> bool {
        if self.rotation < std::f64::consts::PI {
            let flap = self.rotation >= std::f64::consts::PI * 0.95;
            self.motion_speed = if flap { 0.8 } else { 0.01 };
            return flap;
        }
        false
    }
}

fn flower(id: &str) -> bool {
    items::tagged("minecraft:flowers", id)
}
fn sound(world: World<'_>, mob: Entity<'_>, id: &str, volume: f32, pitch: f32) {
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.play_sound(world, v.position, id, 7, volume, pitch);
    }
}
fn drop_pot(world: World<'_>, mob: Entity<'_>) {
    let data = super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("minecraft:flower_pot".into()),
        ),
        ("count".into(), fastnbt::Value::Int(1)),
    ]);
    if let (Ok(st), Some(v), Ok(raw)) = (stacks::require(), mob.view(), fastnbt::to_bytes(&data)) {
        st.spawn(world, v.position, [0.; 3], &raw);
    }
}
fn pot_stats(mob: Entity<'_>, potted: bool) {
    if let Ok(h) = mobs::require_health() {
        h.set_attribute(mob, "minecraft:armor", if potted { 16. } else { 0.21 });
        h.set_attribute(
            mob,
            "minecraft:movement_speed",
            if potted { 0.18 } else { 0.21 },
        );
    }
}

fn pot_stack(state: &State) -> Option<Vec<u8>> {
    use fastnbt::Value;
    let data = super::MobNbt::from([(
        "FlutterData".into(),
        Value::String(serde_json::to_string(state).ok()?),
    )]);
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String(POT.into())),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([(
                "minecraft:custom_data".into(),
                Value::Compound(data),
            )])),
        ),
    ]))
    .ok()
}

fn pot_state(raw: &[u8]) -> Option<State> {
    use fastnbt::Value;
    let stack: super::MobNbt = fastnbt::from_bytes(raw).ok()?;
    let Value::Compound(components) = stack.get("components")? else {
        return None;
    };
    let Value::Compound(data) = components.get("minecraft:custom_data")? else {
        return None;
    };
    let Value::String(saved) = data.get("FlutterData")? else {
        return None;
    };
    serde_json::from_str(saved).ok()
}

pub(super) fn empty_pot(click: &mut UseOnBlock<'_>) -> UseResult {
    let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
        return UseResult::Fail;
    };
    if click.stack.count() == 0 {
        return UseResult::Fail;
    }
    let Some(&[dx, dy, dz]) = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(click.face)) else {
        return UseResult::Fail;
    };
    let p = click.position;
    let Some(shape) = click.world.collision_shape(p) else {
        return UseResult::Fail;
    };
    let p = if shape.is_empty() {
        p
    } else {
        Pos {
            x: p.x + dx,
            y: p.y + dy,
            z: p.z + dz,
        }
    };
    if !click
        .world
        .collision_shape(p)
        .is_some_and(|shape| shape.is_empty())
    {
        return UseResult::Fail;
    }
    let mut s = click
        .stack
        .read()
        .and_then(|raw| pot_state(&raw))
        .unwrap_or_default();
    s.command = s.command.min(2);
    s.target = None;
    s.destination = None;
    s.owner_hit = None;
    s.owner_attack = None;
    let at = [f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5];
    let Some(id) = m.spawn(click.world, KIND, at) else {
        return UseResult::Fail;
    };
    if es.with_entity(click.world, id, |mob| {
        if !s.save(mob) {
            mob.discard();
            return false;
        }
        pot_stats(mob, s.potted);
        m.make_persistent(mob);
        true
    }) != Some(true)
    {
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    UseResult::Success
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let mut s = State::load(mob);
    let id = click
        .stack
        .read()
        .and_then(|raw| items::item(&raw))
        .unwrap_or_default();
    let is_flower = flower(&id);
    let uuid = m.uuid(player);
    if s.owner.is_none() && is_flower {
        let Some(tamed) = s.eat(&id, random(3)) else {
            sound(click.world, mob, "alexsmobs:flutter_no", 1., 1.);
            return UseResult::Success;
        };
        if tamed {
            s.owner = uuid;
        }
        if !s.save(mob) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        sound(click.world, mob, "alexsmobs:flutter_yes", 1., 1.);
        if tamed {
            m.make_persistent(mob);
            m.award_advancement(player, "alexsmobs:alexsmobs/tame_flutter", "tame");
        }
        m.tame_effect(click.world, mob, tamed);
        return UseResult::Success;
    }
    if s.owner.is_some()
        && is_flower
        && m.health(mob).is_some_and(|(h, max)| h < max)
        && m.heal(mob, 5.)
    {
        if !click.creative {
            click.stack.shrink(1);
        }
        sound(click.world, mob, "minecraft:entity.cat.eat", 1., 1.);
        return UseResult::Success;
    }
    if s.owner.is_some() && items::tagged(BREED, &id) {
        return if m.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Pass
        };
    }
    if s.owner.is_none() || s.owner != uuid || is_flower {
        return UseResult::Pass;
    }
    if id == "minecraft:flower_pot" && !s.potted {
        // Upstream does not consume the pot on this interaction.
        s.potted = true;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        pot_stats(mob, true);
    } else if id == "minecraft:shears" && s.potted {
        s.potted = false;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        pot_stats(mob, false);
        drop_pot(click.world, mob);
    } else if s.potted && click.sneaking {
        if pot_stack(&s).is_none_or(|raw| !click.give(&raw)) {
            return UseResult::Fail;
        }
        mob.discard();
    } else {
        s.command = (s.command + 1) % 3;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        m.message(
            player,
            ["Roam", "Follow", "Sit"][usize::from(s.command)],
            true,
        );
    }
    UseResult::Success
}

fn pos(at: [f64; 3]) -> Pos {
    let [x, y, z] = at.map(|v| v.floor() as i32);
    Pos { x, y, z }
}
fn floor_tag(world: World<'_>, p: Pos) -> bool {
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut states = [0];
    world.read(&[p], &mut states)
        && c.describe_state(states[0]).is_some_and(|b| {
            t.contains(
                "block",
                "alexsmobs:flutter_spawns",
                b.split('[').next().unwrap_or(&b),
            )
        })
}
fn spawn_conditions(y: i32, sky: bool, floor: bool) -> bool {
    y <= 64 && !sky && floor
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    spawn_conditions(
        p.y,
        world.can_see_sky(p),
        floor_tag(world, Pos { y: p.y - 1, ..p }),
    )
}
fn ground(world: World<'_>, at: [f64; 3]) -> Option<f64> {
    let mut p = pos(at);
    while p.y > -63 {
        if world.block_solid(p)? {
            return Some(f64::from(p.y + 1));
        }
        p.y -= 1;
    }
    None
}
fn visible(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> bool {
    let Some(v) = mob.view() else { return false };
    let mut eye = v.position;
    eye[1] += mob.eye_height().unwrap_or(0.5);
    world
        .raycast(eye, at, Some(mob.id()))
        .is_some_and(|(block, _)| block.is_none())
}
fn steer(mob: Entity<'_>, at: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else { return };
    let d = items::distance(v.position, at);
    if d < 0.1 {
        return;
    }
    let motion = std::array::from_fn(|i| v.motion[i] + (at[i] - v.position[i]) * speed * 0.1 / d);
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}
fn target(world: World<'_>, mob: Entity<'_>, s: &State) -> Option<(i32, [f64; 3])> {
    let (id, uuid) = s.target?;
    let (m, es) = (mobs::require().ok()?, entities::require().ok()?);
    es.with_entity(world, id, |e| {
        let at = e.view()?.position;
        (m.uuid(e) == Some(uuid)
            && e.flags() & entities::ENTITY_ALIVE != 0
            && !m.allied(mob, e)
            && items::distance(mob.view()?.position, at) <= 32.)
            .then_some((id, at))
    })
    .flatten()
}
fn select_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(es), Ok(ai)) = (mobs::require(), entities::require(), mob_ai::require()) else {
        return;
    };
    let mut next = target(world, mob, s).map(|(id, _)| id);
    if let Some(owner) = s.owner.and_then(|u| m.by_uuid(world, &u))
        && let Some((hit, attack)) = es.with_entity(world, owner, |e| {
            (m.last_hurt_by_mob(e), m.last_hurt_mob(e))
        })
    {
        for (event, stamp) in [(hit, &mut s.owner_hit), (attack, &mut s.owner_attack)] {
            if let Some((id, t)) = event
                && *stamp != Some(t)
            {
                *stamp = Some(t);
                if es.with_entity(world, id, |e| {
                    e.flags() & entities::ENTITY_ALIVE != 0
                        && m.health(e).is_some()
                        && !matches!(m.game_mode(e), Some(1 | 3))
                        && m.uuid(e) != s.owner
                        && m.pet_owner(e) != s.owner
                        && !m.allied(mob, e)
                }) == Some(true)
                {
                    next = Some(id);
                    break;
                }
            }
        }
    }
    if s.command == 2 {
        next = None;
    }
    s.target = next.and_then(|id| {
        es.with_entity(world, id, |e| m.uuid(e).map(|uuid| (id, uuid)))
            .flatten()
    });
    if ai.target(mob) != next {
        ai.set_target(world, mob, next);
    }
}
fn velocity(from: [f64; 3], to: [f64; 3], speed: f64) -> [f64; 3] {
    let d = items::distance(from, to);
    if d < 1e-6 {
        return [0.; 3];
    }
    std::array::from_fn(|i| (to[i] - from[i]) * speed / d)
}
fn spit(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) {
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    let mut from = v.position;
    from[1] += 0.4;
    let mut to = at;
    to[1] += 0.4 + (items::distance(from, to) * 0.2);
    if let Some(uuid) = m.uuid(mob)
        && super::pack6h_pollen::spawn(world, uuid, from, velocity(from, to, 0.5))
    {
        sound(world, mob, "minecraft:entity.llama.spit", 1., 1.);
    }
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, t) in [
            (native_goal_kind::SWIM, 0, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 6, 15., "minecraft:player"),
            (native_goal_kind::LOOK_AROUND, 7, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, t);
        }
    }
    let mut s = State::load(mob);
    select_target(world, mob, &mut s);
    s.tempt_cooldown = s.tempt_cooldown.saturating_sub(1);
    let prey = target(world, mob, &s).map(|(_, at)| at);
    if s.shoot_step(
        prey.is_some_and(|at| items::distance(v.position, at) < 25.)
            && s.command != 2
            && m.age(mob).unwrap_or(0) >= 0,
        random(10),
    ) && let Some(at) = prey
    {
        spit(world, mob, at);
    }
    s.flight_step(v.on_ground);
    m.set_no_gravity(mob, s.flying);
    if s.rotation_speed == 0. {
        s.rotation_speed = 0.5 / (1. + random(1000) as f64 / 1000.);
    }
    s.rotation += s.rotation_speed;
    if s.rotation > std::f64::consts::TAU {
        s.rotation -= std::f64::consts::TAU;
        if random(10) == 0 {
            s.rotation_speed = 0.5 / (1. + random(1000) as f64 / 1000.);
        }
    }
    let flap = s.flight_pulse();
    s.flap_cooldown = s.flap_cooldown.saturating_sub(1);
    if s.flying && flap && s.flap_cooldown == 0 {
        sound(world, mob, "alexsmobs:flutter_flap", 3., 1.5);
        s.flap_cooldown = 10;
    }
    if s.flying || (!v.on_ground && v.motion[1] < 0.) {
        let mut motion = v
            .motion
            .map(|component| component * if s.flying { s.motion_speed } else { 1. });
        if !v.on_ground && motion[1] < 0. {
            motion[1] *= 0.8;
        }
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    s.save(mob);
}
pub fn owns(key: u64) -> bool {
    matches!(key, ATTACK | SIT | TEMPT | FOLLOW | WANDER)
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
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == WANDER {
            s.destination = None;
            s.save(mob);
        } else if key == TEMPT {
            s.tempt_cooldown = 100;
            s.save(mob);
        }
        return false;
    }
    let tick = phase == goal_phase::TICK;
    if key == SIT {
        if s.command == 2 && tick {
            ai.stop(mob);
            s.flying = false;
            s.save(mob);
        }
        return s.command == 2;
    }
    if s.command == 2 || mob.vehicle().is_some() {
        return false;
    }
    let adult = m.age(mob).unwrap_or(0) >= 0;
    let prey = target(world, mob, &s);
    let owner = s.owner.and_then(|u| m.by_uuid(world, &u)).and_then(|id| {
        es.with_entity(world, id, |e| e.view().map(|v| v.position))
            .flatten()
    });
    match key {
        ATTACK => {
            let Some((_, at)) = prey.filter(|_| adult) else {
                return false;
            };
            if tick {
                let d = items::distance(v.position, at);
                let dir = if d < 3. {
                    -1.
                } else if d > 7. {
                    1.
                } else {
                    0.
                };
                let mut dest =
                    std::array::from_fn(|i| v.position[i] + (at[i] - v.position[i]) * dir);
                dest[1] = at[1] + 2.;
                s.flying = true;
                steer(mob, dest, 1.5);
                s.save(mob);
            }
            true
        }
        TEMPT => {
            if !s.temptation_allowed() {
                return false;
            }
            let Some((_, at)) = items::nearest(world, mob, 10., |e| {
                e.registry_id() == "minecraft:player"
                    && m.game_mode(e) != Some(3)
                    && [
                        e.player_selected_slot()
                            .and_then(|i| e.player_inventory_item(i)),
                        e.player_inventory_item(40),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|id| {
                        items::tagged(BREED, &id) || (flower(&id) && !s.flowers.contains(&id))
                    })
            }) else {
                return false;
            };
            if tick {
                ai.look_at(mob, at);
                if items::distance(v.position, at) < 2.5 {
                    ai.stop(mob);
                } else if s.flying {
                    steer(mob, at, 1.1);
                } else {
                    ai.walk_to(mob, at, 1.1);
                }
            }
            true
        }
        FOLLOW => {
            let Some(at) = owner.filter(|_| s.command == 1) else {
                return false;
            };
            let d = items::distance(v.position, at);
            if (d < 30. && prey.is_some())
                || if phase == goal_phase::CAN_START {
                    d < 7.
                } else {
                    d <= 2.
                }
            {
                return false;
            }
            if tick {
                ai.look_at(mob, at);
                if d > 8. {
                    s.flying = true;
                    let mut dest = at;
                    dest[1] += 1.;
                    steer(mob, dest, 1.3);
                } else if s.flying
                    && let Some(y) = ground(world, v.position)
                {
                    if v.on_ground {
                        s.flying = false;
                    } else {
                        steer(mob, [v.position[0], y, v.position[2]], 1.3);
                    }
                } else {
                    ai.walk_to(mob, at, 1.3);
                }
                s.save(mob);
            }
            true
        }
        WANDER => {
            if s.command == 1 || prey.is_some() {
                return false;
            }
            if phase == goal_phase::CAN_START {
                if !s.flying && random(30) != 0 {
                    return false;
                }
                let fly = adult
                    && if v.on_ground {
                        random(4) == 0
                    } else {
                        random(5) > 0 && s.flight_ticks < 100
                    };
                let mut at = v.position;
                at[0] += random(11) as f64 - 5.;
                at[2] += random(11) as f64 - 5.;
                let floor = ground(world, at);
                s.flying = fly || floor.is_none();
                at[1] = floor.map_or(v.position[1] + 3., |y| {
                    y + if s.flying { 3. + random(2) as f64 } else { 0. }
                });
                if !visible(world, mob, at) {
                    return false;
                }
                s.destination = Some(at);
                s.save(mob);
            }
            let Some(at) = s.destination else {
                return false;
            };
            if items::distance(v.position, at) < 1.4 {
                return false;
            }
            if tick {
                if s.flying {
                    steer(mob, at, 1.);
                } else {
                    ai.walk_to(mob, at, 1.);
                }
            }
            true
        }
        _ => false,
    }
}
fn bred(world: World<'_>, parent: Entity<'_>, _: Entity<'_>, baby: Entity<'_>) {
    if let Ok(m) = mobs::require() {
        m.make_persistent(baby);
    }
    let (Ok(c), Some(v)) = (content::require(), parent.view()) else {
        return;
    };
    let p = pos(v.position);
    for _ in 0..15 + random(10) {
        let p = Pos {
            x: p.x + random(16) as i32 - 8,
            y: p.y + random(2) as i32,
            z: p.z + random(16) as i32 - 8,
        };
        let mut state = [0];
        if !world.read(&[p], &mut state) {
            continue;
        }
        let Some(name) = c.describe_state(state[0]) else {
            continue;
        };
        let replacement = match name.split('[').next().unwrap_or(&name) {
            "minecraft:azalea" => "minecraft:flowering_azalea",
            "minecraft:azalea_leaves" => "minecraft:flowering_azalea_leaves",
            _ => continue,
        };
        if let Some(next) = c.state(replacement) {
            super::replace_block(world, p, state[0], next);
        }
    }
}
fn death(world: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, "alexsmobs:entities/flutter");
    }
    let s = State::load(mob);
    if s.potted {
        drop_pot(world, mob);
    }
}
pub fn hurt_allowed(damage: &str) -> bool {
    damage != "minecraft:fall"
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let m = mobs::require()?;
    for ext in [
        MobsExtension::Taming,
        MobsExtension::LogicalBreeding,
        MobsExtension::CombatHistory,
        MobsExtension::PetsSeats,
        MobsExtension::ControlledProjectileHit,
        MobsExtension::ControlledProjectiles,
        MobsExtension::OffspringInitialization,
    ] {
        m.require_extension(ext)?;
    }
    let c = content::require()?;
    for ext in [
        WorldExtension::Surface,
        WorldExtension::BlockSolid,
        WorldExtension::Raycast,
        WorldExtension::CompareState,
    ] {
        c.require_extension(ext)?;
    }
    let e = entities::require()?;
    for ext in [
        EntitiesExtension::PlayerInventory,
        EntitiesExtension::PlayerFlight,
        EntitiesExtension::Carriers,
        EntitiesExtension::MobGeometry,
    ] {
        e.require_extension(ext)?;
    }
    mobs::require_health()?.require_attributes()?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_spawn_eggs()?;
    effects::require()?.require_mob_sounds()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let defaults = fastnbt::to_bytes(&super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("minecraft:paper".into()),
        ),
        (
            "components".into(),
            fastnbt::Value::Compound(super::MobNbt::from([(
                "minecraft:max_stack_size".into(),
                fastnbt::Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    moddedmc_api::items::require_defaults()
        .map_err(missing)?
        .add_item(
            reg,
            &moddedmc_api::items::Item {
                id: POT,
                display_name: "Potted Flutter",
                carrier: "minecraft:paper",
                model: "minecraft:item/flower_pot",
            },
            &defaults,
        )?;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cat",
            attributes: &[
                ("minecraft:max_health", 8.),
                ("minecraft:flying_speed", 0.8_f32 as f64),
                ("minecraft:attack_damage", 1.),
                ("minecraft:follow_range", 32.),
                ("minecraft:movement_speed", 0.21_f32 as f64),
                ("minecraft:armor", 0.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.5, 0.7, 0.595], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:lush_caves",
            category: SpawnCategory::Ambient,
            weight: 13,
            min_count: 2,
            max_count: 4,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    moddedmc_api::items::require().map_err(missing)?.add_item(
        reg,
        &moddedmc_api::items::Item {
            id: EGG,
            display_name: "Flutter Spawn Egg",
            carrier: "minecraft:parrot_spawn_egg",
            model: "minecraft:item/parrot_spawn_egg",
        },
    )?;
    mobs::require_spawn_eggs()
        .map_err(missing)?
        .bind(reg, EGG, KIND)?;
    m.on_death(reg, KIND, death)?;
    m.on_bred(reg, KIND, bred)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:flutter_idle",
        "alexsmobs:flutter_hurt",
        "alexsmobs:flutter_hurt",
        "",
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (ATTACK, 1, goal_control::MOVE | goal_control::LOOK),
        (SIT, 1, goal_control::MOVE | goal_control::JUMP),
        (TEMPT, 2, goal_control::MOVE | goal_control::LOOK),
        (FOLLOW, 3, goal_control::MOVE | goal_control::LOOK),
        (WANDER, 5, goal_control::MOVE),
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
    m.add_breeding_goal(reg, KIND, 4, 1.)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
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
mod tests {
    use super::*;
    #[test]
    fn temptation_is_wild_only_and_flight_pulse_persists_through_second_half() {
        let mut s = State::default();
        assert!(s.temptation_allowed());
        s.tempt_cooldown = 1;
        assert!(!s.temptation_allowed());
        s.tempt_cooldown = 0;
        s.owner = Some([1; 16]);
        assert!(!s.temptation_allowed());

        s.rotation = std::f64::consts::PI * 0.5;
        assert!(!s.flight_pulse());
        assert_eq!(s.motion_speed, 0.01);
        s.rotation = std::f64::consts::PI * 0.97;
        assert!(s.flight_pulse());
        assert_eq!(s.motion_speed, 0.8);
        s.rotation = std::f64::consts::PI * 1.5;
        assert!(!s.flight_pulse());
        assert_eq!(s.motion_speed, 0.8);
    }
    #[test]
    fn pot_preserves_owner_flowers_and_command() {
        let state = State {
            owner: Some([3; 16]),
            flowers: vec!["minecraft:dandelion".into()],
            potted: true,
            command: 2,
            ..Default::default()
        };
        let raw = pot_stack(&state).unwrap();
        assert_eq!(items::item(&raw).as_deref(), Some(POT));
        let restored = pot_state(&raw).unwrap();
        assert_eq!(restored.owner, state.owner);
        assert_eq!(restored.flowers, state.flowers);
        assert_eq!(restored.command, 2);
        assert!(restored.potted);
        assert!(pot_state(&[]).is_none());
    }
    #[test]
    fn flowers_are_unique_and_seventh_guarantees_taming() {
        let mut s = State::default();
        for i in 0..6 {
            assert_eq!(s.eat(&i.to_string(), 1), Some(false));
        }
        assert_eq!(s.eat("0", 0), None);
        assert_eq!(s.eat("6", 2), Some(true));
        let mut s = State::default();
        for i in 0..3 {
            assert_eq!(s.eat(&i.to_string(), 0), Some(false));
        }
        assert_eq!(s.eat("3", 0), Some(true));
    }
    #[test]
    fn spawn_requires_covered_moss_at_or_below_64() {
        assert!(spawn_conditions(64, false, true));
        assert!(!spawn_conditions(65, false, true));
        assert!(!spawn_conditions(64, true, true));
        assert!(!spawn_conditions(64, false, false));
    }
    #[test]
    fn five_tick_shot_and_cooldown() {
        let mut s = State::default();
        assert!(!s.shoot_step(true, 9));
        for _ in 0..4 {
            assert!(!s.shoot_step(true, 0));
        }
        assert!(s.shoot_step(true, 0));
        assert_eq!(s.cooldown, 14);
        assert!(!s.shoot_step(false, 0));
    }
    #[test]
    fn charged_shot_releases_after_target_leaves_start_range() {
        let mut s = State::default();
        assert!(!s.shoot_step(false, 0));
        assert_eq!(s.shooting, 0);
        assert!(!s.shoot_step(true, 0));
        for _ in 0..4 {
            assert!(!s.shoot_step(false, 0));
        }
        assert!(s.shoot_step(false, 0));
        assert_eq!(s.shooting, 0);
        assert!(!s.shoot_step(false, 0));
    }
    #[test]
    fn flight_lands_after_twenty_ticks_and_no_fall_damage() {
        let mut s = State {
            flying: true,
            ..Default::default()
        };
        for _ in 0..20 {
            s.flight_step(true);
            assert!(s.flying);
        }
        s.flight_step(true);
        assert!(!s.flying);
        assert!(!hurt_allowed("minecraft:fall"));
        assert!(hurt_allowed("minecraft:out_of_world"));
        let v = velocity([0.; 3], [3., 4., 0.], 0.35);
        assert!((v[0].hypot(v[1]) - 0.35).abs() < 1e-9);
    }
}
