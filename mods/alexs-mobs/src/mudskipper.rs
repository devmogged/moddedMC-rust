//! Alex's Mobs 1.22.9: EntityMudskipper and its attack/display goals.
use super::{pack2_items as items, random};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    interaction::{self, UseMob, UseOnBlock, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const KIND: &str = "alexsmobs:mudskipper";
pub const SIT: u64 = 0x4d53_1001;
pub const FOLLOW: u64 = 0x4d53_1002;
pub const ATTACK: u64 = 0x4d53_1003;
pub const WATER: u64 = 0x4d53_1004;
pub const TEMPT: u64 = 0x4d53_1005;
pub const DISPLAY: u64 = 0x4d53_1006;
pub const WANDER: u64 = 0x4d53_1007;
pub const BUCKET: &str = "alexsmobs:mudskipper_bucket";
const TAME: &str = "alexsmobs:mudskipper_tameables";
const BREED: &str = "alexsmobs:mudskipper_breedables";
const FOOD: &str = "alexsmobs:mudskipper_foodstuffs";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Shot {
    id: i32,
    uuid: [u8; 16],
    age: u32,
    velocity: [f64; 3],
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct State {
    owner: Option<[u8; 16]>,
    command: u8,
    swim: i32,
    cooldown: u32,
    mouth: u32,
    shoot: u32,
    tempt_cooldown: u8,
    follow_repath: u8,
    partner: Option<[u8; 16]>,
    display_ticks: u32,
    angle: f64,
    direction: bool,
    center: Option<[f64; 3]>,
    destination: Option<[f64; 3]>,
    owner_hit: Option<i32>,
    owner_attack: Option<i64>,
    last_hit: Option<i32>,
    shots: Vec<Shot>,
    initialized: bool,
    from_bucket: bool,
    bucket_health: Option<f32>,
    bucket_age: Option<i32>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            owner: None,
            command: 0,
            swim: -1000,
            cooldown: 100,
            mouth: 0,
            shoot: 0,
            tempt_cooldown: 0,
            follow_repath: 0,
            partner: None,
            display_ticks: 0,
            angle: 0.,
            direction: false,
            center: None,
            destination: None,
            owner_hit: None,
            owner_attack: None,
            last_hit: None,
            shots: Vec::new(),
            initialized: false,
            from_bucket: false,
            bucket_health: None,
            bucket_age: None,
        }
    }
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
            .filter(|s| s.command < 3)
            .unwrap_or_default()
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        mobs::require().is_ok_and(|m| serde_json::to_vec(self).is_ok_and(|b| m.set_state(mob, &b)))
    }
    fn timers(&mut self, wet: bool) {
        self.swim = if wet {
            self.swim.saturating_add(1)
        } else {
            self.swim.saturating_sub(1)
        };
        self.cooldown = self.cooldown.saturating_sub(1);
        self.mouth = self.mouth.saturating_sub(1);
        self.tempt_cooldown = self.tempt_cooldown.saturating_sub(1);
    }
    fn enter(&self, hurt: bool) -> bool {
        self.partner.is_none() && (hurt || self.swim <= -1000)
    }
    fn can_follow(&self, distance: f64, active_target: bool, continuing: bool) -> bool {
        self.command == 1
            && !active_target
            && if continuing {
                distance > 2.
            } else {
                distance >= 4.
            }
    }
    fn leave(&self) -> bool {
        self.swim > 200 || self.partner.is_some()
    }
    fn clear_display(&mut self) {
        self.partner = None;
        self.display_ticks = 0;
        self.angle = 0.;
        self.center = None;
    }
    fn advance_angle(&mut self) {
        if self.direction {
            if self.angle < 180. {
                self.angle += 10.;
            } else {
                self.direction = false;
            }
        }
        if !self.direction {
            if self.angle > -180. {
                self.angle -= 10.;
            } else {
                self.direction = true;
            }
        }
    }
}
fn pos(p: [f64; 3]) -> Pos {
    let [x, y, z] = p.map(|v| v.floor() as i32);
    Pos { x, y, z }
}
fn offset(p: Pos, x: i32, y: i32, z: i32) -> Pos {
    Pos {
        x: p.x + x,
        y: p.y + y,
        z: p.z + z,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]
}
fn block(world: World<'_>, p: Pos) -> Option<String> {
    let mut raw = [content::UNLOADED_STATE];
    if !world.read(&[p], &mut raw) || raw[0] == content::UNLOADED_STATE {
        return None;
    }
    content::require().ok()?.describe_state(raw[0])
}
fn substrate(id: &str) -> bool {
    matches!(
        id.split('[').next().unwrap_or(id),
        "minecraft:mud" | "minecraft:muddy_mangrove_roots"
    )
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    block(world, offset(check.position, 0, -1, 0)).is_some_and(|id| substrate(&id))
        && world.block_solid(check.position) == Some(false)
}
fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}
fn wet(world: World<'_>, e: Entity<'_>) -> bool {
    e.water_contact().map_or_else(
        || e.view().is_some_and(|v| water(world, pos(v.position))),
        |v| v.0,
    )
}
fn living(e: Entity<'_>) -> bool {
    e.flags() & entities::ENTITY_ALIVE != 0
        && e.view()
            .is_some_and(|v| v.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER) != 0)
}
fn allied(m: mobs::Mobs, mob: Entity<'_>, s: &State, other: Entity<'_>) -> bool {
    m.allied(mob, other)
        || s.owner.is_some_and(|u| {
            m.uuid(other) == Some(u)
                || m.pet_owner(other) == Some(u)
                || (m.kind(other) == Some(KIND) && State::load(other).owner == Some(u))
        })
}
pub(super) fn projectile_allied(m: mobs::Mobs, mob: Entity<'_>, other: Entity<'_>) -> bool {
    allied(m, mob, &State::load(mob), other)
}
fn sound(world: World<'_>, mob: Entity<'_>, name: &str, pitch: f32) {
    if let (Ok(f), Some(v)) = (effects::require(), mob.view()) {
        f.play_sound(world, v.position, name, 6, 1., pitch);
    }
}
fn eat(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    s.mouth = 10;
    sound(world, mob, "minecraft:entity.strider.eat", 1.);
    if let (Ok(f), Some(v)) = (effects::require(), mob.view()) {
        f.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
    }
}
fn unit() -> f64 {
    random(1 << 24) as f64 / (1 << 24) as f64
}
fn gaussian() -> f64 {
    (-2. * (1. - unit()).ln()).sqrt() * (std::f64::consts::TAU * unit()).cos()
}
fn aim(from: [f64; 3], to: [f64; 3], noise: [f64; 3]) -> [f64; 3] {
    let mut d = std::array::from_fn::<_, 3, _>(|i| to[i] - from[i]);
    d[1] += d[0].hypot(d[2]) * 0.4;
    let len = d.iter().map(|v| v * v).sum::<f64>().sqrt();
    std::array::from_fn(|i| {
        if len > 1e-7 {
            d[i] / len + noise[i] * 0.075
        } else {
            0.
        }
    })
}
fn projectile_motion(v: [f64; 3]) -> [f64; 3] {
    [v[0] * 0.9, v[1] * 0.9 - 0.06, v[2] * 0.9]
}
fn spit(world: World<'_>, mob: Entity<'_>, s: &mut State, to: [f64; 3]) {
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    let yaw = f64::from(v.yaw).to_radians();
    let from = [
        v.position[0] - yaw.sin() * 0.2,
        v.position[1],
        v.position[2] + yaw.cos() * 0.2,
    ];
    let velocity = aim(from, to, std::array::from_fn(|_| gaussian()));
    if let Some(owner) = m.uuid(mob)
        && super::mud_ball::spawn(world, owner, from, velocity)
    {
        s.shoot = 10 + random(10) as u32;
        s.mouth = 10;
        sound(
            world,
            mob,
            "alexsmobs:mudskipper_spit",
            1. + ((unit() - unit()) * 0.2) as f32,
        );
        if let Ok(f) = effects::require() {
            f.emit_game_event(
                world,
                "minecraft:projectile_shoot",
                v.position,
                Some(mob.id()),
            );
        }
    }
}
fn tick_shots(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
        return;
    };
    let mut shots = std::mem::take(&mut s.shots);
    shots.retain_mut(|shot| {
        es.with_entity(world, shot.id, |actor| {
            if m.uuid(actor) != Some(shot.uuid) {
                return false;
            }
            shot.age += 1;
            if shot.age >= 100 {
                actor.discard();
                return false;
            }
            let velocity = projectile_motion(shot.velocity);
            match m.step_controlled_projectile_hit(actor, velocity, |e| {
                e.id() != mob.id() && living(e) && !allied(m, mob, s, e)
            }) {
                Some((mobs::ProjectileStep::Miss(_), _)) => {
                    shot.velocity = velocity.map(|x| x * 0.99);
                    true
                }
                Some((mobs::ProjectileStep::Entity(_), Some((id, mult)))) => {
                    es.with_entity(world, id, |e| {
                        m.hurt_from(
                            e,
                            actor,
                            mob,
                            "minecraft:mob_projectile",
                            (1 + random(3)) as f32 * mult,
                        );
                        if let Ok(f) = effects::require() {
                            f.add_effect_with_flags(
                                e,
                                "minecraft:slowness",
                                60,
                                0,
                                false,
                                true,
                                true,
                            );
                        }
                    });
                    actor.discard();
                    false
                }
                _ => {
                    actor.discard();
                    false
                }
            }
        })
        .unwrap_or(false)
    });
    s.shots = shots;
}
fn acquire(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(es), Ok(ai)) = (mobs::require(), entities::require(), mob_ai::require()) else {
        return;
    };
    let valid = |id, s: &State| {
        es.with_entity(world, id, |e| {
            living(e) && e.id() != mob.id() && !allied(m, mob, s, e)
        })
        .unwrap_or(false)
    };
    let owner = s.owner.and_then(|u| m.by_uuid(world, &u));
    if let Some((id, stamp)) =
        owner.and_then(|id| es.with_entity(world, id, |e| ai.last_hurt_by(e)).flatten())
        && s.owner_hit != Some(stamp)
    {
        s.owner_hit = Some(stamp);
        if valid(id, s) {
            ai.set_target(world, mob, Some(id));
            return;
        }
    }
    if let Some((id, stamp)) =
        owner.and_then(|id| es.with_entity(world, id, |e| m.last_hurt_mob(e)).flatten())
        && s.owner_attack != Some(stamp)
    {
        s.owner_attack = Some(stamp);
        if valid(id, s) {
            ai.set_target(world, mob, Some(id));
            return;
        }
    }
    if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(stamp)
    {
        s.last_hit = Some(stamp);
        s.mouth = 10;
        if s.owner.is_some() && valid(id, s) {
            ai.set_target(world, mob, Some(id));
            return;
        }
    }
    if ai.target(mob).is_some_and(|id| !valid(id, s)) {
        ai.set_target(world, mob, None);
    }
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    if !s.initialized {
        s.initialized = true;
        s.cooldown = 100 + random(100) as u32;
    }
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native_goal_kind::ESCAPE_DANGER, 6, 1., ""),
            (native_goal_kind::LOOK_AROUND, 10, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 11, 6., "minecraft:player"),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let wet = wet(world, mob);
    s.timers(wet);
    acquire(world, mob, &mut s);
    if s.command == 2 {
        ai.stop(mob);
    }
    if wet {
        mob.set_air_supply(300);
    }
    tick_shots(world, mob, &mut s);
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if s.command == 2 {
                "sit"
            } else if s.partner.is_some() {
                "display"
            } else if wet && !v.on_ground {
                "swim"
            } else if s.mouth > 0 {
                "mouth_open"
            } else {
                ""
            },
            "",
        );
    }
    s.save(mob);
    // shortcut: the frog carrier supplies amphibious movement; exact Java swim controller is unavailable.
}
pub fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    (State::load(mob).command == 2).then_some([0.; 3])
}
fn destination(world: World<'_>, origin: Pos, want_water: bool) -> Option<[f64; 3]> {
    let mut result = None;
    for _ in 0..if want_water { 15 } else { 8 } {
        let mut p = if want_water {
            offset(origin, random(10) as i32 - 5, 3, random(10) as i32 - 5)
        } else {
            offset(
                origin,
                random(47) as i32 - 23,
                random(15) as i32 - 7,
                random(47) as i32 - 23,
            )
        };
        for _ in 0..16 {
            if water(world, p) || world.block_solid(p) != Some(false) || p.y <= 1 {
                break;
            }
            if !want_water && world.block_solid(offset(p, 0, -1, 0)) == Some(true) {
                break;
            }
            p.y -= 1;
        }
        if want_water && water(world, p) {
            result = Some(center(p));
        }
        if !want_water
            && world.block_solid(p) == Some(false)
            && world.block_solid(offset(p, 0, -1, 0)) == Some(true)
            && (-2..=2)
                .all(|x| (-2..=2).all(|z| (-1..=0).all(|y| !water(world, offset(p, x, y, z)))))
        {
            return Some(center(p));
        }
    }
    result
}
fn display_eligible(m: mobs::Mobs, e: Entity<'_>, s: &State) -> bool {
    s.command == 0
        && s.cooldown == 0
        && m.age(e).is_some_and(|age| age >= 0)
        && m.is_in_love(e) != Some(true)
        && m.passengers(e).is_empty()
        && e.vehicle().is_none()
}
fn display(world: World<'_>, mob: Entity<'_>, s: &mut State, phase: u32) -> bool {
    let (Ok(m), Ok(es), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        if let Some(id) = s.partner.and_then(|u| m.by_uuid(world, &u)) {
            es.with_entity(world, id, |e| {
                let mut p = State::load(e);
                if p.partner == m.uuid(mob) {
                    p.clear_display();
                    p.save(e);
                }
            });
        }
        s.clear_display();
        ai.stop(mob);
        return false;
    }
    if !display_eligible(m, mob, s) || ai.target(mob).is_some() {
        return false;
    }
    if phase == goal_phase::CAN_START && s.partner.is_none() {
        // Java requires the initiating animal airborne, but the candidate grounded.
        if v.on_ground || random(30) != 0 {
            return false;
        }
        let Some((id, _)) = items::nearest(world, mob, 16., |e| {
            if m.kind(e) != Some(KIND) || !e.view().is_some_and(|v| v.on_ground) {
                return false;
            }
            let p = State::load(e);
            p.partner.is_none() && display_eligible(m, e, &p)
        }) else {
            return false;
        };
        let Some(uuid) = m.uuid(mob) else {
            return false;
        };
        s.direction = random(2) == 0;
        s.partner = es
            .with_entity(world, id, |e| {
                let mut p = State::load(e);
                p.partner = Some(uuid);
                p.direction = !s.direction;
                p.save(e).then(|| m.uuid(e)).flatten()
            })
            .flatten();
    }
    let Some(id) = s.partner.and_then(|u| m.by_uuid(world, &u)) else {
        s.clear_display();
        return false;
    };
    es.with_entity(world, id, |e| {
        let mut p = State::load(e);
        if !living(e) || p.cooldown != 0 || p.partner != m.uuid(mob) {
            s.clear_display();
            return false;
        }
        if phase == goal_phase::START {
            s.display_ticks = 0;
            s.angle = 0.;
        }
        if phase != goal_phase::TICK {
            return true;
        }
        let Some(other) = e.view() else { return false };
        if s.center.is_none() || random(100) == 0 {
            s.center = Some(std::array::from_fn(|i| {
                (v.position[i] + other.position[i]) * 0.5
            }));
        }
        let dx = v.position[0] - other.position[0];
        let dz = v.position[2] - other.position[2];
        let d = dx.hypot(dz);
        if d > 3. {
            ai.walk_to(mob, other.position, 1.);
            return true;
        }
        s.advance_angle();
        if d < 0.8 && v.on_ground && other.on_ground {
            s.direction = !s.direction;
            p.direction = !s.direction;
            s.mouth = 10 + random(20) as u32;
            let mut motion = other.motion;
            motion[0] += 0.2 * unit();
            motion[1] += 0.35;
            motion[2] += 0.2 * unit();
            e.change(&EntityChange {
                mask: abi::SET_MOTION,
                motion,
                ..Default::default()
            });
        }
        let r = 1.5 + unit();
        let angle = s.angle.to_radians();
        let mut at = s.center.unwrap_or(v.position);
        at[0] += r * angle.sin();
        at[2] += r * angle.cos();
        ai.walk_to(mob, at, 0.8 + unit() * 0.5);
        ai.look_at(mob, at);
        s.display_ticks += 1;
        p.display_ticks += 1;
        if s.display_ticks > 400 || (v.position[1] - other.position[1]).abs() > 2. {
            s.cooldown = 200 + random(200) as u32;
            p.cooldown = 200 + random(200) as u32;
            s.clear_display();
            p.clear_display();
            ai.stop(mob);
            ai.stop(e);
        }
        p.save(e);
        true
    })
    .unwrap_or(false)
}
pub fn owns(key: u64) -> bool {
    matches!(
        key,
        SIT | FOLLOW | ATTACK | WATER | TEMPT | DISPLAY | WANDER
    )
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
    if key == DISPLAY {
        let result = display(world, mob, &mut s, phase);
        s.save(mob);
        return result;
    }
    if phase == goal_phase::STOP {
        if key == ATTACK {
            s.shoot = 0;
        }
        if key == TEMPT {
            s.tempt_cooldown = 100;
        }
        if key == FOLLOW {
            s.follow_repath = 0;
        }
        if matches!(key, WATER | WANDER) {
            s.destination = None;
        }
        s.save(mob);
        ai.stop(mob);
        return false;
    }
    let tick = phase == goal_phase::TICK;
    if key == SIT {
        if tick && s.command == 2 {
            ai.stop(mob);
        }
        return s.command == 2;
    }
    if s.command == 2 {
        return false;
    }
    match key {
        FOLLOW => {
            if s.command != 1 {
                return false;
            }
            let Some(id) = s.owner.and_then(|u| m.by_uuid(world, &u)) else {
                return false;
            };
            es.with_entity(world, id, |e| {
                let Some(other) = e.view() else { return false };
                let d = items::distance(v.position, other.position);
                if m.game_mode(e) == Some(3)
                    || !s.can_follow(d, ai.target(mob).is_some(), phase != goal_phase::CAN_START)
                    || (phase == goal_phase::CONTINUE && !ai.navigating(mob))
                {
                    return false;
                }
                if phase == goal_phase::START {
                    s.follow_repath = 0;
                    s.save(mob);
                }
                if tick {
                    ai.look_at(mob, other.position);
                    s.follow_repath = s.follow_repath.saturating_sub(1);
                    if s.follow_repath == 0 {
                        s.follow_repath = 10;
                        if mob.vehicle().is_none() {
                            ai.walk_to(mob, other.position, 1.3);
                        }
                    }
                    s.save(mob);
                }
                true
            })
            .unwrap_or(false)
        }
        ATTACK => {
            let Some(id) = ai.target(mob) else {
                return false;
            };
            let result = es
                .with_entity(world, id, |e| {
                    if !living(e) || allied(m, mob, &s, e) {
                        return false;
                    }
                    if !tick {
                        return true;
                    }
                    let Some(other) = e.view() else { return false };
                    s.shoot = s.shoot.saturating_sub(1);
                    let d = items::distance(v.position, other.position);
                    let mut eye = v.position;
                    eye[1] += mob.eye_height().unwrap_or(0.37);
                    let mut at = other.position;
                    at[1] += e.eye_height().unwrap_or(0.5);
                    let visible = world
                        .raycast(eye, at, Some(mob.id()))
                        .is_some_and(|(block, _)| block.is_none());
                    let width = e.body().map_or(0.6, |b| b.max[0] - b.min[0]);
                    let own_width = mob.body().map_or(0.7, |b| b.max[0] - b.min[0]);
                    if visible && d < own_width + width + 3. {
                        ai.stop(mob);
                        ai.look_at(mob, at);
                        let dx = v.position[0] - other.position[0];
                        let dz = v.position[2] - other.position[2];
                        let norm = dx.hypot(dz);
                        if norm > 1e-6 {
                            mob.change(&EntityChange {
                                mask: abi::SET_MOTION,
                                motion: [dx / norm * 0.2, v.motion[1], dz / norm * 0.2],
                                ..Default::default()
                            });
                        }
                    } else {
                        ai.walk_to(mob, other.position, 1.5);
                    }
                    if visible && d < 8. && s.shoot == 0 {
                        at[1] = other.position[1]
                            + e.body().map_or(0.6, |b| (b.max[1] - b.min[1]) * 0.3);
                        spit(world, mob, &mut s, at);
                    }
                    true
                })
                .unwrap_or(false);
            if tick {
                s.save(mob);
            }
            result
        }
        TEMPT => {
            if s.tempt_cooldown > 0 {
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
                    .any(|id| items::tagged(TAME, &id))
            }) else {
                return false;
            };
            if tick {
                ai.look_at(mob, at);
                if items::distance(v.position, at) > 2.5 {
                    ai.walk_to(mob, at, 1.1);
                } else {
                    ai.stop(mob);
                }
            }
            true
        }
        WATER | WANDER => {
            let wet = wet(world, mob);
            if key == WATER
                && if wet {
                    !s.leave()
                } else {
                    !v.on_ground || !s.enter(ai.last_hurt_by(mob).is_some())
                }
            {
                return false;
            }
            if key == WANDER && (s.partner.is_some() || ai.target(mob).is_some()) {
                return false;
            }
            if phase == goal_phase::CAN_START {
                let chance = if key == WATER {
                    30
                } else if wet {
                    80
                } else {
                    120
                };
                if random(chance) != 0 && !(key == WATER && ai.target(mob).is_some()) {
                    return false;
                }
                s.destination = if key == WATER {
                    destination(world, pos(v.position), !wet)
                } else if wet {
                    (0..15).find_map(|_| {
                        let p = offset(
                            pos(v.position),
                            random(15) as i32 - 7,
                            random(7) as i32 - 3,
                            random(15) as i32 - 7,
                        );
                        water(world, p).then(|| center(p))
                    })
                } else {
                    destination(world, pos(v.position), false)
                };
                s.save(mob);
            }
            let Some(at) = s.destination else {
                return false;
            };
            if phase == goal_phase::CONTINUE {
                return ai.navigating(mob) && items::distance(v.position, at) > 0.8;
            }
            if tick || phase == goal_phase::START {
                ai.walk_to(mob, at, 1.);
            }
            true
        }
        _ => false,
    }
}
fn stack(id: &str) -> super::MobNbt {
    super::MobNbt::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
    ])
}
fn bucket_bytes(s: &State) -> Option<Vec<u8>> {
    let mut b = stack(BUCKET);
    let saved = serde_json::to_string(s).ok()?;
    b.insert(
        "components".into(),
        Value::Compound(super::MobNbt::from([(
            "minecraft:custom_data".into(),
            Value::Compound(super::MobNbt::from([(
                "MudskipperData".into(),
                Value::String(saved),
            )])),
        )])),
    );
    fastnbt::to_bytes(&b).ok()
}
fn bucket_state(b: &[u8]) -> Option<State> {
    let n = fastnbt::from_bytes::<super::MobNbt>(b).ok()?;
    let Value::Compound(c) = n.get("components")? else {
        return None;
    };
    let Value::Compound(d) = c.get("minecraft:custom_data")? else {
        return None;
    };
    let Value::String(s) = d.get("MudskipperData")? else {
        return None;
    };
    serde_json::from_str::<State>(s)
        .ok()
        .filter(|s| s.command < 3)
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let mut s = State::load(mob);
    let id = click
        .stack
        .read()
        .and_then(|b| items::item(&b))
        .unwrap_or_default();
    if id == "minecraft:water_bucket" {
        let mut saved = State {
            owner: s.owner,
            command: s.command,
            cooldown: s.cooldown,
            initialized: true,
            from_bucket: true,
            bucket_health: m.health(mob).map(|(h, _)| h),
            bucket_age: m.age(mob),
            ..Default::default()
        };
        saved.clear_display();
        if bucket_bytes(&saved).is_none_or(|b| !click.give(&b)) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        if let Ok(es) = entities::require() {
            for shot in s.shots {
                es.with_entity(click.world, shot.id, |e| {
                    if m.uuid(e) == Some(shot.uuid) {
                        e.discard();
                    }
                });
            }
        }
        sound(click.world, mob, "minecraft:item.bucket.fill_fish", 1.);
        mob.discard();
        return UseResult::Success;
    }
    let uuid = m.uuid(player);
    if s.owner.is_none() && items::tagged(TAME, &id) {
        let success = random(2) == 0 && uuid.is_some();
        if success {
            s.owner = uuid;
            m.make_persistent(mob);
        }
        eat(click.world, mob, &mut s);
        if !s.save(mob) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        m.tame_effect(click.world, mob, success);
        return UseResult::Success;
    }
    if s.owner.is_some()
        && items::tagged(BREED, &id)
        && m.feed_breeding(mob, player, &mut click.stack)
    {
        return UseResult::Success;
    }
    if s.owner.is_some() && items::tagged(FOOD, &id) {
        if m.health(mob).is_some_and(|(h, max)| h < max) && m.heal(mob, 5.) {
            if !click.creative {
                click.stack.shrink(1);
            }
            eat(click.world, mob, &mut s);
            s.save(mob);
            return UseResult::Success;
        }
        return UseResult::Pass;
    }
    if s.owner.is_some() && s.owner == uuid && !items::tagged(BREED, &id) {
        s.command = (s.command + 1) % 3;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        m.message(player, ["Roam", "Follow", "Sit"][s.command as usize], true);
        return UseResult::Success;
    }
    UseResult::Pass
}
pub fn empty_bucket(click: &mut UseOnBlock<'_>) -> UseResult {
    let (Ok(m), Ok(es), Ok(c)) = (mobs::require(), entities::require(), content::require()) else {
        return UseResult::Fail;
    };
    let Some(&[dx, dy, dz]) = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(click.face as usize) else {
        return UseResult::Fail;
    };
    let p = offset(click.position, dx, dy, dz);
    if click.stack.count() == 0
        || (!water(click.world, p)
            && !block(click.world, p).is_some_and(|b| {
                matches!(
                    b.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            }))
    {
        return UseResult::Fail;
    }
    let mut before = [content::UNLOADED_STATE];
    let Some(water) = c.state("minecraft:water[level=0]") else {
        return UseResult::Fail;
    };
    if !click.world.read(&[p], &mut before) || before[0] == content::UNLOADED_STATE {
        return UseResult::Fail;
    }
    let changed = before[0] != water;
    if changed && !super::replace_block(click.world, p, before[0], water) {
        return UseResult::Fail;
    }
    let Some(id) = m.spawn(click.world, KIND, center(p)) else {
        if changed {
            super::replace_block(click.world, p, water, before[0]);
        }
        return UseResult::Fail;
    };
    let mut s = click
        .stack
        .read()
        .and_then(|b| bucket_state(&b))
        .unwrap_or_default();
    s.from_bucket = true;
    let restored = es
        .with_entity(click.world, id, |e| {
            m.make_persistent(e);
            if let Some(age) = s.bucket_age.take() {
                m.set_age(e, age);
            }
            if let Some(h) = s.bucket_health.take()
                && let Ok(health) = mobs::require_health()
            {
                health.set(e, h);
            }
            s.save(e)
        })
        .unwrap_or(false);
    if !restored
        || (!click.creative
            && fastnbt::to_bytes(&stack("minecraft:bucket"))
                .ok()
                .is_none_or(|b| !click.give(&b)))
    {
        es.with_entity(click.world, id, |e| e.discard());
        if changed {
            super::replace_block(click.world, p, water, before[0]);
        }
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    if let Ok(f) = effects::require() {
        f.play_sound(
            click.world,
            center(p),
            "minecraft:item.bucket.empty_fish",
            6,
            1.,
            1.,
        );
    }
    UseResult::Success
}
fn death(world: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, "alexsmobs:entities/mudskipper");
    }
    if let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) {
        for shot in State::load(mob).shots {
            es.with_entity(world, shot.id, |e| {
                if m.uuid(e) == Some(shot.uuid) {
                    e.discard();
                }
            });
        }
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let m = mobs::require()?;
    for ext in [
        MobsExtension::Taming,
        MobsExtension::LogicalBreeding,
        MobsExtension::CombatHistory,
        MobsExtension::PetsSeats,
        MobsExtension::ControlledProjectiles,
        MobsExtension::ControlledProjectileHit,
    ] {
        m.require_extension(ext)?;
    }
    let c = content::require()?;
    for ext in [
        WorldExtension::FluidId,
        WorldExtension::BlockSolid,
        WorldExtension::DescribeState,
        WorldExtension::Raycast,
        WorldExtension::CompareState,
    ] {
        c.require_extension(ext)?;
    }
    let e = entities::require()?;
    for ext in [
        EntitiesExtension::PlayerInventory,
        EntitiesExtension::MobGeometry,
        EntitiesExtension::WaterContact,
        EntitiesExtension::Carriers,
    ] {
        e.require_extension(ext)?;
    }
    mobs::require_health()?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    mob_ai::require_goal_control()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_effect_flags()?;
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
            carrier: "minecraft:frog",
            attributes: &[
                ("minecraft:max_health", 12.),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:follow_range", 32.),
                ("minecraft:armor", 0.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.7, 0.44, 0.374], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:mangrove_swamp|terralith:cave/underground_jungle",
            category: SpawnCategory::Creature,
            weight: 28,
            min_count: 2,
            max_count: 4,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (SIT, 0, goal_control::MOVE | goal_control::JUMP),
        (FOLLOW, 1, goal_control::MOVE | goal_control::LOOK),
        (ATTACK, 2, goal_control::MOVE | goal_control::LOOK),
        (WATER, 3, goal_control::MOVE | goal_control::LOOK),
        (TEMPT, 4, goal_control::MOVE | goal_control::LOOK),
        (DISPLAY, 7, goal_control::MOVE | goal_control::LOOK),
        (WANDER, 8, goal_control::MOVE),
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
    m.add_breeding_goal(reg, KIND, 5, 0.8)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:mudskipper_hurt",
        "alexsmobs:mudskipper_hurt",
        "alexsmobs:mudskipper_walk",
    )?;
    moddedmc_api::items::require().map_err(missing)?.add_item(
        reg,
        &moddedmc_api::items::Item {
            id: BUCKET,
            display_name: "Bucket of Mudskipper",
            carrier: "minecraft:cod_bucket",
            model: "minecraft:item/cod_bucket",
        },
    )?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        abi::carrier_behavior::EGG_LAYING,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follow_yields_to_combat_and_temptation_observes_cooldown() {
        let mut s = State {
            command: 1,
            tempt_cooldown: 100,
            ..Default::default()
        };
        assert!(s.can_follow(4., false, false));
        assert!(!s.can_follow(3.99, false, false));
        assert!(!s.can_follow(2., false, true));
        assert!(s.can_follow(2.01, false, true));
        assert!(!s.can_follow(30., true, false));
        for _ in 0..99 {
            s.timers(false);
        }
        assert_eq!(s.tempt_cooldown, 1);
        s.timers(false);
        assert_eq!(s.tempt_cooldown, 0);
    }

    #[test]
    fn spawn_substrate() {
        assert!(substrate("minecraft:mud"));
        assert!(substrate("minecraft:muddy_mangrove_roots[axis=y]"));
        assert!(!substrate("minecraft:mangrove_roots"));
        assert!(!substrate("minecraft:clay"));
    }
    #[test]
    fn swim_thresholds() {
        let mut s = State::default();
        assert!(s.enter(false));
        s.timers(true);
        assert!(!s.enter(false));
        assert!(s.enter(true));
        for _ in 0..1199 {
            s.timers(true);
        }
        assert_eq!(s.swim, 200);
        assert!(!s.leave());
        s.timers(true);
        assert!(s.leave());
    }
    #[test]
    fn spit_arc_and_drag() {
        let v = aim([0.; 3], [5., 0., 0.], [0.; 3]);
        assert!((v[1] / v[0] - 0.4).abs() < 1e-10);
        assert!((v.iter().map(|x| x * x).sum::<f64>() - 1.).abs() < 1e-10);
        let next = projectile_motion([1., 0., 0.]);
        assert!((next[0] - 0.9).abs() < 1e-10);
        assert!((next[1] + 0.06).abs() < 1e-10);
    }
    #[test]
    fn bucket_preserves_owner_and_command() {
        let s = State {
            owner: Some([7; 16]),
            command: 2,
            cooldown: 237,
            from_bucket: true,
            bucket_health: Some(8.),
            bucket_age: Some(-1200),
            ..Default::default()
        };
        let restored = bucket_state(&bucket_bytes(&s).unwrap()).unwrap();
        assert_eq!(restored.owner, s.owner);
        assert_eq!(restored.command, 2);
        assert_eq!(restored.cooldown, 237);
        assert_eq!(restored.bucket_health, Some(8.));
        assert_eq!(restored.bucket_age, Some(-1200));
    }
    #[test]
    fn display_angle_reverses_at_limits() {
        let mut s = State {
            direction: true,
            angle: 170.,
            ..Default::default()
        };
        s.advance_angle();
        assert_eq!(s.angle, 180.);
        s.advance_angle();
        assert_eq!(s.angle, 170.);
        assert!(!s.direction);
    }
}
