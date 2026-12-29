//! Enderiophage, from Alex's Mobs 1.22.9.
use super::mob_type::logical_kind;
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects::{self, EffectCategory},
    entities::{self, EntitiesExtension, Entity, EntityChange},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnLocation},
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:enderiophage";
pub const TARGET: u64 = 0x454e_5001;
pub const MOVE: u64 = 0x454e_5002;
const FLU: &str = "alexsmobs:ender_flu";
const ENDERMAN: &str = "minecraft:enderman";
const ATTRIBUTES: &[(&str, f64)] = &[
    ("minecraft:max_health", 20.),
    ("minecraft:follow_range", 16.),
    ("minecraft:movement_speed", 0.15_f32 as f64),
    ("minecraft:attack_damage", 2.),
];

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    flying: bool,
    missing_eye: bool,
    variant: u8,
    flee: u16,
    attach: u16,
    dismount: u16,
    squish: u16,
    time_flying: u16,
    rotation: f32,
    rotation_velocity: f32,
    pulse: f64,
    destination: Option<[f64; 3]>,
    flight_target: bool,
    angry: Option<[u8; 16]>,
    last_hit: Option<i32>,
    retaliation: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            flying: false,
            missing_eye: false,
            variant: 0,
            flee: 0,
            attach: 0,
            dismount: 0,
            squish: 0,
            time_flying: 0,
            rotation: 0.,
            rotation_velocity: 0.2 / (1. + unit() as f32),
            pulse: 0.,
            destination: None,
            flight_target: false,
            angry: None,
            last_hit: None,
            retaliation: false,
        }
    }
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        crate::load_mob_state_cached(mob)
    }
    fn save(&self, mob: Entity<'_>) {
        crate::save_mob_state_cached(mob, self);
    }
}
/// Capsid hatches, unlike dimension-selected eggs, start on the original variant zero.
pub(super) fn capsid_hatch_state() -> Option<Vec<u8>> {
    serde_json::to_vec(&State::default()).ok()
}

fn unit() -> f64 {
    random(1 << 24) as f64 / (1 << 24) as f64
}
fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn pos(p: [f64; 3]) -> Pos {
    Pos::from_coords(p)
}
fn raw_ground(world: World<'_>, mut p: Pos) -> Pos {
    while p.y > -63 && world.block_solid(p) == Some(false) {
        p.y -= 1;
    }
    p
}
fn ground(world: World<'_>, p: Pos) -> Pos {
    let mut p = raw_ground(world, p);
    if p.y < -62 {
        p.y += 120 + random(5) as i32;
    }
    p
}
fn variant(world: World<'_>) -> u8 {
    match world.dimension_id() {
        Some("minecraft:the_nether") => 2,
        Some("minecraft:overworld") => 1,
        _ => 0,
    }
}
fn spawned(world: World<'_>, mob: Entity<'_>, reason: u8, _: u64, _: bool) -> bool {
    State {
        variant: variant(world),
        ..Default::default()
    }
    .save(mob);
    if reason == abi::natural_spawn_reason::NATURAL
        && let Some(v) = mob.view()
    {
        let p = ground(world, pos(v.position));
        let at = [
            f64::from(p.x) + 0.5,
            f64::from(p.y) + 1.,
            f64::from(p.z) + 0.5,
        ];
        if entities::require().is_ok_and(|es| es.mob_spawn_clear(world, KIND, at)) {
            mob.set_position(at);
        }
    }
    false
}
// The natural-spawn callback is not invoked for a player's spawn egg.
// Leave saved actors and the distinct, forced-zero Capsid output alone.
fn egg_skin(
    world: World<'_>,
    mob: Entity<'_>,
    reason: u32,
    _: moddedmc_api::equipment::SpawnRandom<'_>,
) {
    if reason != moddedmc_api::equipment::vanilla_spawn_reason::SPAWN_ITEM_USE
        || mobs::require_lifecycle().ok().and_then(|l| l.no_ai(mob)) != Some(false)
        || !mobs::require().is_ok_and(|m| m.state(mob).is_none_or(|bytes| bytes.is_empty()))
    {
        return;
    }
    State {
        variant: variant(world),
        ..Default::default()
    }
    .save(mob);
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/enderiophage");
    }
}
pub fn hurt_allowed(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    if damage == "minecraft:fall" {
        return false;
    }
    if let (Ok(ai), Ok(es), Ok(m)) = (mob_ai::require(), entities::require(), mobs::require())
        && let Some((source, _)) = ai.damage_source()
        && let Some(Some(uuid)) = es.with_entity(world, source, |e| {
            (logical_kind(m, e) == ENDERMAN)
                .then(|| m.uuid(e))
                .flatten()
        })
    {
        mob.set_incoming_damage((amount + 1.) * 0.35);
        let mut s = State::load(mob);
        s.angry = Some(uuid);
        s.save(mob);
    }
    true
}
fn target_class(missing: bool, kind: &str, infected: bool) -> bool {
    if missing {
        kind == ENDERMAN
    } else {
        kind == super::pack6a::ENDERGRADE || infected
    }
}
fn valid(world: World<'_>, mob: Entity<'_>, e: Entity<'_>, s: &State, retaliation: bool) -> bool {
    let (Ok(m), Ok(g), Ok(fx), Some(a), Some(b)) = (
        mobs::require(),
        mob_ai::require_goal_control(),
        effects::require(),
        mob.view(),
        e.view(),
    ) else {
        return false;
    };
    e.id() != mob.id()
        && m.kind(e) != Some(KIND)
        && e.flags() & entities::ENTITY_ALIVE != 0
        && b.kind & abi::ENTITY_LIVING != 0
        && !matches!(m.game_mode(e), Some(1 | 3))
        && !m.allied(mob, e)
        && dist2(a.position, b.position) <= 256.
        && g.target_predicates(mob, e.id()) & abi::native_target_predicate::CAN_ATTACK != 0
        && (if retaliation {
            logical_kind(m, e) != ENDERMAN && !s.missing_eye
        } else {
            target_class(
                s.missing_eye,
                logical_kind(m, e),
                fx.effect_instance(e, FLU).is_some(),
            )
        })
        && world
            .raycast(
                [a.position[0], a.position[1] + 1.8, a.position[2]],
                [
                    b.position[0],
                    b.position[1] + e.eye_height().unwrap_or(0.5),
                    b.position[2],
                ],
                Some(mob.id()),
            )
            .is_some_and(|(block, _)| block.is_none())
}
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return;
    };
    if s.flee > 0 || mob.vehicle().is_some() {
        s.retaliation = false;
        ai.set_target(world, mob, None);
        return;
    }
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(hit)
    {
        s.last_hit = Some(hit);
        if es
            .with_entity(world, id, |e| valid(world, mob, e, s, true))
            .unwrap_or(false)
        {
            s.retaliation = true;
            ai.set_target(world, mob, Some(id));
            return;
        }
    }
    if let Some(id) = ai.target(mob) {
        if es
            .with_entity(world, id, |e| valid(world, mob, e, s, s.retaliation))
            .unwrap_or(false)
        {
            return;
        }
        ai.set_target(world, mob, None);
    }
    s.retaliation = false;
    if random(15) != 0 {
        return;
    }
    let p = v.position;
    let target = es
        .entities_matching(
            world,
            p.map(|x| x - 16.),
            p.map(|x| x + 16.),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |e| {
                valid(world, mob, e, s, false)
                    .then(|| e.view().map(|t| (id, dist2(p, t.position))))
                    .flatten()
            })
            .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id);
    ai.set_target(world, mob, target);
}
fn steer(mob: Entity<'_>, to: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else { return };
    let d = dist2(v.position, to).sqrt();
    let mut motion = if d < (0.85 + 0.85 + 1.95) / 3. {
        v.motion.map(|x| x * 0.5)
    } else {
        std::array::from_fn(|i| v.motion[i] + (to[i] - v.position[i]) * speed * 0.05 / d)
    };
    if d >= (0.85 + 0.85 + 1.95) / 3. {
        motion[1] += 0.15 * (to[1] - v.position[1]).clamp(-1., 1.) * 0.6;
    }
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}
fn away(
    world: World<'_>,
    mob: Entity<'_>,
    from: [f64; 3],
    extra: f64,
    flying: u16,
    flee: u16,
) -> Option<[f64; 3]> {
    let v = mob.view()?;
    let radius = -0.75 * 0.7 * 6. * 3. - random(24) as f64 - extra;
    let angle =
        f64::from(v.yaw).to_radians() + 3.15 + unit() * if random(2) == 0 { 1. } else { -1. };
    let p = ground(
        world,
        pos([
            from[0] + radius * (std::f64::consts::PI + angle).sin(),
            v.position[1],
            from[2] + radius * angle.cos(),
        ]),
    );
    let h = if v.position[1] - f64::from(p.y) > 8. || flee > 0 || flying > 50 {
        6 + random(10)
    } else {
        5 + random(6)
    };
    let to = [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + h as f64 + 0.5,
        f64::from(p.z) + 0.5,
    ];
    (dist2(v.position, to) > 1.
        && world
            .raycast(
                [v.position[0], v.position[1] + 1.8, v.position[2]],
                to,
                Some(mob.id()),
            )
            .is_some_and(|(b, _)| b.is_none()))
    .then_some(to)
}
fn bitten(world: World<'_>, e: Entity<'_>) -> bool {
    let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
        return true;
    };
    m.passengers(e)
        .into_iter()
        .filter(|id| {
            es.with_entity(world, *id, |p| m.kind(p) == Some(KIND))
                .unwrap_or(false)
        })
        .count()
        > 3
}
fn contact(mob: Entity<'_>, e: Entity<'_>) -> bool {
    let (Some(a), Some(b)) = (mob.body(), e.body()) else {
        return false;
    };
    (0..3).all(|i| a.min[i] - 0.3 < b.max[i] && a.max[i] + 0.3 > b.min[i])
}
fn within_pursuit_reach(distance_squared: f64, attacker_width: f64, target_width: f64) -> bool {
    let width = attacker_width + target_width + 2.;
    distance_squared < width * width
}
pub fn owns(key: u64) -> bool {
    matches!(key, TARGET | MOVE)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Ok(m), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return false;
    };
    let mut s = State::load(mob);
    if key == TARGET {
        if phase == goal_phase::TICK {
            choose_target(world, mob, &mut s);
            s.save(mob);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    if phase == goal_phase::STOP {
        ai.stop(mob);
        s.destination = None;
        s.save(mob);
        return false;
    }
    if mob.vehicle().is_some() || !m.passengers(mob).is_empty() {
        return false;
    }
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return true;
    }
    if phase != goal_phase::TICK {
        return false;
    }
    if s.flee == 0
        && let Some(id) = ai.target(mob)
    {
        let pursued = es
            .with_entity(world, id, |e| {
                if bitten(world, e) {
                    return false;
                }
                let Some(t) = e.view() else { return false };
                let attacker_width = mob.body().map_or(0.85, |b| b.max[0] - b.min[0]);
                let target_width = e.body().map_or(0.6, |b| b.max[0] - b.min[0]);
                let reach = within_pursuit_reach(
                    dist2(v.position, t.position),
                    attacker_width,
                    target_width,
                );
                if t.position[1] > v.position[1] + 1.2 {
                    s.flying = true;
                }
                if s.flying || reach {
                    ai.stop(mob);
                    steer(mob, t.position, if reach { 1.6 } else { 1. });
                } else {
                    ai.walk_to(mob, t.position, 1.2);
                }
                if s.dismount == 0 && contact(mob, e) && mob.start_riding(id, true) {
                    s.attach = 0;
                    ai.stop(mob);
                }
                true
            })
            .unwrap_or(false);
        if pursued {
            s.destination = None;
            s.save(mob);
            return true;
        }
    }
    if s.flee > 0
        && let Some(id) = s.angry.and_then(|uuid| m.by_uuid(world, &uuid))
        && let Some(Some(to)) = es.with_entity(world, id, |e| {
            away(world, mob, e.view()?.position, 10., s.time_flying, s.flee)
        })
    {
        s.flying = true;
        steer(mob, to, 1.3);
        s.save(mob);
        return true;
    }
    if s.destination.is_none_or(|to| dist2(v.position, to) <= 2.) {
        s.destination = None;
        if s.flying || s.flee > 0 || random(30) == 0 {
            let below = raw_ground(world, pos(v.position));
            let over_water_or_void = below.y <= -63
                || world
                    .fluid_id(below)
                    .is_some_and(|id| id != "minecraft:empty");
            s.flight_target = over_water_or_void
                || s.flee > 0
                || if v.on_ground {
                    random(12) == 0
                } else {
                    random(5) > 0 && s.time_flying < 100
                };
            if s.flight_target {
                s.destination = if s.time_flying < 50 || s.flee > 0 || over_water_or_void {
                    away(world, mob, v.position, 0., s.time_flying, s.flee)
                } else {
                    let p = ground(world, pos(v.position));
                    Some([
                        f64::from(p.x) + 0.5,
                        f64::from(p.y) + 1.,
                        f64::from(p.z) + 0.5,
                    ])
                };
                if s.destination.is_some() {
                    s.flying = true;
                }
            } else {
                let p = ground(
                    world,
                    pos([
                        v.position[0] + random(21) as f64 - 10.,
                        v.position[1] + 7.,
                        v.position[2] + random(21) as f64 - 10.,
                    ]),
                );
                s.destination = Some([
                    f64::from(p.x) + 0.5,
                    f64::from(p.y) + 1.,
                    f64::from(p.z) + 0.5,
                ]);
            }
        }
    }
    if let Some(to) = s.destination {
        let speed = if s.flee == 0 { 1.3 } else { 1. };
        if s.flight_target {
            steer(mob, to, speed);
        } else {
            if v.on_ground {
                s.flying = false;
            }
            if !ai.walk_to(mob, to, speed) {
                s.destination = None;
            }
        }
    }
    s.save(mob);
    true
}
fn bite_damage(health: f32, max: f32) -> f32 {
    if health > max * 0.2 { 6. } else { 1. }
}
fn infection(old: Option<abi::EffectInstance>) -> (i32, u8) {
    old.map_or((12000, 0), |e| {
        (e.duration, e.amplifier.saturating_add(1).min(4))
    })
}
fn sound(world: World<'_>, mob: Entity<'_>, id: &str, volume: f32) {
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.play_sound(world, v.position, id, abi::SOUND_NEUTRAL, volume, 1.);
    }
}
fn ride(world: World<'_>, mob: Entity<'_>, s: &mut State, id: i32) {
    let (Ok(m), Ok(es), Ok(ai), Ok(fx)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        effects::require(),
    ) else {
        return;
    };
    s.attach = s.attach.saturating_add(1);
    let detach = es
        .with_entity(world, id, |e| {
            if e.flags() & entities::ENTITY_ALIVE == 0 || m.game_mode(e) == Some(1) {
                return true;
            }
            if s.attach <= 15 {
                return false;
            }
            let Some((health, max)) = m.health(e) else {
                return true;
            };
            if health < 1.5
                || e.hurt_by(mob.id(), "minecraft:mob_attack", bite_damage(health, max))
                    == Some(true)
            {
                s.dismount = 100;
                if logical_kind(m, e) == ENDERMAN {
                    s.missing_eye = false;
                    m.heal(mob, 5.);
                    e.add_effect("minecraft:blindness", 400, 0, false, true);
                    s.flee = 400;
                    s.flying = true;
                    s.angry = m.uuid(e);
                    sound(world, mob, "minecraft:entity.ender_eye.death", 1.);
                    if let Some(v) = mob.view() {
                        fx.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
                    }
                } else if random(3) == 0 {
                    if !s.missing_eye {
                        let old = fx.effect_instance(e, FLU);
                        let (duration, amp) = infection(old);
                        if old.is_some() {
                            e.remove_effect(FLU);
                        }
                        e.add_effect(FLU, duration, amp, false, true);
                        m.heal(mob, 5.);
                        s.missing_eye = true;
                        sound(world, mob, "minecraft:entity.item.break", 1.);
                        if let Some(v) = mob.view() {
                            fx.emit_game_event(
                                world,
                                "minecraft:entity_action",
                                v.position,
                                Some(mob.id()),
                            );
                        }
                    }
                    ai.set_target(world, mob, None);
                }
            }
            m.health(e).is_none_or(|(h, _)| h <= 0.)
                || s.flee > 0
                || s.missing_eye != (logical_kind(m, e) == ENDERMAN)
        })
        .unwrap_or(true);
    if detach {
        mob.stop_riding();
        ai.set_target(world, mob, None);
        s.dismount = 100;
        s.flying = true;
        s.attach = 0;
    }
}
// The release damps a descent before applying horizontal wall lift.
fn vertical_flight_motion(
    mut vertical: f64,
    on_ground: bool,
    flying: bool,
    horizontal: Option<bool>,
) -> f64 {
    if !on_ground && vertical < 0. {
        vertical *= 0.6;
    }
    if flying && horizontal == Some(true) {
        vertical += f64::from(0.2_f32);
    }
    vertical
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let Some(v) = mob.view() else { return };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(mob, native_goal_kind::SWIM, 0, 1., "");
    }
    let mut s = State::load(mob);
    s.dismount = s.dismount.saturating_sub(1);
    s.squish = s.squish.saturating_sub(1);
    s.flee = s.flee.saturating_sub(1);
    if s.flee == 0 {
        s.angry = None;
    }
    mob.reset_fall_distance();
    if let Some(id) = mob.vehicle() {
        ride(world, mob, &mut s, id);
        if let Ok(presentation) = mobs::require_presentation() {
            let variant = match s.variant {
                1 => "overworld",
                2 => "nether",
                _ => "end",
            };
            let attached = mob.vehicle().is_some();
            let pose = if attached {
                "attached"
            } else if s.flying {
                "fly"
            } else {
                ""
            };
            presentation.set(world, mob, pose, variant);
            let mut eye = mobs::MobPart::new("eye");
            eye.visible = !s.missing_eye;
            let mut body = mobs::MobPart::new("body");
            if attached {
                body.rotation[0] = std::f32::consts::FRAC_PI_2;
            }
            presentation.set_parts(world, mob, &[eye, body]);
            if let Ok(client) = moddedmc_api::client_presentation::require() {
                client.set_mob_overlay(world, mob, variant);
            }
        }
        s.save(mob);
        return;
    }
    s.attach = 0;
    s.rotation += s.rotation_velocity;
    if s.rotation > std::f32::consts::TAU {
        s.rotation -= std::f32::consts::TAU;
        if random(10) == 0 {
            s.rotation_velocity = 0.2 / (1. + unit() as f32);
        }
    }
    if s.rotation < std::f32::consts::PI {
        s.pulse = if s.rotation / std::f32::consts::PI > 0.75 {
            1.
        } else {
            0.01
        };
        if s.pulse == 1. && s.squish == 0 && s.flying {
            s.squish = 20;
            sound(world, mob, "alexsmobs:enderiophage_squish", 3.);
        }
    }
    let mut motion = v.motion;
    if s.flying {
        motion = motion.map(|x| x * s.pulse);
        s.time_flying = s.time_flying.saturating_add(1);
        if v.on_ground && s.time_flying > 100 {
            s.flying = false;
        }
    } else {
        s.time_flying = 0;
    }
    let horizontal = s.flying.then(|| mob.horizontal_collision()).flatten();
    motion[1] = vertical_flight_motion(motion[1], v.on_ground, s.flying, horizontal);
    if motion != v.motion {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    if let Ok(presentation) = mobs::require_presentation() {
        let variant = match s.variant {
            1 => "overworld",
            2 => "nether",
            _ => "end",
        };
        let attached = mob.vehicle().is_some();
        let pose = if attached {
            "attached"
        } else if s.flying {
            "fly"
        } else {
            ""
        };
        presentation.set(world, mob, pose, variant);
        let mut eye = mobs::MobPart::new("eye");
        eye.visible = !s.missing_eye;
        let mut body = mobs::MobPart::new("body");
        if attached {
            body.rotation[0] = std::f32::consts::FRAC_PI_2;
        }
        presentation.set_parts(world, mob, &[eye, body]);
        if let Ok(client) = moddedmc_api::client_presentation::require() {
            client.set_mob_overlay(world, mob, variant);
        }
    }
    s.save(mob);
}
fn flu_tick(world: World<'_>, entity: Entity<'_>, effect: abi::EffectInstance) -> bool {
    if effect.duration == 1
        && let (Ok(m), Ok(es), Some(v)) = (mobs::require(), entities::require(), entity.view())
    {
        let count = u32::from(effect.amplifier) + 1;
        entity.hurt("minecraft:magic", count as f32 * 10.);
        for _ in 0..count {
            if let Some(id) = m.spawn(world, KIND, v.position) {
                es.with_entity(world, id, |phage| {
                    // Original EffectEnderFlu copies its host's position *and* rotation.
                    phage.change(&EntityChange {
                        mask: entities::SET_YAW,
                        yaw: v.yaw,
                        ..Default::default()
                    });
                    phage.set_pitch(v.pitch);
                    State {
                        variant: variant(world),
                        flee: 20,
                        ..Default::default()
                    }
                    .save(phage)
                });
            }
        }
    }
    true
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::Dimension)?;
    let m = mobs::require()?;
    for ext in [
        MobsExtension::Taming,
        MobsExtension::SuccessfulSpawns,
        MobsExtension::SpawnContext,
    ] {
        m.require_extension(ext)?;
    }
    let es = entities::require()?;
    for ext in [
        EntitiesExtension::Carriers,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::IncomingDamage,
    ] {
        es.require_extension(ext)?;
    }
    mobs::require_loot()?.require_select_default()?;
    let fx = effects::require()?;
    fx.require_mob_sounds()?;
    fx.require_game_events()?;
    fx.require_custom_effects()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:husk",
            attributes: ATTRIBUTES,
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.85, 1.95, 1.8], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:end_midlands",
            category: SpawnCategory::Creature,
            weight: 4,
            min_count: 2,
            max_count: 2,
            location: SpawnLocation::Unrestricted,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (MOVE, 1, goal_control::MOVE),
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
    m.on_spawned(reg, KIND, spawned)?;
    m.on_spawn_context(reg, KIND, egg_skin)?;
    m.on_death(reg, KIND, death)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    let fx = effects::require().map_err(missing)?;
    fx.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:enderiophage_hurt",
        "alexsmobs:enderiophage_hurt",
        "alexsmobs:enderiophage_walk",
    )?;
    fx.register_custom_effect(reg, FLU, EffectCategory::Harmful, 0x6836aa, &[], flu_tick)
}

#[cfg(test)]
mod vertical_flight_tests {
    use super::vertical_flight_motion;

    #[test]
    fn descent_is_damped_before_the_promoted_horizontal_lift() {
        let lift = f64::from(0.2_f32);
        assert_eq!(
            vertical_flight_motion(-1.0, false, true, Some(true)),
            -0.6 + lift
        );
        assert_eq!(vertical_flight_motion(-1.0, false, true, Some(false)), -0.6);
        assert_eq!(vertical_flight_motion(-1.0, false, true, None), -0.6);
        assert_eq!(
            vertical_flight_motion(0.25, false, true, Some(true)),
            0.25 + lift
        );
    }

    #[test]
    fn lift_requires_current_flight_but_not_an_airborne_flag() {
        let lift = f64::from(0.2_f32);
        assert_eq!(vertical_flight_motion(0., true, true, Some(true)), lift);
        assert_eq!(
            vertical_flight_motion(-1., true, true, Some(true)),
            -1. + lift
        );
        assert_eq!(vertical_flight_motion(-1., false, false, Some(true)), -0.6);
        assert_eq!(vertical_flight_motion(-1., true, false, Some(true)), -1.);
        assert_eq!(vertical_flight_motion(0.25, false, true, None), 0.25);
    }
}
