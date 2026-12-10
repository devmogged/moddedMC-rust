//! Warped Mosco behaviour from Alex's Mobs 1.22.9.
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, MobsExtension},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:warped_mosco";
pub const MELEE: u64 = 63061;
pub const WANDER: u64 = 63062;
const WIDTH: f64 = 1.99_f32 as f64;
const HEIGHT: f64 = 3.25;
pub(super) const MIXTURE: &str = "alexsmobs:warped_mixture";

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Attack {
    #[default]
    None,
    PunchLeft,
    PunchRight,
    Slam,
    Suck,
    Spit,
}
impl Attack {
    fn length(self) -> u16 {
        match self {
            Self::None => 0,
            Self::PunchLeft | Self::PunchRight => 25,
            Self::Slam => 35,
            Self::Suck | Self::Spit => 60,
        }
    }
    fn melee(roll: u64, mounted: bool) -> Self {
        match roll {
            0 => Self::PunchLeft,
            1 => Self::PunchRight,
            2 => Self::Slam,
            _ if mounted => Self::Slam,
            _ => Self::Suck,
        }
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    attack: Attack,
    tick: u16,
    flying: bool,
    flying_ticks: u32,
    up_ticks: u32,
    dash_cooldown: u16,
    sound_tick: u16,
    destination: Option<[f64; 3]>,
    far_target: Option<[f64; 3]>,
    flight_target: bool,
    player_target: Option<(i32, [u8; 16])>,
    unseen: u8,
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
    fn start(&mut self, attack: Attack) {
        if self.attack != attack {
            self.attack = attack;
            self.tick = 0;
        }
    }
    fn advance(&mut self) {
        if self.attack != Attack::None {
            self.tick += 1;
            if self.tick >= self.attack.length() {
                self.start(Attack::None);
            }
        }
    }
    fn spit_due(&self) -> bool {
        self.attack == Attack::Spit && matches!(self.tick, 10 | 20 | 30 | 40)
    }
}
fn ranged(health: f32, max: f32) -> bool {
    // The Java second branch compares health with half of itself, so cannot trigger for a living mob.
    health < (max * 0.25).floor()
}
fn pos([x, y, z]: [f64; 3]) -> Pos {
    Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}
fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn ground(world: World<'_>, mut p: Pos) -> Pos {
    while p.y > -62
        && world.block_solid(p) == Some(false)
        && world.fluid_id(p).is_none_or(|f| f == "minecraft:empty")
    {
        p.y -= 1;
    }
    p
}
fn grounding_destination(
    origin: [f64; 3],
    radial_ground: Pos,
    mut solid: impl FnMut(Pos) -> Option<bool>,
    mut visible: impl FnMut([f64; 3]) -> bool,
) -> Option<[f64; 3]> {
    if radial_ground.y == -62 {
        return Some(origin);
    }
    let mut p = pos(origin);
    while p.y > -62 && solid(p) == Some(false) {
        p.y -= 1;
    }
    visible(center(Pos { y: p.y + 1, ..p })).then_some(center(p))
}
fn over_liquid(world: World<'_>, mut p: Pos) -> bool {
    while p.y > 2 && is_air(world, p) {
        p.y -= 1;
    }
    world.fluid_id(p).is_some_and(|f| f != "minecraft:empty")
}
fn is_air(world: World<'_>, p: Pos) -> bool {
    let mut state = [0];
    world.read(&[p], &mut state)
        && content::require().is_ok_and(|c| {
            c.describe_state(state[0]).is_some_and(|id| {
                matches!(
                    id.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
        })
}
fn clear(world: World<'_>, mob: Entity<'_>, to: [f64; 3]) -> bool {
    mob.view().is_some_and(|v| {
        let mut from = v.position;
        from[1] += mob.eye_height().unwrap_or(HEIGHT * 0.85);
        world
            .raycast(from, to, Some(mob.id()))
            .is_some_and(|(block, _)| block.is_none())
    })
}
fn steer(mob: Entity<'_>, target: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else { return };
    let length = dist2(v.position, target).sqrt();
    let size = mob.body().map_or((WIDTH * 2. + HEIGHT) / 3., |b| {
        (0..3).map(|i| b.max[i] - b.min[i]).sum::<f64>() / 3.
    });
    if length < size {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: v.motion.map(|x| x * 0.5),
            ..Default::default()
        });
        return;
    }
    let motion = std::array::from_fn(|i| {
        v.motion[i] + (target[i] - v.position[i]) * speed * f64::from(0.7_f32) * 0.05 / length
    });
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}
fn knockback(mob: Entity<'_>, target: Entity<'_>, power: f64, slam: bool) {
    let (Some(a), Some(b)) = (mob.view(), target.view()) else {
        return;
    };
    if slam && !b.on_ground {
        return;
    }
    let dx = b.position[0] - a.position[0];
    let dz = b.position[2] - a.position[2];
    let mut motion = b.motion;
    if slam {
        let d = (dx * dx + dz * dz).max(0.001);
        motion[0] += dx / d * 2.;
        motion[1] += 0.5;
        motion[2] += dz / d * 2.;
    } else {
        let resist = 1.
            - target
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.)
                .clamp(0., 1.);
        let p = power * resist;
        let d = dx.hypot(dz).max(0.001);
        if p > 0. {
            motion[0] = motion[0] * 0.5 + dx / d * p;
            motion[2] = motion[2] * 0.5 + dz / d * p;
            if b.on_ground {
                motion[1] = (motion[1] * 0.5 + p).min(0.4);
            }
        }
        // The extra lift uses the Mosco's resistance, not the victim's.
        motion[1] += (1.
            - mob
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(1.))
        .clamp(0., 1.)
            * power
            * f64::from(0.45_f32);
    }
    target.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion,
        ..Default::default()
    });
}
pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(
        damage,
        "minecraft:fall"
            | "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:lava"
            | "minecraft:hot_floor"
    ) && !tags::require().is_ok_and(|t| t.contains("damage_type", "minecraft:is_fire", damage))
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/warped_mosco");
    }
}
fn targetable(m: mobs::Mobs, e: Entity<'_>) -> bool {
    let kind = m.kind(e).unwrap_or_else(|| e.registry_id());
    tags::require()
        .is_ok_and(|t| t.contains("entity_type", "alexsmobs:crimson_mosquito_targets", kind))
}

fn slam_effects(world: World<'_>, mob: Entity<'_>) {
    let (Some(v), Ok(fx)) = (mob.view(), effects::require()) else {
        return;
    };
    for _ in 0..4 {
        for i in 0..(20 + random(12)) {
            let angle = f64::from(v.body_yaw).to_radians() + i as f64;
            let x = v.position[0] - 2.3 * angle.sin();
            let z = v.position[2] + 2.3 * angle.cos();
            let p = ground(world, pos([x, v.position[1], z]));
            let mut state = [0];
            if world.block_solid(p) == Some(true) && world.read(&[p], &mut state) {
                fx.particles_with_options(
                    world,
                    "minecraft:block",
                    [x, f64::from(p.y) + 0.8, z],
                    [gaussian() * 0.07, gaussian() * 0.07, gaussian() * 0.07],
                    1.,
                    0,
                    effects::ParticleOption::Block(state[0]),
                    None,
                );
            }
        }
    }
}
pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return;
    };
    let mut s = State::load(mob);
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(mob, native_goal_kind::SWIM, 0, 1., "");
        g.add(mob, native_goal_kind::REVENGE, 1, 1., "");
        g.add(
            mob,
            native_goal_kind::LOOK_AT_ENTITY,
            4,
            32.,
            "minecraft:player",
        );
        g.add(mob, native_goal_kind::LOOK_AROUND, 5, 1., "");
    }
    if let Some((id, uuid)) = s.player_target {
        if ai.target(mob) == Some(id) {
            let keep = es
                .with_entity(world, id, |e| {
                    if m.uuid(e) != Some(uuid)
                        || e.flags() & entities::ENTITY_ALIVE == 0
                        || matches!(m.game_mode(e), Some(1 | 3))
                        || !e
                            .view()
                            .is_some_and(|t| dist2(v.position, t.position) <= 128_f64.powi(2))
                    {
                        return false;
                    }
                    if let Ok(g) = mob_ai::require_goal_control() {
                        let flags = g.target_predicates(mob, id);
                        if flags & mob_ai::native_target_predicate::CAN_ATTACK == 0 {
                            return false;
                        }
                        if flags & mob_ai::native_target_predicate::LINE_OF_SIGHT != 0 {
                            s.unseen = 0;
                        } else {
                            s.unseen = s.unseen.saturating_add(1);
                        }
                    }
                    s.unseen <= 60
                })
                .unwrap_or(false);
            if !keep {
                ai.set_target(world, mob, None);
                s.player_target = None;
            }
        } else {
            s.player_target = None;
        }
    }
    let player_roll = random(10) == 0;
    let tagged_roll = random(50) == 0;
    if ai.target(mob).is_none()
        && (player_roll || tagged_roll)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        let nearest = es
            .entities_matching(
                world,
                v.position.map(|x| x - 128.),
                v.position.map(|x| x + 128.),
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            )
            .into_iter()
            .filter_map(|id| {
                es.with_entity(world, id, |e| {
                    let player = e.registry_id() == "minecraft:player";
                    let flags = g.target_predicates(mob, id);
                    (e.flags() & entities::ENTITY_ALIVE != 0
                        && ((player
                            && player_roll
                            && !matches!(m.game_mode(e), Some(1 | 3))
                            && flags & mob_ai::native_target_predicate::LINE_OF_SIGHT != 0)
                            || (!player && tagged_roll && targetable(m, e)))
                        && !m.allied(mob, e)
                        && flags & mob_ai::native_target_predicate::CAN_ATTACK != 0)
                        .then(|| {
                            Some((
                                id,
                                player,
                                dist2(e.view()?.position, v.position),
                                m.uuid(e)?,
                            ))
                        })
                        .flatten()
                })
                .flatten()
            })
            .filter(|(_, _, d, _)| *d <= 128_f64.powi(2))
            .min_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.total_cmp(&b.2)));
        if let Some((id, player, _, uuid)) = nearest
            && ai.set_target(world, mob, Some(id))
        {
            s.player_target = player.then_some((id, uuid));
            s.unseen = 0;
        }
    }
    if let Some(id) = ai.target(mob) {
        let same = es
            .with_entity(world, id, |e| {
                matches!(m.kind(e), Some(KIND | "alexsmobs:crimson_mosquito"))
            })
            .unwrap_or(false);
        if same {
            ai.set_target(world, mob, None);
        }
    }
    if s.flying {
        if s.sound_tick == 0
            && let Ok(fx) = effects::require()
        {
            fx.play_sound(world, v.position, "alexsmobs:mosquito_loop", 5, 1., 0.3);
        }
        s.sound_tick = (s.sound_tick + 1) % 101;
        s.flying_ticks += 1;
        if mob.vehicle().is_some() || !m.passengers(mob).is_empty() {
            s.flying = false;
        }
    } else {
        s.flying_ticks = 0;
    }
    m.set_no_gravity(mob, s.flying);
    if m.movement_collided(mob) == Some(true)
        && m.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true)
        && let (Some(b), Ok(c), Ok(t)) = (mob.body(), content::require(), tags::require())
    {
        let min = pos(b.min.map(|x| x - 0.2));
        let max = pos(b.max.map(|x| x + 0.2));
        let mut broke = false;
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    let p = Pos { x, y, z };
                    let mut block = [0];
                    if world.read(&[p], &mut block)
                        && c.describe_state(block[0]).is_some_and(|id| {
                            t.contains(
                                "block",
                                "alexsmobs:warped_mosco_breakables",
                                id.split('[').next().unwrap_or(&id),
                            )
                        })
                    {
                        broke |= world.destroy(p, true);
                    }
                }
            }
        }
        if !broke && v.on_ground {
            let mut motion = v.motion;
            motion[1] = 0.42;
            mob.change(&EntityChange {
                mask: entities::SET_MOTION,
                motion,
                ..Default::default()
            });
        }
    }
    if let Some(id) = ai.target(mob) {
        es.with_entity(world, id, |target| {
            let Some(tv) = target.view() else { return };
            if dist2(v.position, tv.position) < 4.7_f64.powi(2) {
                if s.attack == Attack::Suck && s.tick == 3 {
                    target.start_riding(mob.id(), true);
                }
                if matches!(s.attack, Attack::PunchLeft | Attack::PunchRight) && s.tick == 13 {
                    target.hurt_by(
                        mob.id(),
                        "minecraft:mob_attack",
                        mob.attribute_value("minecraft:attack_damage")
                            .unwrap_or(10.) as f32,
                    );
                    knockback(mob, target, 0.9, false);
                }
            }
        });
        if s.attack == Attack::Slam
            && s.tick == 19
            && let Some(b) = mob.body()
        {
            for id in es.entities_matching(
                world,
                b.min.map(|x| x - 5.),
                b.max.map(|x| x + 5.),
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            ) {
                es.with_entity(world, id, |e| {
                    if e.view().is_some_and(|v| v.kind & abi::ENTITY_LIVING != 0)
                        && m.kind(e) != Some(KIND)
                        && !m.allied(mob, e)
                    {
                        e.hurt_by(mob.id(), "minecraft:mob_attack", 10. + (unit() * 8.) as f32);
                        knockback(mob, e, 2., true);
                    }
                });
            }
        }
    }
    for (index, id) in m.passengers(mob).into_iter().enumerate() {
        es.with_entity(world, id, |e| {
            if s.attack != Attack::Suck {
                e.stop_riding();
                return;
            }
            let rise = f64::from(s.tick.saturating_sub(10).min(15)) * 0.15 + 0.1;
            m.set_seat_offset(mob, index, [0., rise, 2.]);
            if (i32::from(s.tick) - 10) % 4 == 0 {
                mob.add_effect("minecraft:regeneration", 100, 1, false, true);
                e.hurt_by(
                    mob.id(),
                    "minecraft:mob_attack",
                    mob.attribute_value("minecraft:attack_damage")
                        .unwrap_or(10.) as f32,
                );
            }
        });
    }
    if s.attack == Attack::Slam && s.tick == 19 {
        slam_effects(world, mob);
    }
    if movement_locked(s.attack, s.tick) {
        ai.stop(mob);
    }
    s.advance();
    s.save(mob);
}
fn movement_locked(attack: Attack, tick: u16) -> bool {
    matches!(attack, Attack::Suck | Attack::Slam) && tick > 8
}
pub(super) fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    let s = State::load(mob);
    movement_locked(s.attack, s.tick).then_some([0.; 3])
}
pub fn owns(key: u64) -> bool {
    matches!(key, MELEE | WANDER)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(m), Ok(es), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == MELEE {
            s.up_ticks = 0;
            s.dash_cooldown = 0;
            s.far_target = None;
        } else {
            s.destination = None;
        }
        s.save(mob);
        return false;
    }
    let target = ai.target(mob);
    if key == MELEE {
        if phase != goal_phase::TICK {
            return target.is_some();
        }
        let Some(id) = target else { return false };
        s.dash_cooldown = s.dash_cooldown.saturating_sub(1);
        es.with_entity(world, id, |e| {
            let Some(t) = e.view() else { return };
            let d = dist2(v.position, t.position).sqrt();
            let mut eye = t.position;
            eye[1] += e.eye_height().unwrap_or(1.6) * 0.6;
            let ranged = m.health(mob).is_some_and(|(h, max)| ranged(h, max));
            let mut aim = t.position;
            aim[1] += e.body().map_or(1.8, |b| b.max[1] - b.min[1]) * 0.6;
            if s.flying || ranged || (d > 12. && clear(world, mob, aim)) {
                s.flying = true;
                s.up_ticks += 1;
                ai.stop(mob);
                if ranged {
                    if s.far_target.is_none_or(|p| dist2(v.position, p) < 9.) {
                        let radius = 10. + random(8) as f64;
                        let angle = (f64::from(t.head_yaw) + 90. + random(180) as f64).to_radians();
                        let p = center(pos([
                            t.position[0] - radius * angle.sin(),
                            t.position[1] + 1.,
                            t.position[2] + radius * angle.cos(),
                        ]));
                        s.far_target =
                            Some(if dist2(v.position, p) > 30. && clear(world, mob, p) {
                                p
                            } else {
                                center(pos(v.position))
                            });
                    }
                    if let Some(mut p) = s.far_target {
                        p = p.map(|v| v - 0.5);
                        p[1] += e.eye_height().unwrap_or(1.6) * 0.6;
                        steer(mob, p, 3.);
                    }
                    s.start(Attack::Spit);
                    if s.up_ticks.is_multiple_of(30) {
                        m.heal(mob, 1.);
                    }
                    if s.spit_due() {
                        ai.look_at(mob, eye);
                        fire(world, mob, id);
                    }
                } else if s.up_ticks > 20 || d < 6. {
                    steer(mob, eye, 5.);
                } else {
                    steer(mob, [v.position[0], v.position[1] + 3., v.position[2]], 0.5);
                }
            } else if !matches!(s.attack, Attack::Suck | Attack::Slam) || s.tick <= 8 {
                ai.walk_to(mob, t.position, 1.25);
            }
            if s.flying && d < 4.3 {
                if s.dash_cooldown == 0
                    || t.on_ground
                    || e.water_contact().is_some_and(|(water, _, _)| water)
                    || world.fluid_id(pos(t.position)).as_deref() == Some("minecraft:lava")
                {
                    e.hurt_by(mob.id(), "minecraft:mob_attack", 5.);
                    knockback(mob, e, 1., false);
                    s.dash_cooldown = 30;
                }
                if (v.position[1] - f64::from(ground(world, pos(v.position)).y)).abs() < 3.
                    && !over_liquid(world, pos(v.position))
                {
                    s.flying = false;
                    s.flying_ticks += 300;
                }
            } else if !s.flying && d < 4. && s.attack == Attack::None {
                s.start(Attack::melee(random(4), e.vehicle().is_some()));
            }
        });
        m.set_no_gravity(mob, s.flying);
        s.save(mob);
        return true;
    }
    if key != WANDER || target.is_some() || mob.vehicle().is_some() || !m.passengers(mob).is_empty()
    {
        return false;
    }
    match phase {
        goal_phase::CAN_START => {
            if !s.flying && random(30) != 0 {
                return false;
            }
            s.flight_target = over_liquid(world, pos(v.position))
                || if v.on_ground {
                    random(8) == 0
                } else {
                    random(5) > 0 && s.flying_ticks < 200
                };
            if s.flight_target {
                let radius = -9.45 - random(24) as f64;
                let angle = f64::from(v.body_yaw).to_radians()
                    + 3.15
                    + unit() * if random(2) == 0 { 1. } else { -1. };
                let p = ground(
                    world,
                    pos([
                        v.position[0] - radius * angle.sin(),
                        v.position[1],
                        v.position[2] + radius * angle.cos(),
                    ]),
                );
                if s.flying_ticks >= 50 && !over_liquid(world, pos(v.position)) {
                    s.destination = grounding_destination(
                        v.position,
                        p,
                        |p| world.block_solid(p),
                        |at| clear(world, mob, at),
                    );
                } else {
                    let height = if v.position[1] - f64::from(p.y) > 8. {
                        4 + random(10) as i32
                    } else {
                        1 + random(6) as i32
                    };
                    let at = center(Pos {
                        y: p.y + height,
                        ..p
                    });
                    s.destination =
                        (clear(world, mob, at) && dist2(v.position, at) > 1.).then_some(at);
                }
            } else {
                s.destination = (0..10).find_map(|_| {
                    let p = pos([
                        v.position[0] + random(41) as f64 - 20.,
                        v.position[1] + random(15) as f64 - 7.,
                        v.position[2] + random(41) as f64 - 20.,
                    ]);
                    (world.block_solid(Pos { y: p.y - 1, ..p }) == Some(true)
                        && world.block_solid(p) == Some(false))
                    .then_some(center(p))
                });
            }
            s.save(mob) && s.destination.is_some()
        }
        goal_phase::START | goal_phase::TICK => {
            if let Some(p) = s.destination {
                if s.flight_target {
                    s.flying = true;
                    steer(mob, p, 1.);
                } else {
                    ai.walk_to(mob, p, 1.);
                }
                if v.on_ground && (!s.flight_target || s.flying_ticks > 10) {
                    s.flying = false;
                }
                m.set_no_gravity(mob, s.flying);
                s.save(mob);
                true
            } else {
                false
            }
        }
        goal_phase::CONTINUE => {
            if s.flight_target {
                s.flying
                    && s.destination.is_some_and(|p| dist2(v.position, p) > 20.)
                    && m.movement_collided(mob) != Some(true)
            } else {
                ai.navigating(mob)
            }
        }
        _ => true,
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::items::require()?.require_crafting_remainder()?;
    let m = mobs::require()?;
    for extension in [
        MobsExtension::Taming,
        MobsExtension::PetsSeats,
        MobsExtension::MovementCollision,
        MobsExtension::ControlledProjectiles,
    ] {
        m.require_extension(extension)?;
    }
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    effects::require()?.require_particle_options()?;
    super::hemolymph::require()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.register_criterion_trigger(reg, MOSQUITO_SICK)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:husk",
            attributes: &[
                ("minecraft:max_health", 100.),
                ("minecraft:follow_range", 128.),
                ("minecraft:attack_damage", 10.),
                ("minecraft:armor", 10.),
                ("minecraft:knockback_resistance", 1.),
                ("minecraft:armor_toughness", 2.),
                ("minecraft:movement_speed", 0.3),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [WIDTH as f32, HEIGHT as f32, (HEIGHT * 0.85) as f32],
        false,
        "",
    )?;
    // Upstream default biome list is empty: eggs and mosquito conversion only.
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority) in [(MELEE, 0), (WANDER, 4)] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls: goal_control::MOVE,
            },
        )?;
    }
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:warped_mosco_idle",
        "alexsmobs:warped_mosco_hurt",
        "alexsmobs:warped_mosco_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    let defaults = fastnbt::to_bytes(&super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("minecraft:paper".into()),
        ),
        (
            "components".into(),
            fastnbt::Value::Compound(std::collections::HashMap::from([
                ("minecraft:max_stack_size".into(), fastnbt::Value::Int(1)),
                (
                    "minecraft:rarity".into(),
                    fastnbt::Value::String("rare".into()),
                ),
            ])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    moddedmc_api::items::require_defaults()
        .map_err(missing)?
        .add_item(
            reg,
            &moddedmc_api::items::Item {
                id: MIXTURE,
                display_name: "Warped Mixture",
                carrier: "minecraft:paper",
                model: "minecraft:item/potion",
            },
            &defaults,
        )?;
    moddedmc_api::items::require()
        .map_err(missing)?
        .crafting_remainder(reg, MIXTURE, "minecraft:glass_bottle")?;
    Ok(())
}

fn unit() -> f64 {
    (random(1 << 24) as f64 + 1.) / ((1 << 24) as f64 + 1.)
}
fn gaussian() -> f64 {
    (-2. * unit().ln()).sqrt() * (std::f64::consts::TAU * unit()).cos()
}
fn aim(from: [f64; 3], center: [f64; 3], target: [f64; 3]) -> [f64; 3] {
    let dx = target[0] - center[0];
    let dz = target[2] - center[2];
    let lift = ((dx * dx + dz * dz) as f32).sqrt() * 0.2;
    let delta = [dx, target[1] - from[1] + f64::from(lift), dz];
    let length = delta.iter().map(|x| x * x).sum::<f64>().sqrt();
    if length > 0. {
        delta.map(|x| x / length * 1.5)
    } else {
        [0.; 3]
    }
}
fn fire(world: World<'_>, mob: Entity<'_>, target: i32) {
    let (Ok(m), Ok(es), Some(v)) = (mobs::require(), entities::require(), mob.view()) else {
        return;
    };
    let Some(shooter) = m.uuid(mob) else { return };
    let Some(at) = es
        .with_entity(world, target, |e| {
            let mut p = e.view()?.position;
            p[1] += e.body().map_or(1.8, |b| b.max[1] - b.min[1]) / 3.;
            Some(p)
        })
        .flatten()
    else {
        return;
    };
    let yaw = -(at[0] - v.position[0]).atan2(at[2] - v.position[2]);
    mob.change(&EntityChange {
        mask: entities::SET_YAW | entities::SET_BODY_YAW | entities::SET_HEAD_YAW,
        yaw: yaw.to_degrees() as f32,
        body_yaw: yaw.to_degrees() as f32,
        head_yaw: yaw.to_degrees() as f32,
        ..Default::default()
    });
    let offset = (WIDTH + 1.) * 0.35;
    let from = [
        v.position[0] - offset * yaw.sin(),
        v.position[1] + mob.eye_height().unwrap_or(HEIGHT * 0.85) + f64::from(0.2_f32),
        v.position[2] + offset * yaw.cos(),
    ];
    for _ in 0..(2 + random(2)) {
        let velocity =
            aim(from, v.position, at).map(|x| x + gaussian() * f64::from(0.0075_f32) * 5. * 1.5);
        if !super::hemolymph::spawn(world, shooter, from, velocity) {
            return;
        }
        if let Ok(fx) = effects::require() {
            fx.emit_game_event(
                world,
                "minecraft:projectile_shoot",
                v.position,
                Some(mob.id()),
            );
            fx.play_sound(
                world,
                v.position,
                "minecraft:entity.llama.spit",
                5,
                1.,
                (1. + (unit() - unit()) * 0.2) as f32,
            );
        }
    }
}

const SICK_STATE: &str = "alexsmobs:mosco_conversion";
const MOSQUITO_SICK: &str = "alexsmobs:mosquito_sick";
const DRINK_STATE: &str = "alexsmobs:mosco_drink";
const SPIT_STATE: &str = "alexsmobs:mosquito_spit_clock";
const SPIT_POSITION: &str = "alexsmobs:mosquito_spit_position";
const MOSQUITO: &str = "alexsmobs:crimson_mosquito";
const FLIGHT_STATE: &str = "alexsmobs:mosquito_flight";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct MosquitoFlight {
    flying: bool,
    ticks: i32,
    sound_tick: u8,
    destination: Option<[f64; 3]>,
    repellent: Option<[u8; 16]>,
    last_repellent_check: i64,
}

impl MosquitoFlight {
    fn load(mob: Entity<'_>) -> Self {
        mob.opaque_data(FLIGHT_STATE)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, mob: Entity<'_>) {
        if let Ok(bytes) = serde_json::to_vec(self) {
            mob.set_opaque_data(FLIGHT_STATE, &bytes);
        }
    }
}

fn mosquito_dimensions(mob: Entity<'_>, flying: bool) {
    let mode = u8::from(flying);
    if mob.age() == Some(1)
        || mob.opaque_data("alexsmobs:mosquito_geometry").as_deref() != Some(&[mode])
    {
        let [width, height] = if flying { [1.2, 1.8] } else { [1.25, 1.15] };
        if mob.set_mob_dimensions([width, height, height * 0.85]) {
            mob.set_opaque_data("alexsmobs:mosquito_geometry", &[mode]);
        }
    }
}

fn mosquito_ambient(world: World<'_>, mob: Entity<'_>, flying: bool, flight: &mut MosquitoFlight) {
    if flying {
        if flight.sound_tick == 0
            && let (Some(v), Ok(fx)) = (mob.view(), effects::require())
        {
            fx.emit_game_event(world, "minecraft:entity_roar", v.position, Some(mob.id()));
            super::desert::mob_sound(world, mob, "alexsmobs:mosquito_loop", 1.);
        }
        flight.sound_tick = (flight.sound_tick + 1) % 101;
    }
}

fn mosquito_repellent(world: World<'_>, mob: Entity<'_>, flight: &mut MosquitoFlight) -> bool {
    let (Ok(m), Ok(es), Ok(ai), Ok(fx), Some(v), Some(now)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        effects::require(),
        mob.view(),
        world.game_time(),
    ) else {
        return false;
    };
    let repels =
        |other: Entity<'_>| fx.has_effect(other, super::pack6_food::REPELLENT) == Some(true);
    if flight.repellent.is_none() {
        let current = ai.target(mob).and_then(|id| {
            es.with_entity(world, id, |other| {
                (repels(other)
                    && other
                        .view()
                        .is_some_and(|at| dist2(at.position, v.position) < 400.))
                .then(|| m.uuid(other))
                .flatten()
            })
            .flatten()
        });
        flight.repellent = current;
        if flight.repellent.is_none()
            && ai.target(mob).is_none()
            && now.saturating_sub(flight.last_repellent_check) > 50
        {
            flight.last_repellent_check = now;
            flight.repellent = es
                .entities_matching(
                    world,
                    v.position.map(|x| x - 30.),
                    v.position.map(|x| x + 30.),
                    mob.id(),
                    moddedmc_api::entities::ENTITY_HANGING
                        | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                )
                .into_iter()
                .filter_map(|id| {
                    es.with_entity(world, id, |other| {
                        if !repels(other) {
                            return None;
                        }
                        Some((m.uuid(other)?, dist2(other.view()?.position, v.position)))
                    })
                    .flatten()
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(uuid, _)| uuid);
        }
    }
    let threat = flight
        .repellent
        .and_then(|uuid| m.by_uuid(world, &uuid))
        .and_then(|id| {
            es.with_entity(world, id, |other| {
                let at = other.view()?.position;
                (repels(other) && dist2(at, v.position) < 400.).then_some(at)
            })
            .flatten()
        });
    let Some(threat) = threat else {
        flight.repellent = None;
        return false;
    };
    ai.set_target(world, mob, None);
    ai.clear_retaliation(mob);
    if mob.vehicle().is_some() {
        mob.stop_riding();
    }
    if flight
        .destination
        .is_none_or(|at| dist2(at, v.position) < 9.)
        || random(40) == 0
    {
        flight.destination = ai.sample_land_pos(mob, 8, 4, Some(threat)).map(|mut at| {
            at[1] += 1.;
            at
        });
    }
    if let Some(at) = flight.destination {
        steer(mob, at, 1.2);
    }
    flight.flying = true;
    m.set_no_gravity(mob, true);
    true
}

fn mosquito_idle(world: World<'_>, mob: Entity<'_>, flight: &mut MosquitoFlight) {
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    if flight.ticks < 0 {
        flight.ticks += 1;
    }
    if !flight.flying && v.on_ground && flight.ticks >= 0 && random(5) == 0 {
        flight.flying = true;
        let offset = || (random(1 << 16) as f64 / 32768. - 1.) * 0.2;
        mob.change(&EntityChange {
            mask: entities::SET_MOTION | entities::SET_ON_GROUND,
            motion: [
                v.motion[0] + offset(),
                v.motion[1] + 0.5,
                v.motion[2] + offset(),
            ],
            on_ground: false,
            ..Default::default()
        });
    }
    if flight.flying {
        flight.ticks = flight.ticks.saturating_add(1);
        if flight.ticks > 200 && v.on_ground {
            flight.flying = false;
            flight.ticks = -150 - random(200) as i32;
            flight.destination = None;
        } else {
            if flight
                .destination
                .is_none_or(|at| dist2(at, v.position) <= 2.4)
                || mob.horizontal_collision() == Some(true)
            {
                let radius = 1. + random(5) as f64;
                let angle = f64::from(v.body_yaw).to_radians()
                    + 3.15
                    + (random(1 << 16) as f64 / 65536.) * if random(2) == 0 { -1. } else { 1. };
                let mut pos = Pos {
                    x: (v.position[0] - radius * angle.sin()).floor() as i32,
                    y: (v.position[1] + 2.).floor() as i32,
                    z: (v.position[2] + radius * angle.cos()).floor() as i32,
                };
                while pos.y > 1
                    && super::pack5::block_at(world, pos).is_some_and(|block| {
                        matches!(
                            block.as_str(),
                            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                        )
                    })
                {
                    pos.y -= 1;
                }
                pos.y = pos.y.saturating_add(1 + random(6) as i32);
                let at = [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 0.5,
                    f64::from(pos.z) + 0.5,
                ];
                flight.destination =
                    (dist2(at, v.position) > 6. && clear(world, mob, at)).then_some(at);
            }
            if let Some(at) = flight.destination {
                steer(mob, at, 1.);
            }
        }
    }
    m.set_no_gravity(mob, flight.flying);
}

fn mosquito_state(mob: Entity<'_>) -> super::MobNbt {
    mob.data(MOSQUITO)
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
        .unwrap_or_default()
}

fn mosquito_scale_tick(mut scale: f32, mut shrinking: bool, sick: Option<u16>) -> (f32, bool) {
    if shrinking {
        if scale > 0.4 {
            scale -= 0.1;
        }
    } else if scale < 1.0 && sick.is_none() {
        scale += 0.05;
    }
    if sick.is_some_and(|ticks| ticks > 100) {
        shrinking = false;
        scale += 0.015;
    }
    (scale, shrinking)
}

fn update_mosquito_scale(mob: Entity<'_>, sick: Option<u16>) {
    use fastnbt::Value;
    let mut state = mosquito_state(mob);
    let scale = match state.get("MosquitoScale") {
        Some(Value::Float(n)) if n.is_finite() && *n > 0. => *n,
        _ => 1.,
    };
    let shrinking = matches!(state.get("Shrinking"), Some(Value::Byte(1)));
    let (next, shrink) = mosquito_scale_tick(scale, shrinking, sick);
    if (next, shrink) != (scale, shrinking) {
        state.insert("MosquitoScale".into(), Value::Float(next));
        state.insert("Shrinking".into(), Value::Byte(i8::from(shrink)));
        if !fastnbt::to_bytes(&state).is_ok_and(|b| mob.set_data(MOSQUITO, &b)) {
            return;
        }
    }
    apply_mosquito_scale(mob, next);
}

pub(super) fn apply_mosquito_scale(mob: Entity<'_>, scale: f32) {
    // Stock clients use the native scale attribute; unlike the source renderer,
    // this also scales the carrier's collision box.
    if mob
        .attribute_value("minecraft:scale")
        .is_some_and(|n| (n - f64::from(scale)).abs() > 1e-6)
        && let Ok(health) = mobs::require_health()
    {
        health.set_attribute(mob, "minecraft:scale", f64::from(scale));
    }
}

fn blood_level(state: &super::MobNbt) -> i32 {
    match state.get("BloodLevel") {
        Some(fastnbt::Value::Int(n)) => (*n).clamp(0, 4),
        _ => 0,
    }
}

fn save_blood(mob: Entity<'_>, mut state: super::MobNbt, blood: i32) {
    state.insert("BloodLevel".into(), fastnbt::Value::Int(blood));
    if let Ok(bytes) = fastnbt::to_bytes(&state) {
        mob.set_data(MOSQUITO, &bytes);
    }
}

// Arrival starts a five-tick charge; leaving the position does not cancel it.
fn spit_clock(clock: u16, arrived: bool, can_fire: bool) -> (u16, bool) {
    match clock {
        0 if arrived && can_fire => (20, false),
        0 => (0, false),
        16 => (15, can_fire),
        n => (n - 1, false),
    }
}

fn firing_position(
    origin: [f64; 3],
    target: [f64; 3],
    head_yaw: f32,
    radius: f64,
    angle_offset: f64,
    visible: impl FnOnce([f64; 3]) -> bool,
) -> [f64; 3] {
    let angle = (f64::from(head_yaw) + 90. + angle_offset).to_radians();
    let candidate = center(pos([
        target[0] - radius * angle.sin(),
        target[1] + 1.,
        target[2] + radius * angle.cos(),
    ]));
    if dist2(origin, candidate) > 30. && visible(candidate) {
        candidate
    } else {
        center(pos(origin))
    }
}

fn saved_firing_position(mob: Entity<'_>) -> Option<[f64; 3]> {
    let state: super::MobNbt = fastnbt::from_bytes(&mob.data(SPIT_POSITION)?).ok()?;
    let coordinate = |key| match state.get(key)? {
        fastnbt::Value::Double(n) if n.is_finite() => Some(*n),
        _ => None,
    };
    Some([coordinate("X")?, coordinate("Y")?, coordinate("Z")?])
}

fn save_firing_position(mob: Entity<'_>, destination: [f64; 3]) {
    let state = super::MobNbt::from([
        ("X".into(), fastnbt::Value::Double(destination[0])),
        ("Y".into(), fastnbt::Value::Double(destination[1])),
        ("Z".into(), fastnbt::Value::Double(destination[2])),
    ]);
    if let Ok(bytes) = fastnbt::to_bytes(&state) {
        mob.set_data(SPIT_POSITION, &bytes);
    }
}

fn mosquito_fly(mob: Entity<'_>, destination: [f64; 3], target: [f64; 3]) {
    let (Ok(m), Ok(ai), Some(v), Some(body)) =
        (mobs::require(), mob_ai::require(), mob.view(), mob.body())
    else {
        return;
    };
    ai.stop(mob);
    m.set_no_gravity(mob, true);
    let length = dist2(v.position, destination).sqrt();
    let size = (0..3).map(|i| body.max[i] - body.min[i]).sum::<f64>() / 3.;
    let motion = if length < size.max(1e-6) {
        v.motion.map(|n| n * 0.5)
    } else {
        std::array::from_fn(|i| v.motion[i] + (destination[i] - v.position[i]) * 0.05 / length)
    };
    let yaw = -(target[0] - v.position[0])
        .atan2(target[2] - v.position[2])
        .to_degrees() as f32;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION
            | entities::SET_YAW
            | entities::SET_BODY_YAW
            | entities::SET_HEAD_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..Default::default()
    });
}

fn mosquito_spit(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return;
    };
    let state = mosquito_state(mob);
    let blood = blood_level(&state);
    let target = ai.target(mob).filter(|id| *id != mob.id()).and_then(|id| {
        es.with_entity(world, id, |e| {
            if !mosquito_victim(m, e) {
                return None;
            }
            let target = e.view()?;
            let mut at = target.position;
            at[1] += e.body().map_or(1.8, |b| b.max[1] - b.min[1]) / 3.;
            Some((target, at))
        })
        .flatten()
    });
    let can_fire = blood > 0 && mob.vehicle().is_none() && target.is_some();
    let arrived = if can_fire && let Some((target, _)) = target {
        let destination = saved_firing_position(mob)
            .filter(|p| clear(world, mob, *p))
            .unwrap_or_else(|| {
                let p = firing_position(
                    v.position,
                    target.position,
                    target.head_yaw,
                    (4 + random(5)) as f64,
                    random(180) as f64,
                    |p| clear(world, mob, p),
                );
                save_firing_position(mob, p);
                p
            });
        mosquito_fly(mob, destination, target.position);
        let arrived = dist2(v.position, destination) < 2.5;
        if arrived {
            mob.set_data(SPIT_POSITION, &[]);
        }
        arrived
    } else {
        if saved_firing_position(mob).is_some() {
            mob.set_data(SPIT_POSITION, &[]);
        }
        false
    };
    let clock = counter(mob, SPIT_STATE).unwrap_or(0);
    let (next, fire) = spit_clock(clock, arrived, can_fire);
    if next != clock {
        save_counter(mob, SPIT_STATE, next);
    }
    if !fire {
        return;
    }
    let (Some((_, at)), Some(owner), Some(body)) = (target, m.uuid(mob), mob.body()) else {
        return;
    };
    let yaw = f64::from(mob.view().map_or(v.body_yaw, |current| current.body_yaw)).to_radians();
    let offset = (body.max[0] - body.min[0] + 1.) * 0.35;
    let from = [
        v.position[0] - offset * yaw.sin(),
        v.position[1] + mob.eye_height().unwrap_or(0.85) + f64::from(0.2_f32),
        v.position[2] + offset * yaw.cos(),
    ];
    let velocity =
        aim(from, v.position, at).map(|x| x + gaussian() * f64::from(0.0075_f32) * 10. * 1.5);
    if !super::hemolymph::spawn_blood(world, owner, from, velocity) {
        return;
    }
    save_blood(mob, state, blood - 1);
    if let Ok(fx) = effects::require() {
        fx.emit_game_event(
            world,
            "minecraft:projectile_shoot",
            v.position,
            Some(mob.id()),
        );
        fx.play_sound(
            world,
            v.position,
            "minecraft:entity.llama.spit",
            5,
            1.,
            (1. + (unit() - unit()) * 0.2) as f32,
        );
    }
}
fn counter(mob: Entity<'_>, key: &str) -> Option<u16> {
    let data: super::MobNbt = fastnbt::from_bytes(&mob.data(key)?).ok()?;
    match data.get("Ticks")? {
        fastnbt::Value::Int(n) => u16::try_from(*n).ok(),
        _ => None,
    }
}
fn save_counter(mob: Entity<'_>, key: &str, ticks: u16) -> bool {
    let data = super::MobNbt::from([("Ticks".into(), fastnbt::Value::Int(i32::from(ticks)))]);
    fastnbt::to_bytes(&data).is_ok_and(|b| mob.set_data(key, &b))
}
fn sick_ticks(mob: Entity<'_>) -> Option<u16> {
    counter(mob, SICK_STATE)
}
pub(super) fn feed_mixture(
    click: &mut moddedmc_api::interaction::UseMob<'_>,
    mob: Entity<'_>,
    held: Option<&str>,
) -> moddedmc_api::interaction::UseResult {
    use moddedmc_api::interaction::UseResult;
    if held != Some(MIXTURE) || click.stack.count() == 0 || sick_ticks(mob).is_some() {
        return UseResult::Pass;
    }
    if !save_counter(mob, SICK_STATE, 0) {
        return UseResult::Fail;
    }
    if let (Some(v), Ok(stacks)) = (mob.view(), moddedmc_api::stacks::require()) {
        let bottle = super::MobNbt::from([
            (
                "id".into(),
                fastnbt::Value::String("minecraft:glass_bottle".into()),
            ),
            ("count".into(), fastnbt::Value::Int(1)),
        ]);
        if let Ok(bytes) = fastnbt::to_bytes(&bottle) {
            stacks.spawn(click.world, v.position, [0.; 3], &bytes);
        }
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    UseResult::Success
}
fn conversion_due(ticks: u16) -> bool {
    ticks > 160
}
pub(super) fn mosquito_tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Some(v)) = (mobs::require(), entities::require(), mob.view()) else {
        return;
    };
    if mob.flags() & entities::ENTITY_ALIVE == 0 {
        return;
    }
    if mob.age() == Some(1)
        && let Ok(goals) = mob_ai::require_goal_control()
    {
        use mob_ai::native_goal_kind as native;
        goals.add(mob, native::REVENGE, 1, 1., "");
        goals.add(mob, native::LOOK_AT_ENTITY, 4, 32., "minecraft:player");
        goals.add(mob, native::LOOK_AROUND, 5, 1., "");
    }
    let sick = sick_ticks(mob).map(|ticks| ticks.saturating_add(1));
    update_mosquito_scale(mob, sick);
    let Some(ticks) = sick else {
        let mut flight = MosquitoFlight::load(mob);
        if mosquito_repellent(world, mob, &mut flight) {
            mosquito_dimensions(mob, true);
            mosquito_ambient(world, mob, true, &mut flight);
            flight.save(mob);
            return;
        }
        mosquito_spit(world, mob);
        mosquito_feed(world, mob, v.position);
        if mob.vehicle().is_some() {
            flight.flying = false;
            flight.ticks = -15;
            flight.destination = None;
        } else if mob_ai::require().is_ok_and(|ai| ai.target(mob).is_some()) {
            flight.flying = true;
            flight.ticks = flight.ticks.saturating_add(1);
            flight.destination = None;
        } else {
            mosquito_idle(world, mob, &mut flight);
        }
        mosquito_dimensions(mob, flight.flying);
        mosquito_ambient(world, mob, flight.flying, &mut flight);
        flight.save(mob);
        return;
    };
    mosquito_dimensions(mob, false);
    m.set_no_gravity(mob, false);
    if !save_counter(mob, SICK_STATE, ticks) {
        return;
    }
    if mob.vehicle().is_none()
        && let Ok(ai) = mob_ai::require()
    {
        ai.set_target(world, mob, None);
    }
    if conversion_due(ticks)
        && let Some(id) = m.spawn(world, KIND, v.position)
    {
        es.with_entity(world, id, |new| {
            new.change(&EntityChange {
                mask: entities::SET_YAW | entities::SET_HEAD_YAW | entities::SET_BODY_YAW,
                yaw: v.yaw,
                head_yaw: v.head_yaw,
                body_yaw: v.body_yaw,
                ..Default::default()
            });
            if !mob.discard() {
                new.discard();
            } else if let Ok(fx) = effects::require() {
                fx.particles(
                    world,
                    "minecraft:explosion",
                    v.position,
                    [0.8, 1.7, 0.8],
                    0.02,
                    27,
                );
            }
        });
    }
}

fn transformation_hit(mungus: bool, triggers: &[String], kind: &str) -> Option<(f32, bool)> {
    if mungus {
        Some((7., true))
    } else if triggers.iter().any(|trigger| trigger == kind) {
        Some((2., false))
    } else {
        None
    }
}

fn mosquito_victim(m: mobs::Mobs, e: Entity<'_>) -> bool {
    e.flags() & entities::ENTITY_ALIVE != 0
        && e.view()
            .is_some_and(|v| v.kind & entities::ENTITY_LIVING != 0)
        && !matches!(m.game_mode(e), Some(1 | 3))
        && !matches!(m.kind(e), Some(MOSQUITO | KIND))
        && !effects::require()
            .is_ok_and(|fx| fx.has_effect(e, "alexsmobs:mosquito_repellent") == Some(true))
}

fn drink_step(ticks: u16, blood: i32, damaged: bool) -> (i32, bool) {
    let blood = if damaged { (blood + 1).min(4) } else { blood };
    (blood, blood >= 4 || ticks > 81)
}

fn mosquito_feed(world: World<'_>, mob: Entity<'_>, position: [f64; 3]) {
    let (Ok(m), Ok(es), Ok(ai)) = (mobs::require(), entities::require(), mob_ai::require()) else {
        return;
    };
    let (enabled, triggers) = super::config::warped_mosco_transformation();
    let hit = |e: Entity<'_>| {
        if e.flags() & entities::ENTITY_ALIVE == 0
            || effects::require().is_ok_and(|fx| {
                fx.effect_instance(e, super::pack6_food::REPELLENT)
                    .is_some()
            })
            || e.view()
                .is_none_or(|v| v.kind & entities::ENTITY_LIVING == 0)
            || matches!(m.game_mode(e), Some(1 | 3))
        {
            return None;
        }
        let kind = m.kind(e).unwrap_or_else(|| e.registry_id());
        let mungus = enabled && kind == super::mungus::KIND && super::mungus::mosco_ready(e);
        transformation_hit(mungus, &triggers, kind)
    };
    let state = mosquito_state(mob);
    let blood = blood_level(&state);
    if let Some(id) = mob.vehicle() {
        m.set_no_gravity(mob, false);
        let ticks = counter(mob, DRINK_STATE).unwrap_or(0).saturating_add(1);
        let finished = es
            .with_entity(world, id, |victim| {
                if !mosquito_victim(m, victim) {
                    return true;
                }
                if let Some(v) = victim.view() {
                    let yaw = f64::from(v.body_yaw).to_radians();
                    m.set_rider_offset(
                        mob,
                        id,
                        [
                            -yaw.sin(),
                            victim.eye_height().unwrap_or(0.) * 0.25,
                            yaw.cos(),
                        ],
                    );
                    mob.change(&EntityChange {
                        mask: entities::SET_MOTION
                            | entities::SET_YAW
                            | entities::SET_BODY_YAW
                            | entities::SET_HEAD_YAW,
                        motion: [0.; 3],
                        yaw: v.yaw,
                        body_yaw: v.body_yaw,
                        head_yaw: v.head_yaw,
                        ..Default::default()
                    });
                }
                let conversion = hit(victim);
                let (damage, disable_explosion) = conversion.unwrap_or((2., false));
                let damaged = ticks.is_multiple_of(20)
                    && victim.hurt_by(mob.id(), "minecraft:mob_attack", damage) == Some(true);
                let (next, done) = drink_step(ticks, blood, damaged);
                if damaged {
                    save_blood(mob, state, next);
                    if let Ok(fx) = effects::require() {
                        fx.emit_game_event(world, "minecraft:eat", position, Some(mob.id()));
                        fx.play_sound(
                            world,
                            position,
                            "minecraft:item.honey_bottle.drink",
                            5,
                            1.,
                            1.,
                        );
                    }
                    if disable_explosion {
                        super::mungus::disable_explosion(victim);
                    }
                    if conversion.is_some() {
                        if sick_ticks(mob).is_none()
                            && save_counter(mob, SICK_STATE, 0)
                            && let Some(body) = mob.body()
                        {
                            let extent = [40., 25., 40.];
                            let min = std::array::from_fn(|i| body.min[i] - extent[i]);
                            let max = std::array::from_fn(|i| body.max[i] + extent[i]);
                            for id in es.entities_matching(
                                world,
                                min,
                                max,
                                mob.id(),
                                moddedmc_api::entities::ENTITY_HANGING
                                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                            ) {
                                es.with_entity(world, id, |entity| {
                                    if m.game_mode(entity).is_some() {
                                        m.fire_criterion_trigger(entity, MOSQUITO_SICK, "{}");
                                    }
                                });
                            }
                        }
                        return true;
                    }
                }
                done
            })
            .unwrap_or(true);
        if finished {
            mob.stop_riding();
            save_counter(mob, DRINK_STATE, 0);
        } else {
            save_counter(mob, DRINK_STATE, ticks);
        }
        return;
    }
    if counter(mob, DRINK_STATE).is_some_and(|ticks| ticks != 0) {
        save_counter(mob, DRINK_STATE, 0);
    }
    let id = ai
        .target(mob)
        .filter(|id| {
            es.with_entity(world, *id, |e| mosquito_victim(m, e))
                .unwrap_or(false)
        })
        .or_else(|| {
            if random(20) != 0 {
                return None;
            }
            es.entities_matching(
                world,
                position.map(|x| x - 16.),
                position.map(|x| x + 16.),
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            )
            .into_iter()
            .filter_map(|id| {
                es.with_entity(world, id, |e| {
                    let v = e.view()?;
                    (mosquito_victim(m, e)
                        && (hit(e).is_some()
                            || targetable(m, e)
                            || (v.kind & entities::ENTITY_PLAYER != 0
                                && clear(world, mob, v.position))))
                    .then_some((id, dist2(v.position, position)))
                })
                .flatten()
            })
            .filter(|(_, d)| *d <= 256.)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
        });
    if let Some(id) = id {
        es.with_entity(world, id, |e| {
            if mosquito_victim(m, e)
                && let Some(v) = e.view()
            {
                ai.set_target(world, mob, Some(id));
                if blood > 0
                    || m.passengers(e).into_iter().any(|passenger| {
                        es.with_entity(world, passenger, |p| m.kind(p) == Some(MOSQUITO))
                            .unwrap_or(false)
                    })
                {
                    if blood == 0 {
                        m.set_no_gravity(mob, false);
                    }
                    return;
                }
                let touching = mob.body().zip(e.body()).is_some_and(|(a, b)| {
                    (0..3).all(|i| a.min[i] - 0.3 < b.max[i] && a.max[i] + 0.3 > b.min[i])
                });
                if touching {
                    if mob.start_riding(id, true) {
                        m.set_no_gravity(mob, false);
                        save_counter(mob, DRINK_STATE, 0);
                    }
                } else {
                    mosquito_fly(mob, v.position, v.position);
                }
            } else {
                ai.set_target(world, mob, None);
                ai.stop(mob);
            }
        });
    } else {
        m.set_no_gravity(mob, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mosquito_scale_follows_growth_shrink_and_sick_phases() {
        let mut scale = 0.2;
        for _ in 0..16 {
            scale = mosquito_scale_tick(scale, false, None).0;
        }
        assert!((scale - 1.).abs() < 1e-5);
        assert_eq!(mosquito_scale_tick(0.4, true, None), (0.4, true));
        assert_eq!(mosquito_scale_tick(0.5, false, Some(100)), (0.5, false));
        let (swollen, shrinking) = mosquito_scale_tick(0.4, true, Some(101));
        assert!(!shrinking);
        assert!((swollen - 0.415).abs() < 1e-5);
    }
    #[test]
    fn mosquito_charge_and_cooldown() {
        let (mut clock, fire) = spit_clock(0, true, true);
        assert!(!fire);
        for _ in 0..4 {
            let (next, fire) = spit_clock(clock, false, true);
            assert!(!fire);
            clock = next;
        }
        assert_eq!(spit_clock(clock, false, true), (15, true));
        assert_eq!(spit_clock(clock, true, false), (15, false));
        assert_eq!(spit_clock(0, false, true), (0, false));
        assert_eq!(spit_clock(0, true, false), (0, false));
    }
    #[test]
    fn mosquito_firing_position_requires_clear_distant_candidate() {
        let origin = [0.5, 10.5, 0.5];
        let target = [20., 10., 0.];
        let selected = firing_position(origin, target, 0., 4., 90., |_| true);
        assert!(dist2(selected, origin) > 30.);
        assert_eq!(
            firing_position(origin, target, 0., 4., 90., |_| false),
            origin
        );
        assert_eq!(
            firing_position(origin, origin, 0., 4., 90., |_| true),
            origin
        );
    }
    #[test]
    fn mosquito_drinks_only_on_accepted_hits_and_dismounts() {
        assert_eq!(drink_step(20, 0, false), (0, false));
        assert_eq!(drink_step(20, 0, true), (1, false));
        assert_eq!(drink_step(80, 3, true), (4, true));
        assert_eq!(drink_step(81, 1, false), (1, false));
        assert_eq!(drink_step(82, 1, false), (1, true));
    }
    #[test]
    fn grounding_uses_current_column_and_checks_above_ground() {
        let origin = [1.25, 70., -2.25];
        let radial = Pos {
            x: 20,
            y: 64,
            z: 30,
        };
        let solid = |p: Pos| Some(p.x == 1 && p.z == -3 && p.y == 60);
        let destination = grounding_destination(origin, radial, solid, |at| {
            dist2(at, [1.5, 61.5, -2.5]) < 1e-6
        })
        .unwrap();
        assert!(dist2(destination, [1.5, 60.5, -2.5]) < 1e-6);
        assert!(grounding_destination(origin, radial, solid, |_| false).is_none());
        let void = Pos { y: -62, ..radial };
        let destination =
            grounding_destination(origin, void, |_| panic!("unexpected scan"), |_| false).unwrap();
        assert!(dist2(destination, origin) < 1e-6);
    }
    #[test]
    fn listed_mosco_triggers_use_normal_drink_damage_independent_of_mungus_flag() {
        let triggers = vec!["minecraft:mooshroom".into(), "alexsmobs:mungus".into()];
        assert_eq!(
            transformation_hit(false, &triggers, "minecraft:mooshroom"),
            Some((2., false))
        );
        assert_eq!(
            transformation_hit(false, &triggers, "alexsmobs:mungus"),
            Some((2., false))
        );
        assert_eq!(
            transformation_hit(true, &triggers, "alexsmobs:mungus"),
            Some((7., true))
        );
        assert_eq!(transformation_hit(false, &triggers, "minecraft:cow"), None);
        assert_eq!(transformation_hit(false, &[], "minecraft:mooshroom"), None);
    }
    #[test]
    fn conversion_boundary() {
        assert!(!conversion_due(160));
        assert!(conversion_due(161));
    }
    #[test]
    fn attacks_have_source_lengths_and_spit_frames() {
        let mut s = State::default();
        s.start(Attack::Spit);
        let mut shots = Vec::new();
        for tick in 0..60 {
            if s.spit_due() {
                shots.push(tick);
            }
            s.advance();
        }
        assert_eq!(shots, [10, 20, 30, 40]);
        assert!(s.attack == Attack::None);
        assert_eq!(Attack::PunchLeft.length(), 25);
        assert_eq!(Attack::Slam.length(), 35);
        assert_eq!(Attack::Suck.length(), 60);
        assert!(Attack::melee(3, true) == Attack::Slam);
        assert!(Attack::melee(3, false) == Attack::Suck);
        assert!(!ranged(25., 100.));
        assert!(ranged(24.99, 100.));
        assert!(!movement_locked(Attack::Slam, 8));
        assert!(movement_locked(Attack::Slam, 9));
        assert!(movement_locked(Attack::Suck, 59));
        assert!(!movement_locked(Attack::Spit, 20));
    }
    #[test]
    fn projectile_arc() {
        let a = aim([0., 1., 0.], [0.; 3], [10., 1., 0.]);
        assert!((a[1] / a[0] - 0.2).abs() < 1e-6);
        assert!((a[0].hypot(a[1]) - 1.5).abs() < 1e-6);
    }
}
