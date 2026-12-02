//! Straddler and its launched stradpole from Alex's Mobs 1.22.9.
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{
        self, Mob, MobsExtension, ProjectileContact, Spawn, SpawnCategory, SpawnCheck,
        SpawnLocation,
    },
    tags,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub const KIND: &str = "alexsmobs:straddler";
pub const SHOOT: u64 = 63071;
const BIOMES: &str = "minecraft:basalt_deltas|biomesoplenty:withered_abyss|incendium:volcanic_deltas|incendium:withered_forest";
const SPEED: f64 = 0.3_f32 as f64;

#[derive(Serialize, Deserialize)]
struct State {
    launch: Option<u8>,
    see: i32,
    strafe: i32,
    clockwise: bool,
    backwards: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            launch: None,
            see: 0,
            strafe: -1,
            clockwise: false,
            backwards: false,
        }
    }
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, mob: Entity<'_>) {
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &b);
        }
    }
    fn observe(&mut self, visible: bool, distance: f64) {
        if visible != (self.see > 0) {
            self.see = 0;
        }
        self.see += if visible { 1 } else { -1 };
        if distance <= 256. && self.see >= 20 {
            self.strafe += 1;
        } else {
            self.strafe = -1;
        }
        if self.strafe >= 20 {
            if random(10) < 3 {
                self.clockwise = !self.clockwise;
            }
            if random(10) < 3 {
                self.backwards = !self.backwards;
            }
            self.strafe = 0;
        }
        if self.strafe >= 0 {
            if distance > 192. {
                self.backwards = false;
            } else if distance < 64. {
                self.backwards = true;
            }
        }
        if visible && self.launch.is_none() {
            self.launch = Some(0);
        }
    }
    fn advance(&mut self) -> Option<u8> {
        let tick = self.launch?;
        self.launch = (tick < 29).then_some(tick + 1);
        Some(tick)
    }
}
fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn lava(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|f| f == "minecraft:lava" || f == "minecraft:flowing_lava")
}
fn eye(mob: Entity<'_>) -> Option<[f64; 3]> {
    let mut p = mob.view()?.position;
    p[1] += mob.eye_height().unwrap_or(2.55);
    Some(p)
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut state = [0];
    world.read(
        &[Pos {
            y: check.position.y - 1,
            ..check.position
        }],
        &mut state,
    ) && c.describe_state(state[0]).is_some_and(|s| {
        t.contains(
            "block",
            "minecraft:base_stone_nether",
            s.split('[').next().unwrap_or(&s),
        )
    })
}
pub fn hurt_allowed(world: World<'_>, mob: Entity<'_>, damage: &str) -> bool {
    !matches!(
        damage,
        "minecraft:in_fire" | "minecraft:on_fire" | "minecraft:lava" | "minecraft:hot_floor"
    ) && !(damage == "minecraft:fall" && mob.view().is_some_and(|v| lava(world, pos(v.position))))
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/straddler");
    }
}
fn speed(launch: bool, in_lava: bool) -> f64 {
    SPEED * if launch { 0.5 } else { 1. } * if in_lava { 0.2_f32 as f64 } else { 1. }
}
fn float_motion(mut motion: [f64; 3], depth: f64) -> ([f64; 3], bool) {
    if depth > 0. && depth <= 0.5 {
        motion[1] = motion[1].max(0.);
        (motion, true)
    } else {
        (
            [0., (depth - 0.5).clamp(0., 1.) * 0.2_f32 as f64, 0.],
            false,
        )
    }
}
pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native_goal_kind::REVENGE, 1, 1., ""),
            (native_goal_kind::ACTIVE_TARGET, 2, 1., "minecraft:player"),
            (native_goal_kind::ACTIVE_TARGET, 3, 1., "minecraft:villager"),
            (
                native_goal_kind::ACTIVE_TARGET,
                3,
                1.,
                "minecraft:wandering_trader",
            ),
            (native_goal_kind::WANDER, 7, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 8, 8., "minecraft:player"),
            (native_goal_kind::LOOK_AROUND, 8, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 9, 8., "minecraft:strider"),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    let p = pos(v.position);
    let in_lava = lava(world, p);
    if let Ok(health) = mobs::require_health() {
        health.set_attribute(
            mob,
            "minecraft:movement_speed",
            speed(s.launch.is_some(), in_lava),
        );
    }
    if in_lava {
        // shortcut: the host exposes fluid blocks, not the native fluid surface height.
        // Use the top of the contiguous lava column until a fluid-height query exists.
        let mut top = p.y + 1;
        while top < p.y + 4 && lava(world, Pos { y: top, ..p }) {
            top += 1;
        }
        let (motion, on_ground) = float_motion(v.motion, top as f64 - v.position[1]);
        mob.change(&EntityChange {
            mask: entities::SET_MOTION | entities::SET_ON_GROUND,
            motion,
            on_ground,
            ..Default::default()
        });
    }
    let target = ai.target(mob);
    if let Some(tick) = s.advance() {
        if tick == 2 {
            sound(world, mob, "minecraft:item.crossbow.loading_middle");
        }
        if tick == 20
            && let Some(id) = target
        {
            fire(world, mob, id);
        }
    }
    s.save(mob);
}
pub fn owns(key: u64) -> bool {
    key == SHOOT
}
pub fn goal(phase: u32, _: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        s.see = 0;
        s.strafe = -1;
        s.save(mob);
        ai.stop(mob);
        return false;
    }
    let target = ai.target(mob);
    if phase != goal_phase::TICK {
        return target.is_some() || (phase == goal_phase::CONTINUE && ai.navigating(mob));
    }
    let Some((at, eyes)) = target.and_then(|id| {
        es.with_entity(world, id, |e| Some((e.view()?.position, eye(e)?)))
            .flatten()
    }) else {
        return false;
    };
    let visible = eye(mob)
        .and_then(|from| world.raycast(from, eyes, Some(mob.id())))
        .is_some_and(|(block, _)| block.is_none());
    let delta: [f64; 3] = std::array::from_fn(|i| at[i] - v.position[i]);
    s.observe(visible, delta.iter().map(|d| d * d).sum());
    ai.look_at(mob, eyes);
    if s.strafe < 0 {
        ai.walk_to(mob, at, 0.5);
    } else {
        ai.stop(mob);
        let len = delta[0].hypot(delta[2]).max(0.001);
        let f = if s.backwards { -0.5 } else { 0.5 };
        let side = if s.clockwise { 0.5 } else { -0.5 };
        let k = speed(s.launch.is_some(), lava(world, pos(v.position)));
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: [
                (delta[0] * f - delta[2] * side) / len * k,
                v.motion[1],
                (delta[2] * f + delta[0] * side) / len * k,
            ],
            ..Default::default()
        });
    }
    s.save(mob);
    true
}
fn sound(world: World<'_>, mob: Entity<'_>, id: &str) {
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.play_sound(
            world,
            v.position,
            id,
            5,
            2.,
            1. / (random(10000) as f32 / 10000. * 0.4 + 0.8),
        );
    }
}
fn aim(from: [f64; 3], target: [f64; 3]) -> [f64; 3] {
    let mut d: [f64; 3] = std::array::from_fn(|i| target[i] - from[i]);
    d[1] -= 1.1_f32 as f64;
    d[1] += ((d.iter().map(|x| x * x).sum::<f64>() as f32).sqrt() * 0.2) as f64;
    let len = d.iter().map(|x| x * x).sum::<f64>().sqrt();
    if len > 1e-9 {
        d.map(|x| x / len * 2.)
    } else {
        [0.; 3]
    }
}
struct Shot {
    id: i32,
    uuid: [u8; 16],
    parent: [u8; 16],
    velocity: [f64; 3],
    age: u8,
    bounces: u8,
    launched: bool,
}
static SHOTS: LazyLock<Mutex<HashMap<usize, Vec<Shot>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
fn fire(world: World<'_>, mob: Entity<'_>, target: i32) {
    let (Ok(m), Ok(es), Some(from), Some(v)) =
        (mobs::require(), entities::require(), eye(mob), mob.view())
    else {
        return;
    };
    let (Some(parent), Some(to)) = (m.uuid(mob), es.with_entity(world, target, eye).flatten())
    else {
        return;
    };
    let velocity = aim(from, to);
    // shortcut: launched stradpole uses a controlled carrier until the full living actor is ported.
    let Some(id) =
        m.spawn_controlled_projectile(world, "minecraft:snowball", mob.id(), from, velocity)
    else {
        return;
    };
    let Some(uuid) = es.with_entity(world, id, |e| m.uuid(e)).flatten() else {
        return;
    };
    SHOTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(world.id())
        .or_default()
        .push(Shot {
            id,
            uuid,
            parent,
            velocity,
            age: 0,
            bounces: 0,
            launched: true,
        });
    sound(world, mob, "minecraft:item.crossbow.loading_end");
    if let Ok(fx) = effects::require() {
        fx.emit_game_event(
            world,
            "minecraft:projectile_shoot",
            v.position,
            Some(mob.id()),
        );
    }
}
fn bounce_axis(at: [f64; 3], block: Pos) -> usize {
    let base = [block.x as f64, block.y as f64, block.z as f64];
    (0..3)
        .min_by(|&a, &b| {
            let edge = |i: usize| (at[i] - base[i]).abs().min((at[i] - base[i] - 1.).abs());
            edge(a).total_cmp(&edge(b))
        })
        .unwrap_or(1)
}
fn knockback(target: Entity<'_>, from: [f64; 3]) {
    let Some(v) = target.view() else { return };
    let dx = v.position[0] - from[0];
    let dz = v.position[2] - from[2];
    let len = dx.hypot(dz).max(0.001);
    let p = 0.7
        * (1.
            - target
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.)
                .clamp(0., 1.));
    if p > 0. {
        target.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: [
                v.motion[0] * 0.5 + dx / len * p,
                if v.on_ground {
                    (v.motion[1] * 0.5 + p).min(0.4)
                } else {
                    v.motion[1]
                },
                v.motion[2] * 0.5 + dz / len * p,
            ],
            ..Default::default()
        });
    }
}
pub(super) fn tick_shots(world: World<'_>) {
    let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
        return;
    };
    let mut shots = SHOTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&world.id())
        .unwrap_or_default();
    shots.retain_mut(|shot| {
        es.with_entity(world, shot.id, |actor| {
            if m.uuid(actor) != Some(shot.uuid) {
                return false;
            }
            if shot.age >= 100 {
                actor.discard();
                return false;
            }
            let Some(v) = actor.view() else { return false };
            let parent = m.by_uuid(world, &shot.parent);
            let hit = m.step_controlled_projectile_contact(actor, shot.velocity, false, |e| {
                shot.launched
                    && Some(e.id()) != parent
                    && m.kind(e) != Some(KIND)
                    && m.kind(e) != Some("alexsmobs:stradpole")
                    && e.flags() & entities::ENTITY_ALIVE != 0
            });
            match hit {
                Some(ProjectileContact::Miss(_)) => {}
                Some(ProjectileContact::Block {
                    position,
                    block: Some(block),
                }) => {
                    let axis = bounce_axis(position, block);
                    shot.velocity[axis] = -shot.velocity[axis];
                    shot.bounces += 1;
                    if shot.bounces > 21 {
                        shot.launched = false;
                    }
                    let mut p = position;
                    p[axis] += shot.velocity[axis].signum() * 0.01;
                    actor.set_position(p);
                }
                Some(ProjectileContact::Entity {
                    target, multiplier, ..
                }) => {
                    if let Some(parent) = parent {
                        es.with_entity(world, parent, |source| {
                            es.with_entity(world, target, |e| {
                                if m.hurt_from(
                                    e,
                                    actor,
                                    source,
                                    "minecraft:mob_projectile",
                                    3. * multiplier,
                                ) == Some(true)
                                {
                                    knockback(e, v.position);
                                }
                            });
                        });
                    }
                    shot.launched = false;
                }
                _ => {
                    actor.discard();
                    return false;
                }
            }
            let liquid = lava(world, pos(v.position))
                || world
                    .fluid_id(pos(v.position))
                    .is_some_and(|f| f == "minecraft:water");
            shot.velocity = shot.velocity.map(|x| x * if liquid { 0.9 } else { 0.98 });
            shot.velocity[1] -= if liquid { 0.05 } else { 0.08 };
            shot.age += 1;
            true
        })
        .unwrap_or(false)
    });
    if !shots.is_empty() {
        SHOTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(world.id())
            .or_default()
            .extend(shots);
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require()?.require_extension(MobsExtension::ControlledProjectiles)?;
    mobs::require()?.require_extension(MobsExtension::ControlledProjectileContact)?;
    mobs::require_health()?.require_attributes()?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:strider",
            attributes: &[
                ("minecraft:max_health", 28.),
                ("minecraft:knockback_resistance", 0.8),
                ("minecraft:armor", 5.),
                ("minecraft:follow_range", 32.),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", SPEED),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [1.65, 3., 1.], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Monster,
            weight: 70,
            min_count: 1,
            max_count: 3,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.add_goal(
        reg,
        &Goal {
            kind: KIND,
            key: SHOOT,
            priority: 1,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:straddler_idle",
        "alexsmobs:straddler_hurt",
        "alexsmobs:straddler_hurt",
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
mod tests {
    use super::*;
    #[test]
    fn launch_timing_and_strafe() {
        let mut s = State::default();
        for _ in 0..19 {
            s.observe(true, 100.);
        }
        assert_eq!(s.strafe, -1);
        s.observe(true, 63.);
        assert_eq!(s.strafe, 0);
        assert!(s.backwards);
        let ticks: Vec<_> = (0..30).map(|_| s.advance().unwrap()).collect();
        assert_eq!(ticks[2], 2);
        assert_eq!(ticks[20], 20);
        assert!(s.launch.is_none());
        s.observe(false, 100.);
        assert_eq!(s.see, -1);
        assert_eq!(s.strafe, -1);
    }
    #[test]
    fn launch_velocity_and_lava_motion() {
        let v = aim([0., 0., 0.], [10., 1.1_f32 as f64, 0.]);
        assert!((v[0].hypot(v[1]) - 2.).abs() < 1e-9);
        assert!((v[1] / v[0] - 0.2).abs() < 1e-6);
        assert!((speed(true, true) - 0.03).abs() < 1e-6);
        let (m, ground) = float_motion([1., -0.4, 2.], 0.25);
        assert!(ground && m[1].abs() < 1e-9);
        let (m, ground) = float_motion([1., -0.4, 2.], 1.5);
        assert!(!ground && (m[1] - 0.2).abs() < 1e-6);
        assert_eq!(bounce_axis([1., 0.5, 0.5], Pos { x: 1, y: 0, z: 0 }), 0);
    }
}
