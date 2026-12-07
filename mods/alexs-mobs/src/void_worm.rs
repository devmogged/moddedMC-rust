//! Void Worm head from Alex's Mobs 1.22.9 (EntityVoidWorm).
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::World,
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, MobsExtension},
    stacks::{self, GroundItemTick},
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:void_worm";
pub(super) const SUMMON_BELOW_Y: f64 = -60.;
const SUMMON_TRIGGER: &str = "alexsmobs:void_worm_summon";
pub const ATTACK: u64 = 63101;
pub const IDLE: u64 = 63102;
pub const TARGET: u64 = 63103;
pub const PORTAL: u64 = 63104;
const WIDTH: f64 = 3.4_f32 as f64;
const HEIGHT: f64 = 3.;
const RANGE: f64 = 256.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Mode {
    #[default]
    Circle,
    Rise,
    Fall,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    mode: Mode,
    ticks: u16,
    circle_time: u16,
    jaw: u8,
    destination: Option<[f64; 3]>,
    target: Option<(i32, [u8; 16])>,
    chain: super::worm_parts::Chain,
    splitter: bool,
    split_from: Option<[u8; 16]>,
    speed: Option<f64>,
    portal: Option<PortalPlan>,
    portal_cooldown: u16,
    entered_portal_cooldown: u16,
    idle_portal: Option<u16>,
    still_ticks: u16,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct PortalPlan {
    entry: [f64; 3],
    exit: [f64; 3],
    age: u16,
    transit: u8,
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
    fn reset_circle(&mut self, roll: u64) {
        self.mode = Mode::Circle;
        self.ticks = 0;
        self.circle_time = 60 + roll as u16;
        self.destination = None;
    }
    fn mouth_open(&self) -> bool {
        self.jaw >= 5
    }
    fn advance_circle(&mut self, roll: u64) {
        self.ticks += 1;
        if self.ticks > self.circle_time {
            self.reset_circle(roll);
            self.mode = Mode::Rise;
        }
    }
}

fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
pub(super) fn unit_random() -> f64 {
    random(1 << 24) as f64 / (1 << 24) as f64
}
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let len = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    if len < 1e-9 {
        [0.; 3]
    } else {
        v.map(|x| x / len)
    }
}
pub(super) fn gaussian() -> f64 {
    (-2. * (1. - unit_random()).ln()).sqrt() * (std::f64::consts::TAU * unit_random()).cos()
}
fn shot_interval(health: f32, max: f32, splitter: bool) -> u16 {
    if health < max && !splitter { 15 } else { 40 }
}
fn homing_speed(age: u16) -> Option<f64> {
    (41..80)
        .contains(&age)
        .then(|| (1. - f64::from(age - 40) / 40.).max(0.5) * 1.2_f32 as f64)
}
pub(super) fn factory_payload() -> Option<Vec<u8>> {
    serde_json::to_vec(&Shot::default()).ok()
}

#[derive(Default, Serialize, Deserialize)]
struct Shot {
    worm_shot_owner: [u8; 16],
    velocity: [f64; 3],
    age: u16,
    home_time: u16,
    left_owner: bool,
}
impl Shot {
    fn home_speed(&mut self) -> Option<f64> {
        if self.age <= 40 {
            return None;
        }
        self.home_time = (self.home_time + 1).min(40);
        homing_speed(40 + self.home_time)
    }
}
fn spit(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(fx), Some(v)) = (mobs::require(), effects::require(), mob.view()) else {
        return;
    };
    let Some(owner) = m.uuid(mob) else { return };
    let (sin, cos) = f64::from(v.body_yaw).to_radians().sin_cos();
    let offset = (WIDTH + 1.) * 0.35;
    let from = [
        v.position[0] - offset * sin,
        v.position[1] + 1.,
        v.position[2] + offset * cos,
    ];
    for (x, y) in [(3., 3.), (-3., 3.), (3., -3.), (-3., -3.)] {
        let dir = normalize([x * cos, y + 1.05, x * sin]);
        let velocity = dir.map(|d| (d + gaussian() * 0.0075_f32 as f64 * 3.) * 0.5);
        let shot = Shot {
            worm_shot_owner: owner,
            velocity,
            age: 0,
            home_time: 0,
            left_owner: false,
        };
        if serde_json::to_vec(&shot).is_ok_and(|data| {
            super::gust::spawn_projectile(world, "alexsmobs:void_worm_shot", from, &data)
        }) {
            fx.emit_game_event(
                world,
                "minecraft:projectile_shoot",
                v.position,
                Some(mob.id()),
            );
            fx.play_sound(
                world,
                v.position,
                "minecraft:entity.drowned.shoot",
                5,
                1.,
                (1. + (unit_random() - unit_random()) * 0.2) as f32,
            );
        }
    }
}
pub(super) fn shot_event(event: moddedmc_api::native_entity::Event<'_>, data: &[u8]) -> bool {
    use moddedmc_api::native_entity::Phase;
    let Ok(mut shot) = serde_json::from_slice::<Shot>(data) else {
        return false;
    };
    if event.phase == Phase::Loaded {
        // Java saves the homing progress, but Entity tickCount restarts.
        shot.age = 0;
    } else if event.phase == Phase::Tick {
        if !tick_shot(event.world, event.actor.entity, &mut shot) {
            event.actor.entity.discard();
            return false;
        }
    } else {
        return false;
    }
    if let Ok(data) = serde_json::to_vec(&shot) {
        event.actor.set_data(&data);
    }
    false
}
fn tick_shot(world: World<'_>, actor: Entity<'_>, shot: &mut Shot) -> bool {
    let (Some(v), Ok(m), Ok(es), Ok(ai), Ok(fx)) = (
        actor.view(),
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        effects::require(),
    ) else {
        return false;
    };
    shot.age += 1;
    if shot.age > 400 {
        return false;
    }
    let owner = m.by_uuid(world, &shot.worm_shot_owner);
    if shot.age > 40 {
        let target = owner.and_then(|id| es.with_entity(world, id, |e| ai.target(e)).flatten());
        if let (Some(speed), Some(target)) = (shot.home_speed(), target)
            && let Some(Some(eye)) = es.with_entity(world, target, |e| {
                let mut p = e.view()?.position;
                p[1] += e.eye_height().unwrap_or(1.);
                Some(p)
            })
        {
            shot.velocity =
                normalize(std::array::from_fn(|i| eye[i] - v.position[i])).map(|x| x * speed);
        } else {
            shot.velocity[1] -= 0.09;
        }
    }
    let Some((target, block)) = super::hemolymph::impact(
        world,
        actor,
        v.position,
        shot.velocity,
        &mut shot.left_owner,
        owner,
    ) else {
        return false;
    };
    if target.is_some() || block {
        if let (Some(id), Some(owner)) = (target, owner) {
            es.with_entity(world, owner, |source| {
                if !source
                    .view()
                    .is_some_and(|v| v.kind & (abi::ENTITY_LIVING | abi::ENTITY_PLAYER) != 0)
                {
                    return;
                }
                es.with_entity(world, id, |target| {
                    if !matches!(m.kind(target), Some(KIND | super::worm_parts::VOID))
                        && m.hurt_from(
                            target,
                            actor,
                            source,
                            "minecraft:mob_projectile",
                            (4. * super::config::void_worm_damage_modifier()) as f32,
                        ) == Some(true)
                        && target.registry_id() == "minecraft:player"
                        && let Ok(equipment) = moddedmc_api::equipment::require()
                    {
                        equipment.disable_active_shield(target, 100);
                    }
                });
            });
        }
        fx.emit_game_event(world, "minecraft:entity_die", v.position, Some(actor.id()));
        fx.play_sound(world, v.position, "minecraft:block.glass.break", 5, 1., 0.5);
        return false;
    }
    if !super::hemolymph::can_continue(world, v.position) {
        return false;
    }
    actor.set_position(std::array::from_fn(|i| v.position[i] + shot.velocity[i]));
    shot.velocity = shot.velocity.map(|x| x * f64::from(0.99_f32));
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: shot.velocity,
        ..Default::default()
    });
    true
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
fn clear(world: World<'_>, mob: Entity<'_>, to: [f64; 3]) -> bool {
    mob.view().is_some_and(|v| {
        let mut from = v.position;
        from[1] += mob.eye_height().unwrap_or(2.55);
        world
            .raycast(from, to, Some(mob.id()))
            .is_some_and(|(b, _)| b.is_none())
    })
}
fn destination(
    world: World<'_>,
    mob: Entity<'_>,
    around: [f64; 3],
    radius_scale: f64,
    slam: bool,
) -> Option<[f64; 3]> {
    let v = mob.view()?;
    let radius = if slam {
        3. + random(3) as f64
    } else {
        (-9.45 - random(24) as f64) * radius_scale
    };
    let sign = if random(2) == 0 { -1. } else { 1. };
    let angle = f64::from(v.body_yaw).to_radians() + 3.15_f32 as f64 + unit_random() * sign;
    let mut p = pos([
        around[0] + radius * (std::f64::consts::PI + angle).sin(),
        v.position[1],
        around[2] + radius * angle.cos(),
    ]);
    if slam {
        let limit = (v.position[1] + 20. + random(20) as f64).min(256.);
        while f64::from(p.y) < limit && world.block_solid(p) == Some(false) {
            p.y += 1;
        }
    } else {
        while p.y > -63 && world.block_solid(p) == Some(false) {
            p.y -= 1;
        }
        if p.y < -62 {
            p.y += 120 + random(5) as i32;
        }
        p.y += if v.position[1] as i32 - p.y > 8 {
            10 + random(20) as i32
        } else {
            15 + random(10) as i32
        };
    }
    let to = center(p);
    (dist2(v.position, to) > 1. && clear(world, mob, to)).then_some(to)
}
fn steer(mob: Entity<'_>, to: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else { return };
    let d = dist2(v.position, to).sqrt();
    let motion = if d < (WIDTH * 2. + HEIGHT) / 3. {
        v.motion.map(|x| x * 0.5)
    } else {
        let mut velocity =
            std::array::from_fn(|i| v.motion[i] + (to[i] - v.position[i]) * speed * 0.05 / d);
        // FlightMoveController's vertical support uses the movement speed attribute.
        velocity[1] += mob
            .attribute_value("minecraft:movement_speed")
            .unwrap_or(0.3)
            * (to[1] - v.position[1]).clamp(-1., 1.)
            * 0.6_f32 as f64;
        velocity
    };
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}
fn target_priority(kind: &str) -> Option<u8> {
    match kind {
        "minecraft:player" => Some(0),
        "minecraft:ender_dragon" => Some(1),
        _ => None,
    }
}
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(es), Ok(ai), Ok(g), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob_ai::require_goal_control(),
        mob.view(),
    ) else {
        return;
    };
    let valid = |e: Entity<'_>| {
        target_priority(e.registry_id()).is_some()
            && e.flags() & entities::ENTITY_ALIVE != 0
            && !matches!(m.game_mode(e), Some(1 | 3))
            && !m.allied(mob, e)
            && g.target_predicates(mob, e.id()) & abi::native_target_predicate::CAN_ATTACK != 0
            && e.view()
                .is_some_and(|t| dist2(v.position, t.position) <= RANGE * RANGE)
    };
    if let Some((id, uuid)) = s.target
        && es
            .with_entity(world, id, |e| valid(e) && m.uuid(e) == Some(uuid))
            .unwrap_or(false)
    {
        if ai.target(mob) != Some(id) {
            ai.set_target(world, mob, Some(id));
        }
        return;
    }
    let rolls = [random(10) == 0, random(10) == 0];
    s.target = None;
    if rolls[0] || rolls[1] {
        let mut best = (u8::MAX, RANGE * RANGE);
        for id in es.entities_matching(
            world,
            v.position.map(|x| x - RANGE),
            v.position.map(|x| x + RANGE),
            mob.id(),
            0,
        ) {
            let Some(Some((priority, d, uuid))) = es.with_entity(world, id, |e| {
                let priority = target_priority(e.registry_id())?;
                if !rolls[priority as usize] || !valid(e) {
                    return None;
                }
                Some((priority, dist2(v.position, e.view()?.position), m.uuid(e)?))
            }) else {
                continue;
            };
            if priority < best.0 || (priority == best.0 && d < best.1) {
                best = (priority, d);
                s.target = Some((id, uuid));
            }
        }
    }
    ai.set_target(world, mob, s.target.map(|(id, _)| id));
}
fn launch_delta(dx: f64, dz: f64, huge: bool) -> [f64; 3] {
    let d = (dx * dx + dz * dz).max(0.001);
    let f = if huge { 2. } else { 0.5 };
    [
        dx / d * f,
        if huge { 0.5 } else { 0.2_f32 as f64 },
        dz / d * f,
    ]
}
fn contact(world: World<'_>, mob: Entity<'_>, s: &mut State, attack: bool) -> bool {
    let (Ok(m), Ok(es), Some(v), Some(body)) =
        (mobs::require(), entities::require(), mob.view(), mob.body())
    else {
        return false;
    };
    let mut hit = false;
    for id in es.entities_matching(
        world,
        body.min.map(|x| x - 2.),
        body.max.map(|x| x + 2.),
        mob.id(),
        0,
    ) {
        es.with_entity(world, id, |e| {
            let Some(t) = e.view() else { return };
            if t.kind & abi::ENTITY_LIVING == 0
                || e.flags() & entities::ENTITY_ALIVE == 0
                || m.kind(e) == Some(super::worm_parts::VOID)
                || (m.kind(e) == Some(KIND)
                    && (m.uuid(e).is_some_and(|uuid| s.split_from == Some(uuid))
                        || State::load(e)
                            .split_from
                            .is_some_and(|uuid| m.uuid(mob) == Some(uuid))))
                || m.allied(mob, e)
            {
                return;
            }
            let huge = attack && s.mouth_open();
            if !attack || huge {
                if t.on_ground {
                    let delta = launch_delta(
                        t.position[0] - v.position[0],
                        t.position[2] - v.position[2],
                        huge,
                    );
                    e.change(&EntityChange {
                        mask: entities::SET_MOTION,
                        motion: std::array::from_fn(|i| t.motion[i] + delta[i]),
                        ..Default::default()
                    });
                }
                if huge {
                    let damage = (f64::from(8. + unit_random() as f32 * 8.)
                        * super::config::void_worm_damage_modifier())
                        as f32;
                    e.hurt_by(
                        mob.id(),
                        "minecraft:mob_attack",
                        if e.registry_id() == "minecraft:ender_dragon" {
                            damage * 0.5
                        } else {
                            damage
                        },
                    );
                    hit = true;
                }
            } else {
                s.jaw = 15;
            }
        });
    }
    hit
}
fn boss_progress(health: f32, max: f32) -> f32 {
    if max > 0. {
        (health / max).clamp(0., 1.)
    } else {
        0.
    }
}

fn refresh_boss_bar(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(fx)) = (mobs::require(), effects::require()) else {
        return;
    };
    let (Some(uuid), Some((health, max))) = (m.uuid(mob), m.health(mob)) else {
        return;
    };
    let id = format!("alexsmobs:void_worm/{:032x}", u128::from_be_bytes(uuid));
    fx.tracked_boss_bar(
        world,
        mob,
        &id,
        r#"{"text":"Void Worm"}"#,
        boss_progress(health, max),
        1,
        0,
        effects::boss_bar_flags::DARKEN_SKY,
    );
}

fn random_portal_destination(world: World<'_>, at: [f64; 3]) -> Option<[f64; 3]> {
    let mut result = None;
    let p = pos(at);
    for _ in 0..15 {
        let x = p.x + random(60) as i32 - 30;
        let z = p.z + random(60) as i32 - 30;
        let Some(y) = world.surface_height(x, z, abi::heightmap::MOTION_BLOCKING) else {
            continue;
        };
        let q = Pos {
            x,
            y: y + if y < 10 {
                50 + random(50) as i32
            } else {
                random(30) as i32
            },
            z,
        };
        if super::pack5::block_at(world, q).is_some_and(|id| {
            matches!(
                id.as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            )
        }) {
            result = Some(center(q));
        }
    }
    result
}

fn create_portal(
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut State,
    exit: [f64; 3],
    slam: bool,
) -> bool {
    if s.portal.is_some() || s.portal_cooldown != 0 {
        return false;
    }
    let Some(v) = mob.view() else { return false };
    let (sin, cos) = f64::from(v.yaw).to_radians().sin_cos();
    let (pitch_sin, pitch_cos) = f64::from(v.pitch).to_radians().sin_cos();
    let direction = [-sin * pitch_cos, -pitch_sin, cos * pitch_cos];
    let desired = std::array::from_fn(|i| v.position[i] + direction[i] * 20.);
    let mut eye = v.position;
    eye[1] += mob.eye_height().unwrap_or(2.55);
    let Some(hit) = world.clip_colliders(eye, desired) else {
        return false;
    };
    let Some(entry) = portal_entry(hit) else {
        return false;
    };
    let exit = center(pos(exit));
    let entry_direction = std::array::from_fn(|i| entry[i] - v.position[i]);
    if world.block_solid(pos(exit)).is_none()
        || !super::void_portal::spawn_pair(world, entry, exit, entry_direction, slam)
    {
        s.portal_cooldown = 50;
        return false;
    }
    s.portal = Some(PortalPlan {
        entry,
        exit,
        age: 0,
        transit: 0,
    });
    s.portal_cooldown = if slam { 50 } else { 300 };
    true
}

fn portal_entry(hit: abi::OutlineHit) -> Option<[f64; 3]> {
    let mut location = hit.location.0;
    let axis = *[1, 2, 0].get(usize::from(hit.face / 2))?;
    location[axis] += if hit.face.is_multiple_of(2) { -1. } else { 1. };
    Some(location)
}

fn portal_tick(world: World<'_>, mob: Entity<'_>, s: &mut State, at: [f64; 3]) {
    s.portal_cooldown = s.portal_cooldown.saturating_sub(1);
    s.entered_portal_cooldown = s.entered_portal_cooldown.saturating_sub(1);
    s.still_ticks = if mob.previous_position().is_some_and(|p| {
        p.into_iter()
            .zip(at)
            .all(|(a, b)| (a - b).abs() < f64::from(0.01_f32))
    }) {
        s.still_ticks.saturating_add(1)
    } else {
        0
    };
    let idle = s
        .idle_portal
        .get_or_insert_with(|| 200 + random(800) as u16);
    *idle = idle.saturating_sub(1);
    let idle_due = *idle == 0 && random(100) == 0;
    if idle_due {
        *idle = 200 + random(1000) as u16;
    }
    if let Some(mut plan) = s.portal {
        plan.age = plan.age.saturating_add(1);
        if plan.transit > 0 {
            plan.transit -= 1;
            if plan.transit == 2 {
                mob.set_position(plan.exit);
            }
            if plan.transit == 0 {
                s.portal = None;
                s.still_ticks = 0;
                return;
            }
        } else if plan.age > 20 && dist2(at, plan.entry) < 9. {
            plan.transit = 10;
            s.entered_portal_cooldown = 300;
            s.chain.begin_portal(world, at, plan.exit);
        } else if plan.age >= super::void_portal::LIFESPAN - 20 {
            s.portal = None;
            return;
        }
        s.portal = Some(plan);
        return;
    }
    if s.portal_cooldown != 0 {
        return;
    }
    let target = mob_ai::require()
        .ok()
        .and_then(|ai| ai.target(mob))
        .and_then(|id| {
            entities::require()
                .ok()?
                .with_entity(world, id, |e| e.view().map(|v| v.position))
                .flatten()
        });
    let exit = if s.still_ticks > 40 {
        target
            .map(|p| {
                [
                    p[0] + random(8) as f64 - 4.,
                    p[1] + 2. + random(3) as f64,
                    p[2] + random(8) as f64 - 4.,
                ]
            })
            .or_else(|| {
                world
                    .surface_height(pos(at).x, pos(at).z, abi::heightmap::MOTION_BLOCKING)
                    .map(|y| [at[0], f64::from(y), at[2]])
            })
    } else if idle_due {
        random_portal_destination(world, at)
    } else {
        None
    };
    if let Some(exit) = exit {
        create_portal(world, mob, s, exit, false);
    }
}

pub(super) fn enter_portal(world: World<'_>, mob: Entity<'_>, exit: [f64; 3]) {
    let Some(view) = mob.view() else { return };
    let mut state = State::load(mob);
    if mob.flags() & entities::ENTITY_ALIVE == 0
        || state.entered_portal_cooldown != 0
        || state.portal.is_some_and(|plan| plan.transit != 0)
    {
        return;
    }
    let entry = view.position;
    state.portal = Some(PortalPlan {
        entry,
        exit,
        age: 0,
        transit: 10,
    });
    state.entered_portal_cooldown = 300;
    state.still_ticks = 0;
    state.chain.begin_portal(world, entry, exit);
    state.save(mob);
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    m.set_no_gravity(mob, true);
    m.make_persistent(mob);
    mob.set_step_height(2.);
    let mut s = State::load(mob);
    s.jaw = s.jaw.saturating_sub(1);
    if mob.flags() & entities::ENTITY_ALIVE != 0 {
        s.chain.ensure(world, mob, super::worm_parts::VOID);
        portal_tick(world, mob, &mut s, v.position);
        if mob.age().is_some_and(|age| age == 1 || age % 10 == 0) {
            refresh_boss_bar(world, mob);
        }
        contact(world, mob, &mut s, false);
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: [v.motion[0], v.motion[1] + 0.01, v.motion[2]],
            ..Default::default()
        });
    }
    mob.set_pitch(-v.motion[1].to_degrees() as f32);
    s.save(mob);
}
pub fn owns(key: u64) -> bool {
    matches!(key, ATTACK | IDLE | TARGET | PORTAL)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if key == PORTAL {
        if phase == goal_phase::STOP {
            if let Ok(physics) = mobs::require_physics() {
                physics.set_no_physics(mob, false);
            }
            return false;
        }
        let Some(plan) = s.portal else { return false };
        if phase == goal_phase::TICK
            && let Ok(physics) = mobs::require_physics()
        {
            physics.set_no_physics(mob, true);
        }
        if phase == goal_phase::TICK && plan.transit == 0 {
            let mut delta: [f64; 3] = std::array::from_fn(|i| plan.entry[i] - v.position[i]);
            delta[1] += (0.5 - HEIGHT) * 0.5;
            let length = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
            if length > 1. {
                delta = delta.map(|d| d / length);
            }
            let motion = std::array::from_fn(|i| v.motion[i] + delta[i] * 0.4);
            mob.change(&EntityChange {
                mask: entities::SET_MOTION,
                motion,
                ..Default::default()
            });
        }
        return true;
    }
    if key == TARGET {
        if phase == goal_phase::TICK {
            choose_target(world, mob, &mut s);
            s.save(mob);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let target = ai.target(mob);
    if key == ATTACK {
        if phase == goal_phase::STOP {
            if s.portal.is_none() {
                s.reset_circle(0);
            }
            s.save(mob);
            ai.stop(mob);
            return false;
        }
        let Some(id) = target else { return false };
        if phase == goal_phase::START {
            if s.mode != Mode::Fall {
                s.reset_circle(random(200));
            }
            s.save(mob);
        }
        if phase == goal_phase::TICK {
            let hit = contact(world, mob, &mut s, true);
            es.with_entity(world, id, |e| {
                let Some(t) = e.view() else { return };
                let mut speed = 1.;
                match s.mode {
                    Mode::Circle => {
                        if s.destination.is_none_or(|p| dist2(v.position, p) < 16.)
                            || mobs::require().is_ok_and(|m| m.movement_collided(mob) == Some(true))
                        {
                            s.destination = destination(
                                world,
                                mob,
                                t.position,
                                0.4 + unit_random() * 0.2,
                                false,
                            );
                        }
                        let (health, max) = mobs::require()
                            .ok()
                            .and_then(|m| m.health(mob))
                            .unwrap_or((160., 160.));
                        if s.ticks
                            .is_multiple_of(shot_interval(health, max, s.splitter))
                        {
                            spit(world, mob);
                            s.jaw = 5;
                        }
                        s.advance_circle(random(200));
                    }
                    Mode::Rise => {
                        if s.destination.is_none() {
                            s.destination = destination(world, mob, t.position, 1., true);
                        }
                        if s.destination.is_some() && v.position[1] > t.position[1] + 15. {
                            s.mode = Mode::Fall;
                            s.ticks = 0;
                            s.destination = None;
                        }
                    }
                    Mode::Fall => {
                        speed = 2.;
                        s.destination = Some(t.position);
                        if mobs::require().is_ok_and(|m| m.movement_collided(mob) == Some(true)) {
                            s.destination =
                                Some([t.position[0], v.position[1] + 3., t.position[2]]);
                        }
                        s.jaw = 20;
                        if s.destination.is_some_and(|p| dist2(v.position, p) < 4.) || hit {
                            s.reset_circle(u64::from(s.circle_time.saturating_sub(60)));
                        }
                    }
                }
                if let Some(p) = s.destination {
                    steer(mob, p, speed * s.speed.unwrap_or(1.));
                }
                if s.portal_cooldown == 0
                    && random(100) == 0
                    && !clear(world, mob, t.position)
                    && create_portal(
                        world,
                        mob,
                        &mut s,
                        [
                            t.position[0],
                            e.body().map_or(t.position[1] + 1., |b| b.max[1]) + 0.1,
                            t.position[2],
                        ],
                        true,
                    )
                {
                    s.mode = Mode::Fall;
                    s.destination = None;
                }
            });
            s.save(mob);
        }
        return true;
    }
    if target.is_some() {
        return false;
    }
    match phase {
        goal_phase::CAN_START => {
            s.destination = destination(world, mob, v.position, 1., false);
            s.save(mob);
            s.destination.is_some()
        }
        goal_phase::CONTINUE => {
            s.destination.is_some_and(|p| dist2(v.position, p) > 20.)
                && !mobs::require().is_ok_and(|m| m.movement_collided(mob) == Some(true))
        }
        goal_phase::START | goal_phase::TICK => {
            if let Some(p) = s.destination {
                steer(mob, p, s.speed.unwrap_or(1.));
                true
            } else {
                false
            }
        }
        goal_phase::STOP => {
            ai.stop(mob);
            s.destination = None;
            s.save(mob);
            false
        }
        _ => false,
    }
}
pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(
        damage,
        "minecraft:fall"
            | "minecraft:drown"
            | "minecraft:in_wall"
            | "minecraft:lava"
            | "minecraft:out_of_world"
            | "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:hot_floor"
            | "minecraft:campfire"
    )
}
fn death(world: World<'_>, mob: Entity<'_>) {
    let splitter = State::load(mob).splitter;
    if let Ok(health) = mobs::require_health() {
        health.set_death_animation_ticks(mob, if splitter { 20 } else { 80 });
    }
    if let Ok(loot) = mobs::require_loot() {
        if splitter {
            loot.suppress(mob);
        } else {
            loot.select_default(mob, "alexsmobs:entities/void_worm");
        }
        let flags = abi::death_drop_flags::NO_GRAVITY
            | abi::death_drop_flags::GLOWING
            | abi::death_drop_flags::UNLIMITED_LIFETIME;
        loot.defer_death_drops(mob, flags, 10, Some(if splitter { 8 } else { 50 }));
    }
    if !splitter
        && let Ok(m) = mobs::require()
        && let Some(causing) = m.death_source(mob).and_then(|source| source.causing)
    {
        credit(world, causing, "alexsmobs:void_worm_kill");
    }
}

fn death_tick(world: World<'_>, mob: Entity<'_>, tick: u8) {
    let final_tick = if State::load(mob).splitter { 20 } else { 80 };
    if tick != final_tick {
        return;
    }
    let (Ok(loot), Ok(content)) = (mobs::require_loot(), moddedmc_api::content::require()) else {
        return;
    };
    let Some(center) = loot.prepare_delayed_items(mob) else {
        return;
    };
    let (Some(residue), Some(air)) = (
        content.state("alexsmobs:ender_residue[age=0,slow_decay=true]"),
        content.state("minecraft:air"),
    ) else {
        return;
    };
    for x in -2..=2 {
        for y in -2..=2 {
            for z in -2..=2 {
                if !(2..=4).contains(&(x * x + y * y + z * z)) {
                    continue;
                }
                let pos = Pos {
                    x: center.x + x,
                    y: center.y + y,
                    z: center.z + z,
                };
                let mut current = [moddedmc_api::content::UNLOADED_STATE];
                if world.read(&[pos], &mut current)
                    && current[0] != moddedmc_api::content::UNLOADED_STATE
                    && (world
                        .block_movement_properties(pos)
                        .is_some_and(|p| p.replaceable)
                        || content
                            .describe_state(current[0])
                            .is_some_and(|state| state.starts_with("alexsmobs:ender_residue[")))
                {
                    world.compare_state(pos, current[0], residue);
                }
            }
        }
    }
    let mut current = [moddedmc_api::content::UNLOADED_STATE];
    if world.read(&[center], &mut current)
        && current[0] != air
        && world
            .block_movement_properties(center)
            .is_some_and(|p| p.replaceable)
    {
        super::replace_block(world, center, current[0], air);
    }
}

fn credit(world: World<'_>, causing: i32, trigger: &str) {
    if let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) {
        es.with_entity(world, causing, |player| {
            m.fire_criterion_trigger(player, trigger, "{}");
        });
    }
}

pub(super) fn summon_from_item(drop: GroundItemTick<'_>) {
    let world = drop.world;
    let Some(max_health) = world
        .dimension_id()
        .and_then(super::config::void_worm_summon_health)
    else {
        return;
    };
    let [x, _, z] = drop.position;
    let (Ok(m), Ok(es), Ok(health)) =
        (mobs::require(), entities::require(), mobs::require_health())
    else {
        return;
    };
    let state = State {
        chain: super::worm_parts::Chain::summoned(),
        ..State::default()
    };
    let Ok(state) = serde_json::to_vec(&state) else {
        return;
    };
    let Some(id) = m.spawn(world, KIND, [x, 0., z]) else {
        return;
    };
    let summoned = es.with_entity(world, id, |head| {
        let initialized = m.set_state(head, &state)
            && head.set_pitch(-90.)
            && health.set_attribute(head, "minecraft:max_health", max_health)
            && head
                .attribute_value("minecraft:max_health")
                .is_some_and(|max| health.set(head, max as f32));
        if initialized && drop.item.discard() {
            m.set_no_gravity(head, true);
            m.make_persistent(head);
            true
        } else {
            head.discard();
            false
        }
    });
    if summoned == Some(true)
        && let Some(id) = drop.thrower.and_then(|uuid| m.by_uuid(world, &uuid))
    {
        credit(world, id, SUMMON_TRIGGER);
    }
}

pub(super) fn split(
    world: World<'_>,
    head_uuid: [u8; 16],
    dead: [u8; 16],
    at: [f64; 3],
    causing: Option<i32>,
) {
    let (Ok(m), Ok(es), Ok(health)) =
        (mobs::require(), entities::require(), mobs::require_health())
    else {
        return;
    };
    let Some(head_id) = m.by_uuid(world, &head_uuid) else {
        return;
    };
    es.with_entity(world, head_id, |head| {
        if head.flags() & entities::ENTITY_ALIVE == 0 || m.kind(head) != Some(KIND) {
            return;
        }
        let mut state = State::load(head);
        let tail = state.chain.split(dead);
        state.chain.relink(world, head_uuid);
        state.save(head);
        let Some(tail) = tail else { return };
        let max = head.attribute_value("minecraft:max_health").unwrap_or(160.) / 2.;
        let speed = (state.speed.unwrap_or(1.) * 0.8).clamp(0.4, 1.);
        let Some(id) = m.spawn(world, KIND, at) else {
            return;
        };
        es.with_entity(world, id, |new_head| {
            let Some(uuid) = m.uuid(new_head) else { return };
            let splitter = State {
                chain: tail,
                splitter: true,
                split_from: Some(head_uuid),
                speed: Some(speed),
                ..State::default()
            };
            health.set_attribute(new_head, "minecraft:max_health", max);
            health.set(new_head, max as f32);
            splitter.chain.relink(world, uuid);
            splitter.save(new_head);
            if let Some(causing) = causing {
                credit(world, causing, "alexsmobs:void_worm_split");
            }
        });
    });
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let es = entities::require()?;
    es.require_extension(entities::EntitiesExtension::GlobalLookup)?;
    es.require_extension(entities::EntitiesExtension::Carriers)?;
    es.require_extension(entities::EntitiesExtension::PreviousPosition)?;
    entities::require_portal_travel()?;
    entities::require_dimension_destinations()?;
    let content = moddedmc_api::content::require()?;
    content.require_extension(moddedmc_api::content::WorldExtension::Surface)?;
    content.require_extension(moddedmc_api::content::WorldExtension::Dimension)?;
    content.require_extension(moddedmc_api::content::WorldExtension::ClipColliders)?;
    content.require_extension(moddedmc_api::content::WorldExtension::MovementProperties)?;
    content.require_extension(moddedmc_api::content::WorldExtension::CompareTransition)?;
    moddedmc_api::tags::require()?;
    stacks::require_ground_entities()?.require_item_tick()?;
    effects::require()?.require_encounter_display()?;
    mobs::require_health()?.require_death_animation()?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require()?.require_extension(MobsExtension::CriterionTriggers)?;
    mobs::require()?.require_extension(MobsExtension::DeathSource)?;
    mobs::require()?.require_extension(MobsExtension::DeathTicks)?;
    mobs::require()?.require_extension(MobsExtension::MovementCollision)?;
    mobs::require()?.require_extension(MobsExtension::ControlledProjectiles)?;
    mobs::require()?.require_extension(MobsExtension::ControlledProjectileHit)?;
    effects::require()?.require_projectile_owner()?;
    effects::require()?.require_game_events()?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_loot()?.require_deferred_death_drops()?;
    mobs::require()?.require_extension(MobsExtension::DeathTicks)?;
    moddedmc_api::equipment::require()?.require_disable_active_shield()?;
    moddedmc_api::stacks::require()?.require_pickup()?;
    effects::require()?.require_mob_sounds()?;
    moddedmc_api::items::require_defaults()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    for id in [
        "alexsmobs:void_worm_kill",
        "alexsmobs:void_worm_split",
        SUMMON_TRIGGER,
    ] {
        m.register_criterion_trigger(reg, id)?;
    }
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:phantom",
            attributes: &[
                (
                    "minecraft:max_health",
                    super::config::void_worm_max_health(),
                ),
                ("minecraft:armor", 4.),
                ("minecraft:follow_range", RANGE),
                ("minecraft:movement_speed", 0.3_f32 as f64),
                ("minecraft:attack_damage", 5.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [WIDTH as f32, HEIGHT as f32, 2.55],
        false,
        "",
    )?;
    // AMConfig.voidWormSpawnWeight defaults to zero; no natural biome pool entry.
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (PORTAL, 1, goal_control::MOVE | goal_control::LOOK),
        (ATTACK, 2, goal_control::MOVE | goal_control::LOOK),
        (IDLE, 3, goal_control::MOVE),
        (TARGET, 1, goal_control::TARGET),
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
    m.on_death(reg, KIND, death)?;
    m.on_death_tick(reg, KIND, death_tick)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:void_worm_idle",
        "alexsmobs:void_worm_hurt",
        "alexsmobs:void_worm_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    let defaults = fastnbt::to_bytes(&super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("minecraft:paper".into()),
        ),
        (
            "components".into(),
            fastnbt::Value::Compound(std::collections::HashMap::from([(
                "minecraft:rarity".into(),
                fastnbt::Value::String("rare".into()),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    moddedmc_api::items::require_defaults()
        .map_err(missing)?
        .add_item(
            reg,
            &moddedmc_api::items::Item {
                id: "alexsmobs:void_worm_eye",
                display_name: "Void Worm Eye",
                carrier: "minecraft:paper",
                model: "minecraft:item/ender_eye",
            },
            &defaults,
        )?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_entry_offsets_the_exact_hit_point_on_each_face() {
        for (face, expected) in [
            [3.25, 7.75, 1.5],
            [3.25, 9.75, 1.5],
            [3.25, 8.75, 0.5],
            [3.25, 8.75, 2.5],
            [2.25, 8.75, 1.5],
            [4.25, 8.75, 1.5],
        ]
        .into_iter()
        .enumerate()
        {
            let hit = abi::OutlineHit {
                location: abi::Vec3([3.25, 8.75, 1.5]),
                face: face as u8,
                hit: face.is_multiple_of(2),
                ..Default::default()
            };
            assert_eq!(portal_entry(hit), Some(expected));
        }
    }
    #[test]
    fn boss_progress_uses_current_max_health() {
        assert!((boss_progress(40., 80.) - 0.5).abs() < 1e-6);
        assert_eq!(boss_progress(0., 80.), 0.);
        assert_eq!(boss_progress(100., 80.), 1.);
        assert_eq!(boss_progress(1., 0.), 0.);
    }
    #[test]
    fn ranged_attack_windows() {
        assert_eq!(shot_interval(160., 160., false), 40);
        assert_eq!(shot_interval(159., 160., false), 15);
        assert_eq!(shot_interval(79., 80., true), 40);
        assert_eq!(homing_speed(40), None);
        assert!(homing_speed(41).unwrap() > 1.1);
        assert!((homing_speed(79).unwrap() - 0.6).abs() < 1e-6);
        assert_eq!(homing_speed(80), None);
    }
    #[test]
    fn shot_saves_homing_progress_independently_of_entity_age() {
        let mut shot = Shot {
            worm_shot_owner: [9; 16],
            velocity: [0.5, 0., 0.],
            age: 41,
            home_time: 0,
            left_owner: true,
        };
        assert_eq!(shot.home_speed(), homing_speed(41));
        let mut restored: Shot =
            serde_json::from_slice(&serde_json::to_vec(&shot).unwrap()).unwrap();
        restored.age = 0;
        assert_eq!(restored.home_speed(), None);
        restored.age = 41;
        assert_eq!(restored.home_speed(), homing_speed(42));
        assert!(restored.left_owner);
        assert_eq!(restored.worm_shot_owner, [9; 16]);
    }
    #[test]
    fn circle_duration_and_jaw() {
        for roll in [0, 199] {
            let mut s = State::default();
            s.reset_circle(roll);
            for _ in 0..s.circle_time {
                s.advance_circle(0);
                assert_eq!(s.mode, Mode::Circle);
            }
            s.advance_circle(0);
            assert_eq!(s.mode, Mode::Rise);
            assert_eq!(s.ticks, 0);
        }
        let mut s = State {
            jaw: 5,
            ..Default::default()
        };
        assert!(s.mouth_open());
        s.jaw -= 1;
        assert!(!s.mouth_open());
    }
    #[test]
    fn contact_and_immunity() {
        assert_eq!(launch_delta(2., 0., true), [1., 0.5, 0.]);
        assert_eq!(launch_delta(0., 0., false), [0., 0.2_f32 as f64, 0.]);
        for damage in [
            "minecraft:fall",
            "minecraft:drown",
            "minecraft:in_wall",
            "minecraft:lava",
            "minecraft:out_of_world",
            "minecraft:on_fire",
        ] {
            assert!(!hurt_allowed(damage));
        }
        assert!(hurt_allowed("minecraft:mob_attack"));
        assert_eq!(target_priority("minecraft:player"), Some(0));
        assert_eq!(target_priority("minecraft:ender_dragon"), Some(1));
        assert_eq!(target_priority("minecraft:zombie"), None);
    }
}
