//! Gelada monkey, Alex's Mobs 1.22.9.
use super::{pack2_items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:gelada_monkey";
pub const MELEE: u64 = 65021;
pub const CLEAR: u64 = 65022;
pub const GROOM: u64 = 65023;
pub const PANIC: u64 = 65024;
const BREED: &str = "alexsmobs:gelada_monkey_breedables";
const FOOD: &str = "alexsmobs:gelada_monkey_land_clearing_foods";
const GRASS: &str = "alexsmobs:gelada_monkey_grass";
const BIOMES: &str = "minecraft:meadow|terralith:highlands|terralith:hot_shrubland|terralith:rocky_shrubland|terralith:steppe|terralith:valley_clearing";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Animation {
    #[default]
    None,
    Left,
    Right,
    Groom,
    Chest,
}
impl Animation {
    fn duration(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Left | Self::Right => 13,
            Self::Groom | Self::Chest => 35,
        }
    }
    fn swipe(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

type Identity = (i32, [u8; 16]);

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
struct State {
    leader: bool,
    sitting: bool,
    sit_time: u16,
    max_sit: u16,
    grass_time: i32,
    fight_time: i32,
    revenge: u8,
    last_hit: Option<i32>,
    aggro: bool,
    animation: Animation,
    animation_tick: u8,
    attack_delay: u8,
    grass_target: Option<[i32; 3]>,
    groom_cooldown: u16,
    groom_time: u16,
    groom_target: Option<Identity>,
    groomer: Option<Identity>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            leader: random(4) == 0,
            sitting: false,
            sit_time: 0,
            max_sit: 0,
            grass_time: 0,
            fight_time: 0,
            revenge: 0,
            last_hit: None,
            aggro: false,
            animation: Animation::None,
            animation_tick: 0,
            attack_delay: 0,
            grass_target: None,
            groom_cooldown: 220,
            groom_time: 0,
            groom_target: None,
            groomer: None,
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
    fn save(&self, mob: Entity<'_>) -> bool {
        mobs::require().is_ok_and(|m| serde_json::to_vec(self).is_ok_and(|b| m.set_state(mob, &b)))
    }
    fn start(&mut self, animation: Animation) {
        self.animation = animation;
        self.animation_tick = 0;
    }
    fn swipe(&mut self) {
        self.start(if random(2) == 0 {
            Animation::Left
        } else {
            Animation::Right
        });
    }
    fn advance(&mut self) {
        if self.animation != Animation::None {
            self.animation_tick += 1;
            if self.animation_tick >= self.animation.duration() {
                self.start(Animation::None);
            }
        }
        self.grass_time -= self.grass_time.signum();
        if self.fight_time < 0 {
            self.fight_time += 1;
        }
        self.attack_delay = self.attack_delay.saturating_sub(1);
        // The Java release sets revengeCooldown but never decrements it.
    }
    fn end_fight(&mut self, roll: u64) {
        self.fight_time = -500 - roll as i32;
    }
    fn strike_damage(&self, other_leader: bool, base: Option<f64>) -> f32 {
        if self.leader && other_leader {
            0.
        } else {
            base.unwrap_or(4.) as f32
        }
    }
}

fn leader(mob: Entity<'_>, s: &State) -> bool {
    s.leader && mobs::require().ok().and_then(|m| m.age(mob)).unwrap_or(0) >= 0
}
fn identity(mob: Entity<'_>) -> Option<Identity> {
    Some((mob.id(), mobs::require().ok()?.uuid(mob)?))
}
fn same(mob: Entity<'_>, id: Identity) -> bool {
    identity(mob) == Some(id) && mob.flags() & entities::ENTITY_ALIVE != 0
}
fn nearby(world: World<'_>, mob: Entity<'_>, range: f64) -> Vec<i32> {
    let (Ok(es), Some(v)) = (entities::require(), mob.view()) else {
        return vec![];
    };
    es.entities_matching(
        world,
        v.position.map(|p| p - range),
        v.position.map(|p| p + range),
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    )
}
fn eligible(mob: Entity<'_>, state: &State) -> bool {
    mob_ai::require().is_ok_and(|ai| ai.target(mob).is_none())
        && mobs::require().is_ok_and(|m| m.is_in_love(mob) != Some(true))
        && state.revenge == 0
}
fn visible(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    let (Some(a), Some(b)) = (mob.view(), target.view()) else {
        return false;
    };
    let mut from = a.position;
    let mut to = b.position;
    from[1] += mob.eye_height().unwrap_or(1.);
    to[1] += target.eye_height().unwrap_or(1.);
    world
        .raycast(from, to, Some(mob.id()))
        .is_some_and(|(b, _)| b.is_none())
}
fn height(mob: Entity<'_>) -> f64 {
    mob.body().map_or(1.2, |b| b.max[1] - b.min[1])
}
fn distance(mob: Entity<'_>, other: Entity<'_>) -> Option<f64> {
    Some(pack2_items::distance(
        mob.view()?.position,
        other.view()?.position,
    ))
}
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(ai), Ok(es), Ok(m), Ok(g)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob_ai::require_goal_control(),
    ) else {
        return;
    };
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(hit)
    {
        s.last_hit = Some(hit);
        es.with_entity(world, id, |attacker| {
            if m.kind(attacker) == Some(KIND) {
                s.revenge = 10 + random(30) as u8;
            } else if g.target_predicates(mob, id) & mob_ai::native_target_predicate::CAN_ATTACK
                != 0
            {
                ai.set_target(world, mob, Some(id));
                for other in nearby(world, mob, 16.) {
                    es.with_entity(world, other, |ally| {
                        if m.kind(ally) == Some(KIND) && ai.target(ally).is_none() {
                            ai.set_target(world, ally, Some(id));
                        }
                    });
                }
            }
        });
    }
    if let Some(id) = ai.target(mob) {
        if es
            .with_entity(world, id, |e| {
                e.flags() & entities::ENTITY_ALIVE != 0
                    && distance(mob, e).is_some_and(|d| d <= 16.)
            })
            .unwrap_or(false)
        {
            return;
        }
        ai.set_target(world, mob, None);
    }
    if !leader(mob, s) || s.fight_time != 0 || random(70) != 0 {
        return;
    }
    let candidate = nearby(world, mob, 16.)
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |other| {
                if m.kind(other) != Some(KIND) || other.flags() & entities::ENTITY_ALIVE == 0 {
                    return None;
                }
                let state = State::load(other);
                (leader(other, &state) && state.fight_time == 0)
                    .then(|| distance(mob, other).map(|d| (d, id)))
                    .flatten()
            })
            .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, id)) = candidate {
        ai.set_target(world, mob, Some(id));
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Ok(es), Ok(m), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::FOLLOW_PARENT, 4, 1.1, ""),
            (native::WANDER, 8, 1., ""),
            (native::LOOK_AT_ENTITY, 9, 6., "minecraft:player"),
            (native::LOOK_AROUND, 10, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    s.advance();
    choose_target(world, mob, &mut s);
    if s.sitting {
        s.sit_time += 1;
        if s.sit_time > s.max_sit {
            s.sitting = false;
            s.sit_time = 0;
            s.max_sit = 75 + random(50) as u16;
        }
    }
    if !s.sitting
        && s.animation == Animation::None
        && v.motion.iter().map(|x| x * x).sum::<f64>() < 0.03
        && random(500) == 0
    {
        s.sitting = true;
        s.sit_time = 0;
        s.max_sit = 200 + random(550) as u16;
    }
    if let Some(id) = ai.target(mob) {
        s.sitting = false;
        es.with_entity(world, id, |other| {
            let duel = leader(mob, &s)
                && m.kind(other) == Some(KIND)
                && leader(other, &State::load(other));
            if duel {
                let mut o = State::load(other);
                s.fight_time += 1;
                if s.fight_time < 10 && random(5) == 0 && s.animation == Animation::None {
                    s.start(Animation::Chest);
                }
                if s.fight_time.max(o.fight_time) >= 250 {
                    s.end_fight(random(2000));
                    o.end_fight(random(2000));
                    o.save(other);
                    ai.set_target(world, mob, None);
                    ai.set_target(world, other, None);
                    return;
                }
            }
            if s.animation.swipe()
                && s.animation_tick == 7
                && visible(world, mob, other)
                && distance(mob, other).is_some_and(|d| d < height(mob) + height(other) + 1.)
            {
                if let Some(t) = other.view() {
                    let dx = t.position[0] - v.position[0];
                    let dz = t.position[2] - v.position[2];
                    let len = dx.hypot(dz);
                    if len > 0.001 {
                        let p = 0.4
                            * (1.
                                - other
                                    .attribute_value("minecraft:knockback_resistance")
                                    .unwrap_or(0.)
                                    .clamp(0., 1.));
                        other.change(&EntityChange {
                            mask: entities::SET_MOTION,
                            motion: [
                                t.motion[0] * 0.5 + dx / len * p,
                                if t.on_ground {
                                    (t.motion[1] * 0.5 + p).min(0.4)
                                } else {
                                    t.motion[1]
                                },
                                t.motion[2] * 0.5 + dz / len * p,
                            ],
                            ..Default::default()
                        });
                    }
                }
                if duel {
                    let mut o = State::load(other);
                    o.fight_time = s.fight_time;
                    o.save(other);
                    ai.set_target(world, other, Some(mob.id()));
                } else {
                    let base = mobs::require_lifecycle()
                        .ok()
                        .and_then(|l| l.attribute_base(mob, "minecraft:attack_damage"));
                    ai.attack(world, mob, id, s.strike_damage(false, base));
                }
            }
        });
    }
    if m.is_in_love(mob) == Some(true) {
        s.sitting = false;
    }
    let aggro = ai.target(mob).is_some();
    if aggro != s.aggro
        && let Ok(health) = mobs::require_health()
    {
        health.set_attribute(
            mob,
            "minecraft:movement_speed",
            if aggro { 0.31_f32 as f64 } else { 0.25 },
        );
    }
    s.aggro = aggro;
    if let Ok(p) = mobs::require_presentation() {
        let pose = match s.animation {
            Animation::Left => "swipe_left",
            Animation::Right => "swipe_right",
            Animation::Groom => "groom",
            Animation::Chest => "chest",
            Animation::None if s.sitting => "sitting",
            Animation::None => "",
        };
        let variant = match (leader(mob, &s), aggro) {
            (true, true) => "leader_angry",
            (true, false) => "leader",
            (false, true) => "angry",
            _ => "",
        };
        p.set(world, mob, pose, variant);
    }
    s.save(mob);
}

pub fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    let s = State::load(mob);
    if s.sitting || s.animation == Animation::Chest {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
        Some([0.; 3])
    } else {
        None
    }
}

fn block(world: World<'_>, pos: Pos) -> Option<String> {
    let mut raw = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut raw) || raw[0] == content::UNLOADED_STATE {
        return None;
    }
    let name = content::require().ok()?.describe_state(raw[0])?;
    Some(name.split('[').next()?.to_owned())
}
fn grass(world: World<'_>, pos: Pos) -> bool {
    block(world, pos).is_some_and(|b| tags::require().is_ok_and(|t| t.contains("block", GRASS, &b)))
}
fn grass_target(world: World<'_>, origin: [f64; 3]) -> Option<[i32; 3]> {
    let [x, y, z] = origin.map(|v| v.floor() as i32);
    let mut result = None;
    for _ in 0..15 {
        let mut p = Pos {
            x: x + random(7) as i32 - 3,
            y: y + 3,
            z: z + random(7) as i32 - 3,
        };
        while let Some(b) = block(world, p) {
            if !matches!(
                b.as_str(),
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            ) || p.y <= -63
            {
                if grass(world, p) {
                    result = Some([p.x, p.y, p.z]);
                }
                break;
            }
            p.y -= 1;
        }
    }
    result
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Ok(es)) = (
        click.mob,
        click.player,
        mobs::require(),
        entities::require(),
    ) else {
        return UseResult::Pass;
    };
    let item = click
        .stack
        .read()
        .as_deref()
        .and_then(pack2_items::item)
        .unwrap_or_default();
    if pack2_items::tagged(BREED, &item) && m.feed_breeding(mob, player, &mut click.stack) {
        return UseResult::Success;
    }
    let mut s = State::load(mob);
    if !pack2_items::tagged(FOOD, &item) || s.grass_time != 0 || click.stack.count() == 0 {
        return UseResult::Pass;
    }
    s.grass_time = 300 + random(300) as i32;
    if !s.save(mob) {
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    let mut left = 3 + random(2);
    for id in nearby(click.world, mob, 15.) {
        if left == 0 {
            break;
        }
        if es
            .with_entity(click.world, id, |other| {
                if m.kind(other) != Some(KIND) {
                    return false;
                }
                let mut o = State::load(other);
                if !eligible(other, &o) {
                    return false;
                }
                o.grass_time = s.grass_time;
                o.save(other)
            })
            .unwrap_or(false)
        {
            left -= 1;
        }
    }
    UseResult::Success
}

pub fn owns(key: u64) -> bool {
    matches!(key, MELEE | CLEAR | GROOM | PANIC)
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
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == CLEAR {
            s.grass_target = None;
        }
        if key == GROOM {
            if let Some(id) = s.groom_target {
                es.with_entity(world, id.0, |other| {
                    if same(other, id) {
                        let mut o = State::load(other);
                        if o.groomer == identity(mob) {
                            o.groomer = None;
                            o.save(other);
                        }
                    }
                });
            }
            s.groom_target = None;
            s.groom_time = 0;
        }
        s.save(mob);
        return false;
    }
    if key == MELEE {
        let Some(id) = ai.target(mob) else {
            return false;
        };
        if s.revenge > 0 {
            return false;
        }
        return es
            .with_entity(world, id, |other| {
                if other.flags() & entities::ENTITY_ALIVE == 0 {
                    return false;
                }
                if phase == goal_phase::TICK
                    && let Some(t) = other.view()
                {
                    ai.look_at(mob, t.position);
                    ai.walk_to(mob, t.position, 1.5);
                    let width = other.body().map_or(0.6, |b| b.max[0] - b.min[0]);
                    if s.attack_delay == 0
                        && s.animation == Animation::None
                        && distance(mob, other)
                            .is_some_and(|d| d * d < (2.4_f64).powi(2) + width + 1.5)
                    {
                        s.swipe();
                        s.attack_delay = 20;
                        s.save(mob);
                    }
                }
                true
            })
            .unwrap_or(false);
    }
    if key == PANIC {
        if phase == goal_phase::CONTINUE {
            return ai.navigating(mob);
        }
        let Some((id, _)) = ai.last_hurt_by(mob) else {
            return false;
        };
        if phase == goal_phase::CAN_START && random(3) != 0 {
            return false;
        }
        return es
            .with_entity(world, id, |other| {
                if m.kind(other) != Some(KIND) {
                    return false;
                }
                if phase == goal_phase::START
                    && let Some(t) = other.view()
                {
                    let dx = v.position[0] - t.position[0];
                    let dz = v.position[2] - t.position[2];
                    let len = dx.hypot(dz).max(0.01);
                    ai.walk_to(
                        mob,
                        [
                            v.position[0] + dx / len * 12.,
                            v.position[1],
                            v.position[2] + dz / len * 12.,
                        ],
                        1.5,
                    );
                }
                true
            })
            .unwrap_or(false);
    }
    if key == CLEAR {
        if phase == goal_phase::CAN_START {
            if s.grass_time <= 0 {
                return false;
            }
            s.grass_target = grass_target(world, v.position);
            return s.grass_target.is_some() && s.save(mob);
        }
        let Some([x, y, z]) = s.grass_target else {
            return false;
        };
        let p = Pos { x, y, z };
        if !grass(world, p) {
            return false;
        }
        if phase == goal_phase::TICK {
            s.sitting = false;
            let at = [x, y, z].map(|n| f64::from(n) + 0.5);
            ai.walk_to(mob, at, 1.4);
            if pack2_items::distance(v.position, at).powi(2) < 3.4 {
                if s.animation == Animation::None {
                    s.swipe();
                } else if s.animation_tick > 7 {
                    world.destroy(p, true);
                }
            }
            s.save(mob);
        }
        return true;
    }
    if key != GROOM {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if s.groom_cooldown > 0 {
            s.groom_cooldown -= 1;
            s.save(mob);
            return false;
        }
        s.groom_cooldown = 200 + random(1000) as u16;
        s.groom_target = if s.groomer.is_none() {
            nearby(world, mob, 15.)
                .into_iter()
                .filter_map(|id| {
                    es.with_entity(world, id, |other| {
                        if m.kind(other) != Some(KIND)
                            || other.flags() & entities::ENTITY_ALIVE == 0
                        {
                            return None;
                        }
                        Some((distance(mob, other)?, identity(other)?))
                    })
                    .flatten()
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, id)| id)
        } else {
            None
        };
        s.save(mob);
        return s.groom_target.is_some();
    }
    let Some(id) = s.groom_target else {
        return false;
    };
    es.with_entity(world, id.0, |other| {
        if !same(other, id) {
            return false;
        }
        let mut o = State::load(other);
        if !eligible(other, &o)
            || s.groom_time >= 200
            || o.groomer.is_some_and(|g| Some(g) != identity(mob))
        {
            return false;
        }
        if phase == goal_phase::TICK
            && let Some(t) = other.view()
        {
            if distance(mob, other).is_some_and(|d| d < 1.7) {
                o.groomer = identity(mob);
                s.sitting = true;
                s.groom_time += 1;
                if s.groom_time.is_multiple_of(50) {
                    m.heal(mob, 1.);
                }
                if s.animation == Animation::None {
                    s.start(Animation::Groom);
                }
                ai.stop(mob);
                ai.look_at(mob, t.position);
            } else {
                o.groomer = None;
                s.sitting = false;
                ai.walk_to(mob, t.position, 1.);
            }
            o.save(other);
            s.save(mob);
        }
        true
    })
    .unwrap_or(false)
}
fn spawned(_: World<'_>, mob: Entity<'_>, _: u8, _: u64, claimed: bool) -> bool {
    // shortcut: host reports whether the group was claimed, not its member index.
    let s = State {
        leader: !claimed,
        ..State::default()
    };
    s.save(mob)
}
fn bred(_: World<'_>, _: Entity<'_>, _: Entity<'_>, child: Entity<'_>) {
    State {
        leader: random(2) == 0,
        ..State::default()
    }
    .save(child);
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/gelada_monkey");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    c.require_extension(WorldExtension::DescribeState)?;
    c.require_extension(WorldExtension::Raycast)?;
    tags::require()?;
    mobs::require()?.require_extension(MobsExtension::LogicalBreeding)?;
    mobs::require()?.require_extension(MobsExtension::SuccessfulSpawns)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:pig",
            attributes: &[
                ("minecraft:max_health", 18.),
                ("minecraft:attack_damage", 4.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [1.2, 1.2, 1.02], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 5,
            min_count: 9,
            max_count: 16,
            location: SpawnLocation::OnGround,
            carrier_rules: true,
        },
        super::spawn_rule,
    )?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_bred(reg, KIND, bred)?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (MELEE, 1, goal_control::MOVE | goal_control::LOOK),
        (CLEAR, 2, goal_control::MOVE | goal_control::LOOK),
        (PANIC, 3, goal_control::MOVE),
        (GROOM, 7, goal_control::MOVE | goal_control::LOOK),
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
    m.add_breeding_goal(reg, KIND, 5, 1.)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:gelada_monkey_idle",
        "alexsmobs:gelada_monkey_hurt",
        "alexsmobs:gelada_monkey_hurt",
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
    fn swipe_and_groom_durations() {
        let mut s = State::default();
        s.start(Animation::Left);
        for _ in 0..7 {
            s.advance();
        }
        assert!(s.animation.swipe());
        assert_eq!(s.animation_tick, 7);
        for _ in 7..13 {
            s.advance();
        }
        assert_eq!(s.animation, Animation::None);
        s.start(Animation::Groom);
        for _ in 0..34 {
            s.advance();
        }
        assert_eq!(s.animation, Animation::Groom);
        s.advance();
        assert_eq!(s.animation, Animation::None);
    }
    #[test]
    fn duel_and_grass_timers() {
        let mut s = State {
            leader: true,
            grass_time: 300,
            revenge: 10,
            ..State::default()
        };
        s.end_fight(1999);
        assert_eq!(s.fight_time, -2499);
        for _ in 0..300 {
            s.advance();
        }
        assert_eq!(s.grass_time, 0);
        assert_eq!(s.fight_time, -2199);
        assert_eq!(s.revenge, 10);
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.fight_time, s.fight_time);
        assert!(restored.leader);
    }
    #[test]
    fn swipe_damage_uses_current_base_attribute() {
        let s = State {
            leader: true,
            ..State::default()
        };
        assert!((s.strike_damage(false, Some(9.5)) - 9.5).abs() < f32::EPSILON);
        assert!((s.strike_damage(false, None) - 4.).abs() < f32::EPSILON);
        assert!(s.strike_damage(true, Some(9.5)).abs() < f32::EPSILON);
    }
}
