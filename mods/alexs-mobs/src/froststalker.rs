//! Froststalker from Alex's Mobs 1.22.9.
use super::{pack2_items::distance, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:froststalker";
pub const TARGET: u64 = 63671;
pub const MELEE: u64 = 63672;
pub const FOLLOW: u64 = 63673;
pub const FLEE: u64 = 63674;
pub const WATER: u64 = 63675;
const HELMET: &str = "alexsmobs:froststalker_helmet";
const BIOMES: &str = "minecraft:ice_spikes|minecraft:frozen_peaks|terralith:cave/frostfire_caves|terralith:frozen_cliffs|terralith:glacial_chasm|terralith:snowy_badlands|terralith:gravel_desert";
const ATTRIBUTES: &[(&str, f64)] = &[
    ("minecraft:max_health", 24.),
    ("minecraft:armor", 2.),
    ("minecraft:attack_damage", 4.5),
    ("minecraft:movement_speed", 0.3_f32 as f64),
    ("minecraft:follow_range", 32.),
];

pub fn require() -> Result<(), InterfaceUnavailable> {
    let e = entities::require()?;
    for extension in [
        EntitiesExtension::Attackable,
        EntitiesExtension::IncomingDamage,
        EntitiesExtension::WaterContact,
    ] {
        e.require_extension(extension)?;
    }
    mobs::require_presentation()?;
    moddedmc_api::equipment::require()?.require_living_armor()?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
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
            carrier: "minecraft:wolf",
            attributes: ATTRIBUTES,
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.95, 1.15, 1.15 * 0.85],
        false,
        "minecraft:powder_snow",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 20,
            min_count: 5,
            max_count: 7,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (FLEE, 1, goal_control::MOVE),
        (MELEE, 2, goal_control::MOVE | goal_control::LOOK),
        (FOLLOW, 5, goal_control::MOVE),
        (WATER, 6, goal_control::MOVE),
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
    m.add_breeding_goal(reg, KIND, 3, 1.)?;
    m.on_death(reg, KIND, death)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    entities::require()
        .map_err(missing)?
        .on_damage_accepted(reg, KIND, super::hurt)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:froststalker_idle",
        "alexsmobs:froststalker_hurt",
        "alexsmobs:froststalker_hurt",
        "minecraft:entity.wolf.step",
    )
}

fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn point(p: Pos) -> [f64; 3] {
    [f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5]
}
fn block_tag(world: World<'_>, p: Pos, tag: &str) -> bool {
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut state = [0];
    world.read(&[p], &mut state)
        && c.describe_state(state[0])
            .is_some_and(|s| t.contains("block", tag, s.split('[').next().unwrap_or(&s)))
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    let below = Pos { y: p.y - 1, ..p };
    world.raw_brightness(p, 0).is_some_and(|v| v > 8)
        && (world.block_solid(below) == Some(true)
            || block_tag(world, below, "alexsmobs:froststalker_spawns"))
}
fn loot(spikes: bool) -> &'static str {
    if spikes {
        "alexsmobs:entities/froststalker_spikes"
    } else {
        "alexsmobs:entities/froststalker"
    }
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, loot(State::load(mob).spikes));
    }
}
fn fire_damage(damage: &str) -> bool {
    matches!(
        damage,
        "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:lava"
            | "minecraft:hot_floor"
            | "minecraft:fireball"
            | "minecraft:unattributed_fireball"
    )
}
pub fn hurt_allowed(mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    if fire_damage(damage) {
        mob.set_incoming_damage(amount * 2.);
    }
    damage != "minecraft:fall"
}

type Identity = (i32, [u8; 16]);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Animation {
    #[default]
    None,
    Shove,
    Bite,
    Left,
    Right,
}
impl Animation {
    fn choose(roll: u64) -> Self {
        [Self::Shove, Self::Bite, Self::Left, Self::Right][roll as usize % 4]
    }
    fn length(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Bite => 13,
            _ => 12,
        }
    }
    fn strike(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Shove => 8,
            Self::Bite => 5,
            _ => 7,
        }
    }
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    spikes: bool,
    standing: i32,
    biped: bool,
    shake: u8,
    animation: Animation,
    frame: u8,
    target: Option<Identity>,
    leader: Option<Identity>,
    leader_timer: u16,
    follow_timer: u16,
    pursuit: u8,
    pursuit_max: u8,
    orbit: u16,
    clockwise: bool,
    will_jump: bool,
    tackling: bool,
    fire_timer: u16,
    fire_delay: u16,
    fire: Option<[f64; 3]>,
    flee_to: Option<[f64; 3]>,
    water_to: Option<[f64; 3]>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            spikes: true,
            standing: 0,
            biped: false,
            shake: 0,
            animation: Animation::None,
            frame: 0,
            target: None,
            leader: None,
            leader_timer: 100,
            follow_timer: 100,
            pursuit: 0,
            pursuit_max: 40,
            orbit: 0,
            clockwise: false,
            will_jump: false,
            tackling: false,
            fire_timer: 0,
            fire_delay: 20,
            fire: None,
            flee_to: None,
            water_to: None,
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
    fn stand(&mut self, ticks: i32) {
        self.biped = true;
        self.standing = ticks;
    }
    fn speed(&self) -> f64 {
        if self.shake > 0 {
            0.1_f32 as f64
        } else if self.biped {
            0.35_f32 as f64
        } else {
            0.25
        }
    }
    fn armor(&self) -> f64 {
        if self.spikes { 12. } else { 0. }
    }
    fn climate(&mut self, wet: bool, hot: bool, lose: bool) {
        if wet {
            self.spikes = true;
        } else if hot && lose {
            self.spikes = false;
        }
    }
    fn begin_shake(&mut self, roll: u8) {
        if self.spikes && self.shake == 0 {
            self.shake = 20 + roll % 60;
            self.stand(i32::from(self.shake) + 10);
        }
    }
    fn advance(&mut self) -> bool {
        if self.animation == Animation::None {
            return false;
        }
        let hit = self.frame == self.animation.strike();
        self.frame += 1;
        if self.frame >= self.animation.length() {
            self.animation = Animation::None;
            self.frame = 0;
        }
        hit
    }
}
fn identity(e: Entity<'_>) -> Option<Identity> {
    Some((e.id(), mobs::require().ok()?.uuid(e)?))
}
fn with_identity<T>(world: World<'_>, id: Identity, f: impl FnOnce(Entity<'_>) -> T) -> Option<T> {
    entities::require()
        .ok()?
        .with_entity(world, id.0, |e| (identity(e) == Some(id)).then(|| f(e)))
        .flatten()
}
fn player_disguise(player: bool, armor: Option<&[String; 4]>) -> bool {
    player && armor.is_some_and(|slots| slots[0] == HELMET)
}
fn helmet(e: Entity<'_>) -> bool {
    if e.registry_id() != "minecraft:player" {
        return false;
    }
    let armor = moddedmc_api::equipment::require()
        .ok()
        .and_then(|eq| eq.living_armor(e));
    player_disguise(true, armor.as_ref())
}
fn valid(mob: Entity<'_>, e: Entity<'_>) -> bool {
    let Ok(m) = mobs::require() else { return false };
    e.id() != mob.id()
        && e.flags() & entities::ENTITY_ALIVE != 0
        && e.is_attackable() == Some(true)
        && !matches!(m.game_mode(e), Some(1 | 3))
        && !m.allied(mob, e)
        && m.kind(e) != Some(KIND)
}
fn leader_ok(mob: Entity<'_>, e: Entity<'_>) -> bool {
    e.flags() & entities::ENTITY_ALIVE != 0
        && (mobs::require().ok().and_then(|m| m.kind(e)) == Some(KIND)
            || (helmet(e)
                && !mob_ai::require()
                    .ok()
                    .and_then(|ai| ai.last_hurt_by(mob))
                    .is_some_and(|(id, _)| id == e.id())))
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    if !click
        .stack
        .read()
        .and_then(|b| super::pack2_items::item(&b))
        .is_some_and(|id| super::pack2_items::tagged("alexsmobs:froststalker_breedables", &id))
    {
        return UseResult::Pass;
    }
    if leader_ok(mob, player) && m.feed_breeding(mob, player, &mut click.stack) {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}
pub fn hurt(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return;
    };
    let Some((id, _)) = ai.damage_source() else {
        return;
    };
    let mut s = State::load(mob);
    if entities::require()
        .ok()
        .and_then(|e| {
            e.with_entity(world, id, |t| {
                t.view()
                    .is_some_and(|tv| distance(v.position, tv.position) < 10.)
            })
        })
        .unwrap_or(false)
    {
        s.begin_shake(random(60) as u8);
    }
    s.save(mob);
}

fn nearest_player(world: World<'_>, mob: Entity<'_>, range: f64) -> Option<Identity> {
    let (id, _) =
        super::pack2_items::nearest(world, mob, range, |t| helmet(t) && leader_ok(mob, t))?;
    entities::require()
        .ok()?
        .with_entity(world, id, identity)
        .flatten()
}
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(ai), Ok(e), Ok(m), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return;
    };
    let eligible = |t: Entity<'_>| valid(mob, t) && !leader_ok(mob, t);
    let lookup = |id| {
        e.with_entity(world, id, |t| eligible(t).then(|| identity(t)).flatten())
            .flatten()
    };
    let leader_target = s
        .leader
        .and_then(|id| {
            with_identity(world, id, |leader| {
                if !helmet(leader) {
                    return None;
                }
                m.last_hurt_mob(leader)
                    .and_then(|(id, _)| lookup(id))
                    .or_else(|| ai.last_hurt_by(leader).and_then(|(id, _)| lookup(id)))
            })
        })
        .flatten();
    let revenge = ai.last_hurt_by(mob).and_then(|(id, _)| lookup(id));
    let old = s.target.filter(|&id| {
        with_identity(world, id, |t| {
            eligible(t)
                && t.view()
                    .is_some_and(|tv| distance(v.position, tv.position) <= 32.)
        }) == Some(true)
    });
    let mut selected = leader_target.or(revenge).or(old);
    if selected.is_none() {
        let pack = super::pack2_items::nearest(world, mob, 16., |t| {
            m.kind(t) == Some(KIND) && State::load(t).target.is_some()
        });
        selected = pack
            .and_then(|(id, _)| {
                e.with_entity(world, id, |t| State::load(t).target)
                    .flatten()
            })
            .and_then(|id| lookup(id.0).filter(|&found| found == id));
    }
    if selected.is_none() {
        let prey = random(40) == 0;
        let player = random(80) == 0;
        if let Some((id, _)) = super::pack2_items::nearest(world, mob, 32., |t| {
            eligible(t)
                && ((player && t.registry_id() == "minecraft:player" && !helmet(t))
                    || (prey
                        && tags::require().is_ok_and(|tags| {
                            tags.contains(
                                "entity_type",
                                "alexsmobs:froststalker_targets",
                                m.kind(t).unwrap_or_else(|| t.registry_id()),
                            )
                        })))
        }) {
            selected = lookup(id);
        }
    }
    s.target = selected;
    ai.set_target(world, mob, selected.map(|id| id.0));
}
fn motion(mob: Entity<'_>, motion: [f64; 3]) {
    mob.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion,
        ..Default::default()
    });
}
fn jump(mob: Entity<'_>) {
    if let Some(v) = mob.view() {
        let yaw = f64::from(v.yaw).to_radians();
        motion(
            mob,
            [
                v.motion[0] - yaw.sin() * 0.2,
                0.52_f32 as f64,
                v.motion[2] + yaw.cos() * 0.2,
            ],
        );
    }
}
fn start_pursuit(mob: Entity<'_>, s: &mut State) {
    s.will_jump = random(2) == 0;
    s.clockwise = random(2) == 0;
    s.pursuit = 0;
    s.pursuit_max = 40 + random(40) as u8;
    s.orbit = random(360) as u16;
    jump(mob);
}
fn orbit_point(
    target: [f64; 3],
    radius: f64,
    start: u16,
    elapsed: u8,
    duration: u8,
    clockwise: bool,
) -> [f64; 3] {
    let a = (f64::from(start) + f64::from(elapsed) / f64::from(duration.max(1)) * 360.)
        .to_radians()
        * if clockwise { -1. } else { 1. };
    [
        target[0] - radius * a.sin(),
        target[1],
        target[2] + radius * a.cos(),
    ]
}
fn stable(world: World<'_>, p: Pos) -> bool {
    world.block_solid(Pos { y: p.y - 1, ..p }) == Some(true)
        && world.block_solid(p) == Some(false)
        && world.block_solid(Pos { y: p.y + 1, ..p }) == Some(false)
}
fn sight(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    let (Some(v), Some(tv)) = (mob.view(), target.view()) else {
        return false;
    };
    let mut a = v.position;
    let mut b = tv.position;
    a[1] += mob.eye_height().unwrap_or(0.98);
    b[1] += target.eye_height().unwrap_or(1.);
    world
        .raycast(a, b, Some(mob.id()))
        .is_some_and(|(block, _)| block.is_none())
}
fn width(e: Entity<'_>) -> f64 {
    e.body().map_or(0.6, |b| b.max[0] - b.min[0])
}
fn strike(world: World<'_>, mob: Entity<'_>, target: Entity<'_>, knockback: bool) {
    let Ok(ai) = mob_ai::require() else { return };
    if knockback && let (Some(v), Some(tv)) = (mob.view(), target.view()) {
        let x = tv.position[0] - v.position[0];
        let z = tv.position[2] - v.position[2];
        let len = x.hypot(z);
        let strength = 0.2
            * (1.
                - target
                    .attribute_value("minecraft:knockback_resistance")
                    .unwrap_or(0.));
        if len > 1e-7 && strength > 0. {
            motion(
                target,
                [
                    tv.motion[0] * 0.5 + x / len * strength,
                    if tv.on_ground {
                        (tv.motion[1] * 0.5 + strength).min(0.4)
                    } else {
                        tv.motion[1]
                    },
                    tv.motion[2] * 0.5 + z / len * strength,
                ],
            );
        }
    }
    ai.attack(
        world,
        mob,
        target.id(),
        mob.attribute_value("minecraft:attack_damage")
            .unwrap_or(4.5) as f32,
    );
}
fn melee(world: World<'_>, mob: Entity<'_>, t: Entity<'_>, s: &mut State) {
    let (Ok(ai), Some(v), Some(tv)) = (mob_ai::require(), mob.view(), t.view()) else {
        return;
    };
    s.stand(20);
    if s.tackling && v.on_ground {
        s.tackling = false;
        s.will_jump = false;
    }
    let d = distance(v.position, tv.position);
    let visible = sight(world, mob, t);
    let mut waiting = false;
    if s.pursuit < s.pursuit_max {
        s.pursuit += 1;
        let mut p = pos(orbit_point(
            tv.position,
            3. + random(5) as f64 + width(t),
            s.orbit,
            s.pursuit,
            s.pursuit_max,
            s.clockwise,
        ));
        for _ in 0..16 {
            if world.block_solid(p) != Some(true) {
                break;
            }
            p.y += 1;
        }
        for _ in 0..16 {
            if world.block_solid(Pos { y: p.y - 1, ..p }) == Some(true) {
                break;
            }
            p.y -= 1;
        }
        if stable(world, p) {
            ai.walk_to(mob, point(p), 1. + 0.2 * (5. - d).max(0.));
        } else {
            ai.walk_to(mob, tv.position, 1.);
        }
    } else if s.will_jump && !s.tackling {
        ai.look_at(mob, tv.position);
        if d > 10. {
            ai.walk_to(mob, tv.position, 1.);
        } else if v.on_ground && visible {
            s.tackling = true;
            let x = tv.position[0] - v.position[0];
            let z = tv.position[2] - v.position[2];
            let n = x.hypot(z);
            let (x, z) = if n > 1e-7 {
                (
                    x / n * 0.9 + v.motion[0] * 0.8,
                    z / n * 0.9 + v.motion[2] * 0.8,
                )
            } else {
                (x, z)
            };
            motion(mob, [x, 0.6_f32 as f64, z]);
        } else {
            waiting = true;
        }
    } else if !s.tackling {
        ai.walk_to(mob, tv.position, 1.);
    }
    if d <= width(mob) + width(t) + 1.1 && visible {
        if s.tackling {
            strike(world, mob, t, false);
            s.tackling = false;
            start_pursuit(mob, s);
        } else if !waiting && s.pursuit == s.pursuit_max {
            if s.animation == Animation::None {
                s.animation = Animation::choose(random(4));
                s.frame = 0;
            }
            start_pursuit(mob, s);
        }
    }
    if !v.on_ground {
        ai.look_at(mob, tv.position);
    }
}
fn follow(world: World<'_>, mob: Entity<'_>, s: &mut State, phase: u32) -> bool {
    let (Ok(ai), Ok(m), Ok(e), Some(v)) = (
        mob_ai::require(),
        mobs::require(),
        entities::require(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        s.leader = None;
        ai.stop(mob);
        return false;
    }
    if phase == goal_phase::CAN_START && s.leader.is_none() {
        if s.follow_timer > 0 {
            s.follow_timer -= 1;
            return false;
        }
        s.follow_timer = 100 + random(40) as u16;
        s.leader = nearest_player(world, mob, 60.);
        if s.leader.is_none() {
            // Prefer an existing nearby pack leader, cap at six, otherwise choose
            // the lowest entity id to avoid reciprocal follower cycles.
            let ids = e.entities_in(
                world,
                v.position.map(|x| x - 60.),
                v.position.map(|x| x + 60.),
                mob.id(),
            );
            let mut candidates = Vec::new();
            let mut followers = std::collections::HashMap::new();
            for id in ids {
                e.with_entity(world, id, |t| {
                    if m.kind(t) != Some(KIND) || !leader_ok(mob, t) {
                        return;
                    }
                    if let Some(leader) = State::load(t).leader {
                        *followers.entry(leader).or_insert(0) += 1;
                    } else if let Some(id) = identity(t) {
                        candidates.push(id);
                    }
                });
            }
            if !identity(mob).is_some_and(|id| followers.contains_key(&id)) {
                candidates
                    .retain(|id| id.0 < mob.id() && followers.get(id).copied().unwrap_or(0) < 5);
                s.leader = candidates
                    .into_iter()
                    .min_by_key(|id| (followers.get(id).copied().unwrap_or(0) == 0, id.0));
            }
        }
    }
    let Some(id) = s.leader else { return false };
    with_identity(world, id, |t| {
        let Some(tv) = t.view() else { return false };
        let d = distance(v.position, tv.position);
        if !leader_ok(mob, t) || d > 60. {
            return false;
        }
        if phase == goal_phase::START
            || (phase == goal_phase::TICK && mob.age().is_some_and(|a| a % 10 == 0))
        {
            let speed = if helmet(t) {
                if d > 24. {
                    s.stand(20);
                    1.4_f32 as f64
                } else {
                    1.3
                }
            } else {
                1.
            };
            if d > 6. && mob.navigation_state().is_none_or(|n| n.done) {
                ai.walk_to(mob, tv.position, speed);
            }
        }
        true
    })
    .unwrap_or(false)
}
fn find_fire(origin: Pos, mut is_fire: impl FnMut(Pos) -> bool) -> Option<Pos> {
    for y in -9..=1 {
        for radius in 0_i32..20 {
            // Java visits each axis in the order 0, 1, -1, 2, -2, ...
            let offsets = (0..=2 * radius).map(|i| if i % 2 == 0 { -i / 2 } else { (i + 1) / 2 });
            for x in offsets.clone() {
                for z in offsets.clone() {
                    if x.abs().max(z.abs()) != radius {
                        continue;
                    }
                    let p = Pos {
                        x: origin.x + x,
                        y: origin.y + y,
                        z: origin.z + z,
                    };
                    if is_fire(p) {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

fn flee(world: World<'_>, mob: Entity<'_>, s: &mut State, phase: u32) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        s.fire = None;
        s.flee_to = None;
        ai.stop(mob);
        return false;
    }
    if phase == goal_phase::CAN_START {
        if s.fire_delay > 0 {
            s.fire_delay -= 1;
            return false;
        }
        s.fire_delay = 30 + random(100) as u16;
        s.fire = find_fire(pos(v.position), |p| {
            block_tag(world, p, "alexsmobs:froststalker_fears")
        })
        .map(point);
    }
    let Some(fire) = s.fire else { return false };
    if phase != goal_phase::CAN_START
        && (!block_tag(world, pos(fire), "alexsmobs:froststalker_fears")
            || distance(v.position, fire) >= 16.)
    {
        return false;
    }
    if matches!(phase, goal_phase::START | goal_phase::TICK) {
        s.fire_timer = 200;
        if s.flee_to
            .is_none_or(|p| distance(v.position, p) < 2_f64.sqrt())
        {
            let mut best = None;
            for _ in 0..10 {
                let p = pos([
                    v.position[0] + random(31) as f64 - 15.,
                    v.position[1] + random(11) as f64 - 5.,
                    v.position[2] + random(31) as f64 - 15.,
                ]);
                if stable(world, p)
                    && distance(point(p), fire)
                        > best.map_or(distance(v.position, fire), |b| distance(b, fire))
                {
                    best = Some(point(p));
                }
            }
            s.flee_to = best;
        }
        if let Some(to) = s.flee_to {
            if phase == goal_phase::START {
                s.stand(100 + random(100) as i32);
            }
            ai.walk_to(
                mob,
                to,
                if phase == goal_phase::START {
                    1.2_f32 as f64
                } else {
                    1.
                },
            );
        }
    }
    true
}
fn water(world: World<'_>, mob: Entity<'_>, s: &mut State, phase: u32) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        s.water_to = None;
        ai.stop(mob);
        return false;
    }
    let wet = mob.water_contact().is_some_and(|(water, _, _)| water);
    let enter = !s.spikes && s.target.is_none();
    if enter == wet {
        return false;
    }
    if phase == goal_phase::CAN_START {
        let p = pos(v.position);
        s.water_to = None;
        for _ in 0..15 {
            let q = Pos {
                x: p.x + random(21) as i32 - 10,
                y: p.y + random(7) as i32 - 3,
                z: p.z + random(21) as i32 - 10,
            };
            let is_water = world.fluid_id(q).as_deref() == Some("minecraft:water");
            if (enter && is_water)
                || (!enter
                    && stable(world, q)
                    && world.fluid_id(q).as_deref() == Some("minecraft:empty"))
            {
                s.water_to = Some(point(q));
                break;
            }
        }
    }
    let Some(to) = s.water_to else { return false };
    if matches!(phase, goal_phase::START | goal_phase::TICK) {
        ai.walk_to(mob, to, 1.);
    }
    true
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let mut s = State::load(mob);
    let result = match key {
        TARGET => {
            if phase == goal_phase::TICK {
                choose_target(world, mob, &mut s);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        MELEE => {
            if phase == goal_phase::STOP {
                s.tackling = false;
                if let Ok(ai) = mob_ai::require() {
                    ai.stop(mob);
                }
                false
            } else if s.fire_timer == 0
                && let Some(id) = s.target
            {
                with_identity(world, id, |t| {
                    if !valid(mob, t) || leader_ok(mob, t) {
                        return false;
                    }
                    if phase == goal_phase::START {
                        start_pursuit(mob, &mut s);
                    }
                    if phase == goal_phase::TICK {
                        melee(world, mob, t, &mut s);
                    }
                    true
                })
                .unwrap_or(false)
            } else {
                false
            }
        }
        FOLLOW => follow(world, mob, &mut s, phase),
        FLEE => flee(world, mob, &mut s, phase),
        WATER => water(world, mob, &mut s, phase),
        _ => false,
    };
    s.save(mob);
    result
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(v), Ok(h), Ok(l)) = (
        mob.view(),
        mobs::require_health(),
        mobs::require_lifecycle(),
    ) else {
        return;
    };
    let mut s = State::load(mob);
    if mob.age() == Some(1) {
        s.standing = 400 - random(700) as i32;
        s.follow_timer = 100 + random(40) as u16;
        if let Ok(g) = mob_ai::require_goal_control() {
            for (kind, priority, speed, target) in [
                (native::SWIM, 0, 1., ""),
                (native::FOLLOW_PARENT, 4, 1.1, ""),
                (native::WANDER, 8, 1., ""),
                (native::LOOK_AROUND, 9, 1., ""),
                (native::LOOK_AT_ENTITY, 9, 15., "minecraft:player"),
            ] {
                g.add(mob, kind, priority, speed, target);
            }
        }
    }
    mob.reset_fall_distance();
    let wet = mob.water_contact().is_some_and(|(water, _, _)| water)
        || (world.weather_state().is_some_and(|w| w.raining) && world.can_see_sky(pos(v.position)));
    if mob.age().is_some_and(|a| a % 200 == 0) {
        let hot = world.dimension_id() == Some("minecraft:the_nether")
            || world.in_biome(
                Pos {
                    y: 0,
                    ..pos(v.position)
                },
                "#minecraft:snow_golem_melts",
            ) == Some(true);
        if hot && !wet {
            mob.add_effect("minecraft:weakness", 400, 0, false, true);
        }
        s.climate(wet, hot, random(2) == 0);
    }
    s.standing -= s.standing.signum();
    if s.standing <= 0 && s.biped {
        s.biped = false;
        s.standing = -200 - random(400) as i32;
    }
    if s.standing == 0 && !s.biped && v.motion.iter().map(|x| x * x).sum::<f64>() >= 0.03 {
        s.stand(200 + random(600) as i32);
    }
    if s.shake > 0 {
        if s.shake.is_multiple_of(5) {
            super::ice_shard::burst(world, mob);
        }
        s.shake -= 1;
        if s.shake == 0 && random(2) == 0 {
            s.spikes = false;
        }
    }
    s.fire_timer = s.fire_timer.saturating_sub(1);
    s.leader_timer = s.leader_timer.saturating_sub(1);
    if s.leader_timer == 0 {
        s.leader_timer = 200 + random(200) as u16;
        if !s
            .leader
            .is_some_and(|id| with_identity(world, id, helmet) == Some(true))
            && let Some(id) = nearest_player(world, mob, 10.)
        {
            s.leader = Some(id);
        }
    }
    if s.advance()
        && let Some(id) = s.target
    {
        with_identity(world, id, |t| strike(world, mob, t, true));
    }
    for (attribute, value) in [
        ("minecraft:armor", s.armor()),
        ("minecraft:movement_speed", s.speed()),
    ] {
        if l.attribute_base(mob, attribute) != Some(value) {
            h.set_attribute(mob, attribute, value);
        }
    }
    if let Ok(p) = mobs::require_presentation() {
        let pose = if s.shake > 0 {
            "spike_shaking"
        } else if s.tackling {
            "tackling"
        } else if s.animation != Animation::None {
            match s.animation {
                Animation::Shove => "shove",
                Animation::Bite => "bite",
                Animation::Left => "attack_left",
                Animation::Right => "attack_right",
                _ => "",
            }
        } else if s.biped {
            "bipedal"
        } else {
            ""
        };
        p.set(world, mob, pose, if s.spikes { "" } else { "nospikes" });
    }
    s.save(mob);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn froststalker_disguise_requires_player_head_equipment() {
        let mut armor = std::array::from_fn(|_| "minecraft:air".to_owned());
        armor[1] = HELMET.to_owned();
        assert!(!player_disguise(true, Some(&armor)));
        armor[0] = HELMET.to_owned();
        assert!(player_disguise(true, Some(&armor)));
        assert!(!player_disguise(false, Some(&armor)));
        assert!(!player_disguise(true, None));
    }
    #[test]
    fn fire_search_prefers_java_ring_order() {
        let origin = Pos {
            x: 10,
            y: 60,
            z: 20,
        };
        let mut visited = Vec::new();
        let found = find_fire(origin, |p| {
            let coords = (p.x, p.y, p.z);
            visited.push(coords);
            matches!(coords, (10, 51, 21) | (9, 51, 19) | (10, 52, 20))
        });
        assert_eq!(found.map(|p| (p.x, p.y, p.z)), Some((10, 51, 21)));
        assert_eq!(visited, vec![(10, 51, 20), (10, 51, 21)]);
    }

    #[test]
    fn spike_armor_speed_and_climate() {
        let mut s = State::default();
        assert_eq!(s.armor(), 12.);
        assert_eq!(s.speed(), 0.25);
        s.climate(false, true, true);
        assert_eq!(s.armor(), 0.);
        s.climate(true, true, true);
        assert_eq!(s.armor(), 12.);
        s.begin_shake(59);
        assert_eq!((s.shake, s.standing), (79, 89));
        assert_eq!(s.speed(), 0.1_f32 as f64);
        s.begin_shake(0);
        assert_eq!(s.shake, 79);
        assert_ne!(loot(true), loot(false));
    }
    #[test]
    fn attack_frames_and_orbit() {
        for (roll, hit, length) in [(0, 8, 12), (1, 5, 13), (2, 7, 12), (3, 7, 12)] {
            let mut s = State {
                animation: Animation::choose(roll),
                ..Default::default()
            };
            assert_eq!(
                (0..length).filter(|_| s.advance()).collect::<Vec<_>>(),
                vec![hit]
            );
            assert_eq!(s.animation, Animation::None);
        }
        let p = orbit_point([0.; 3], 5., 0, 10, 40, false);
        assert!((p[0] + 5.).abs() < 1e-6 && p[2].abs() < 1e-6);
        assert!(fire_damage("minecraft:lava"));
        assert!(!fire_damage("minecraft:fall"));
    }
    #[test]
    fn state_roundtrip() {
        let s = State {
            spikes: false,
            leader: Some((1, [2; 16])),
            standing: -230,
            ..Default::default()
        };
        assert_eq!(
            serde_json::from_slice::<State>(&serde_json::to_vec(&s).unwrap()).unwrap(),
            s
        );
    }
}
